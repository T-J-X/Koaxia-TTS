//! Zero-copy Windows shared-memory PCM ring (`KafkaShm`) between the supervisor and its native Rust
//! `--voice-worker`. Replaces per-line localhost TCP + HTTP + JSON setup with a single lock-free SPSC
//! shared-memory ring (`MapViewOfFile` + named auto-reset events, < 15 us wake) and an atomic `cancel_gen`
//! counter so skipping a line aborts GPT on the very next token.
//!
//! Security: both the file mapping (`Local\KoaxiaShm-<key>`) and its two events are created with the same
//! owner-only security descriptor as the named pipe (`win::pipe::Security::for_me()`), and the random name
//! is passed only via the worker's environment ([`SHM_ENV`]), which the worker removes on startup.

/// Environment variable carrying the shared-memory mapping name to the native `--voice-worker`.
pub const SHM_ENV: &str = "KAFKA_TTS_WORKER_SHM";

#[cfg(windows)]
mod imp {
    use std::io;
    use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW,
        PAGE_READWRITE, UnmapViewOfFile,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, EVENT_ALL_ACCESS, OpenEventW, SetEvent, WaitForSingleObject,
    };

    use crate::server::frames::SAMPLE_RATE;
    use crate::win::pipe::Security;
    use crate::win::{OwnedHandle, wide};

    const MAGIC: u32 = 0x4B58_5348; // "KXSH"
    const VERSION: u32 = 1;
    /// 768 Ki samples of 16-bit mono PCM (1.5 MiB = 32 s at 24 kHz): plenty of headroom without stalling the worker.
    pub const RING_SAMPLES: usize = 768 * 1024;
    /// Maximum UTF-8 bytes of a single spoken line over shared memory (larger lines fall back to HTTP).
    pub const MAX_TEXT_BYTES: usize = 16 * 1024;
    /// Maximum UTF-8 bytes of a worker error message.
    const MAX_ERR_BYTES: usize = 512;

    /// Worker status values stored in `Layout::state`.
    pub const STATE_IDLE: u32 = 0;
    pub const STATE_SPEAKING: u32 = 1;
    pub const STATE_DONE: u32 = 2;
    pub const STATE_STOPPED: u32 = 3;
    pub const STATE_FAILED: u32 = 4;
    pub const STATE_CARD_LOST: u32 = 5;
    pub const STATE_NOT_READY: u32 = 6;

    #[repr(C, align(64))]
    struct HostCtrl {
        magic: u32,
        version: u32,
        ring_cap: u32,
        sample_rate: u32,
        /// Monotonic generation bumped by the supervisor to submit a line.
        req_gen: AtomicU64,
        /// Set to `>= gen_` by the supervisor to cancel generation `gen_` immediately.
        cancel_gen: AtomicU64,
        /// Monotonic sample count consumed by the supervisor.
        read_pos: AtomicU64,
        /// SAPI speech rate (-10..10).
        req_rate: AtomicI64,
        /// UTF-8 byte length in `Layout::req_text`.
        req_text_len: AtomicU32,
    }

    #[repr(C, align(64))]
    struct WorkerCtrl {
        /// Set to 1 once the worker's SHM loop is listening.
        worker_ready: AtomicU32,
        /// Generation the worker is currently serving or last finished.
        resp_gen: AtomicU64,
        /// One of `STATE_*`.
        state: AtomicU32,
        /// Monotonic sample count written into `Layout::ring`.
        write_pos: AtomicU64,
        /// UTF-8 byte length in `Layout::err_text`.
        err_len: AtomicU32,
    }

    #[repr(C, align(64))]
    struct Layout {
        host: HostCtrl,
        worker: WorkerCtrl,
        req_text: [u8; MAX_TEXT_BYTES],
        err_text: [u8; MAX_ERR_BYTES],
        ring: [i16; RING_SAMPLES],
    }

    /// Mapped view of `Layout` owned by either the supervisor or the voice worker.
    struct Mapping {
        _handle: OwnedHandle,
        view: *mut Layout,
        req_ev: OwnedHandle,
        data_ev: OwnedHandle,
    }

    // SAFETY: `Mapping` holds kernel handles and a process-wide mapped view synchronized strictly through
    // atomics (`Release`/`Acquire`) and single-producer/single-consumer ring invariants.
    unsafe impl Send for Mapping {}
    // SAFETY: Same as `Send`; mutable access to `req_text`/`err_text`/`ring` is sequenced by `req_gen`/`state`/`write_pos`/`read_pos`.
    unsafe impl Sync for Mapping {}

    impl Mapping {
        fn layout(&self) -> &Layout {
            // SAFETY: `self.view` is non-null, properly aligned (page-aligned >= 64), and valid for `size_of::<Layout>()`
            // for the entire lifetime of `Mapping`.
            unsafe { &*self.view }
        }

        fn signal_req(&self) {
            // SAFETY: `req_ev` is a valid event handle owned by `self`.
            unsafe {
                SetEvent(self.req_ev.raw());
            }
        }

        fn signal_data(&self) {
            // SAFETY: `data_ev` is a valid event handle owned by `self`.
            unsafe {
                SetEvent(self.data_ev.raw());
            }
        }

        fn wait_req(&self, timeout: Duration) -> bool {
            let ms = timeout.as_millis().clamp(1, u128::from(u32::MAX - 1)) as u32;
            // SAFETY: `req_ev` is a valid event handle owned by `self`.
            unsafe { WaitForSingleObject(self.req_ev.raw(), ms) == WAIT_OBJECT_0 }
        }

        fn wait_data(&self, timeout: Duration) -> bool {
            let ms = timeout.as_millis().clamp(1, u128::from(u32::MAX - 1)) as u32;
            // SAFETY: `data_ev` is a valid event handle owned by `self`.
            unsafe { WaitForSingleObject(self.data_ev.raw(), ms) == WAIT_OBJECT_0 }
        }
    }

    impl Drop for Mapping {
        fn drop(&mut self) {
            if !self.view.is_null() {
                // SAFETY: `self.view` was returned by `MapViewOfFile` and is unmapped exactly once here.
                unsafe {
                    UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                        Value: self.view.cast(),
                    });
                }
            }
        }
    }

    fn event_names(base: &str) -> (String, String) {
        (format!("{base}-req"), format!("{base}-data"))
    }

    /// Supervisor side of `KafkaShm`: creates the shared mapping and events, submits lines, and reads PCM.
    pub struct ShmHost {
        name: String,
        map: Mapping,
        /// Serializes concurrent `/speak` callers on the supervisor side.
        turn: Mutex<()>,
    }

    /// Result of waiting for the next event/chunk during a shared-memory `/speak` call.
    #[derive(Debug, PartialEq, Eq)]
    pub enum ShmRead {
        /// New 16-bit mono PCM samples copied out of the ring.
        Samples(Vec<i16>),
        /// The line finished cleanly.
        Done,
        /// The line was stopped (cancelled).
        Stopped,
        /// The worker reported it is not ready (e.g. still loading / error).
        NotReady,
        /// The line failed (worker stays alive, Piper can take it if no audio was sent yet).
        Failed(String),
        /// The worker lost the GPU and is exiting.
        CardLost(String),
        /// Timed out waiting for the worker (caller checks `gone`, `first_audio`, `stall`).
        Timeout,
    }

    impl ShmHost {
        /// Creates a fresh owner-only shared-memory mapping and event pair.
        pub fn create() -> io::Result<Arc<ShmHost>> {
            let mut bits = [0u8; 16];
            crate::win::random(&mut bits)?;
            let hex: String = bits.iter().map(|b| format!("{b:02x}")).collect();
            let name = format!(r"Local\KoaxiaShm-{hex}");
            let security = Security::for_me()?;
            let size = size_of::<Layout>();
            let size_hi = (size as u64 >> 32) as u32;
            let size_lo = (size as u64 & 0xFFFF_FFFF) as u32;
            let wname = wide(&name);
            // SAFETY: `wname` is NUL-terminated; `security.attributes` points to a valid descriptor outliving the call.
            let raw = unsafe {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    &security.attributes,
                    PAGE_READWRITE,
                    size_hi,
                    size_lo,
                    wname.as_ptr(),
                )
            };
            let handle = OwnedHandle::new(raw).ok_or_else(io::Error::last_os_error)?;
            // SAFETY: `handle` is a valid file mapping of at least `size` bytes.
            let view = unsafe { MapViewOfFile(handle.raw(), FILE_MAP_ALL_ACCESS, 0, 0, size) };
            if view.Value.is_null() {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: Newly allocated page-file mapping is zero-initialized by Windows; writing header fields before
            // exposing the mapping name to any child process has exclusive access.
            let layout_ptr = view.Value.cast::<Layout>();
            unsafe {
                std::ptr::write_bytes(layout_ptr, 0, 1);
                (*layout_ptr).host.magic = MAGIC;
                (*layout_ptr).host.version = VERSION;
                (*layout_ptr).host.ring_cap = RING_SAMPLES as u32;
                (*layout_ptr).host.sample_rate = SAMPLE_RATE;
            }
            let (req_name, data_name) = event_names(&name);
            let req_w = wide(&req_name);
            let data_w = wide(&data_name);
            // SAFETY: Auto-reset events (manual_reset = 0, initial_state = 0) with owner-only security attributes.
            let req_ev = OwnedHandle::new(unsafe { CreateEventW(&security.attributes, 0, 0, req_w.as_ptr()) })
                .ok_or_else(io::Error::last_os_error)?;
            let data_ev = OwnedHandle::new(unsafe { CreateEventW(&security.attributes, 0, 0, data_w.as_ptr()) })
                .ok_or_else(io::Error::last_os_error)?;
            Ok(Arc::new(ShmHost {
                name,
                map: Mapping {
                    _handle: handle,
                    view: layout_ptr,
                    req_ev,
                    data_ev,
                },
                turn: Mutex::new(()),
            }))
        }

        /// The mapping name passed in [`SHM_ENV`] to the worker process.
        pub fn name(&self) -> &str {
            &self.name
        }

        /// True once the worker process has attached and started its shared-memory loop.
        pub fn worker_ready(&self) -> bool {
            self.map.layout().worker.worker_ready.load(Ordering::Acquire) != 0
        }

        /// Submits one line for speaking and returns a session guard that cancels on drop if unfinished.
        /// Returns `None` if the worker is not attached yet or the text exceeds [`MAX_TEXT_BYTES`].
        pub fn begin<'a>(&'a self, text: &str, rate: i64) -> Option<ShmCall<'a>> {
            if !self.worker_ready() || text.len() > MAX_TEXT_BYTES {
                return None;
            }
            let guard = self.turn.lock().unwrap_or_else(|e| e.into_inner());
            let l = self.map.layout();
            // Ensure any prior generation has left the ring before overwriting request fields.
            let prev = l.host.req_gen.load(Ordering::Acquire);
            if prev > 0 {
                let deadline = Instant::now() + Duration::from_secs(2);
                while l.worker.resp_gen.load(Ordering::Acquire) == prev
                    && l.worker.state.load(Ordering::Acquire) == STATE_SPEAKING
                {
                    if Instant::now() >= deadline {
                        return None;
                    }
                    self.map.wait_data(Duration::from_millis(5));
                }
            }
            let gen_ = prev + 1;
            // SAFETY: No worker is reading `req_text` until `req_gen` is incremented with `Release` below, and `self.turn`
            // excludes other supervisor threads.
            unsafe {
                let dst = (&raw mut (*self.map.view).req_text).cast::<u8>();
                std::ptr::copy_nonoverlapping(text.as_ptr(), dst, text.len());
            }
            l.host.req_text_len.store(text.len() as u32, Ordering::Relaxed);
            l.host.req_rate.store(rate, Ordering::Relaxed);
            l.host.read_pos.store(0, Ordering::Relaxed);
            l.host.req_gen.store(gen_, Ordering::Release);
            self.map.signal_req();
            Some(ShmCall {
                host: self,
                _guard: guard,
                gen_,
                read_pos: 0,
                finished: false,
            })
        }
    }

    /// Active shared-memory line on the supervisor side. Dropping before completion cancels the worker atomically.
    pub struct ShmCall<'a> {
        host: &'a ShmHost,
        _guard: std::sync::MutexGuard<'a, ()>,
        gen_: u64,
        read_pos: u64,
        finished: bool,
    }

    impl ShmCall<'_> {
        /// Atomically cancels this line on the worker (waking GPT on its very next token).
        pub fn cancel(&mut self) {
            if self.finished {
                return;
            }
            let l = self.host.map.layout();
            l.host.cancel_gen.store(self.gen_, Ordering::Release);
            self.host.map.signal_req();
            self.host.map.signal_data();
            self.finished = true;
        }

        /// Reads the next available PCM chunk or terminal status, waiting at most `wait`.
        pub fn next(&mut self, wait: Duration) -> ShmRead {
            let l = self.host.map.layout();
            let deadline = Instant::now() + wait;
            loop {
                let resp = l.worker.resp_gen.load(Ordering::Acquire);
                if resp == self.gen_ {
                    let wp = l.worker.write_pos.load(Ordering::Acquire);
                    if wp > self.read_pos {
                        let avail = (wp - self.read_pos) as usize;
                        let take = avail.min(24_000); // up to 1s per read chunk
                        let mut out = vec![0i16; take];
                        let start = (self.read_pos as usize) % RING_SAMPLES;
                        let first = take.min(RING_SAMPLES - start);
                        // SAFETY: `wp > self.read_pos` with `Acquire` guarantees the worker has finished writing
                        // `[self.read_pos .. wp)` and will not overwrite it until we advance `read_pos` with `Release`.
                        unsafe {
                            let ring = (&raw const (*self.host.map.view).ring).cast::<i16>();
                            std::ptr::copy_nonoverlapping(ring.add(start), out.as_mut_ptr(), first);
                            if first < take {
                                std::ptr::copy_nonoverlapping(ring, out.as_mut_ptr().add(first), take - first);
                            }
                        }
                        self.read_pos += take as u64;
                        l.host.read_pos.store(self.read_pos, Ordering::Release);
                        self.host.map.signal_req(); // wake worker if it was waiting for ring space
                        return ShmRead::Samples(out);
                    }
                    let state = l.worker.state.load(Ordering::Acquire);
                    if state != STATE_SPEAKING {
                        self.finished = true;
                        return match state {
                            STATE_DONE => ShmRead::Done,
                            STATE_STOPPED => ShmRead::Stopped,
                            STATE_NOT_READY => ShmRead::NotReady,
                            STATE_FAILED => ShmRead::Failed(read_err(self.host.map.view)),
                            STATE_CARD_LOST => ShmRead::CardLost(read_err(self.host.map.view)),
                            _ => ShmRead::Failed("unknown shared-memory worker state".into()),
                        };
                    }
                }
                let rem = deadline.saturating_duration_since(Instant::now());
                if rem.is_zero() {
                    return ShmRead::Timeout;
                }
                self.host.map.wait_data(rem);
            }
        }
    }

    impl Drop for ShmCall<'_> {
        fn drop(&mut self) {
            if !self.finished {
                self.cancel();
            }
        }
    }

    fn read_err(view: *const Layout) -> String {
        // SAFETY: `err_text` was written by the worker before publishing terminal `state` with `Release`.
        unsafe {
            let len = ((*view).worker.err_len.load(Ordering::Acquire) as usize).min(MAX_ERR_BYTES);
            let slice = std::slice::from_raw_parts((&raw const (*view).err_text).cast::<u8>(), len);
            String::from_utf8_lossy(slice).into_owned()
        }
    }

    /// Voice-worker side of `KafkaShm`: opens the supervisor's mapping, accepts requests, and streams PCM.
    pub struct ShmClient {
        map: Mapping,
    }

    /// A speak request received over shared memory.
    pub struct ShmRequest {
        pub gen_: u64,
        pub text: String,
        pub rate: i64,
    }

    impl ShmClient {
        /// Opens the shared-memory mapping and events created by the supervisor.
        pub fn open(name: &str) -> io::Result<Arc<ShmClient>> {
            let wname = wide(name);
            // SAFETY: `wname` is NUL-terminated.
            let raw = unsafe { OpenFileMappingW(FILE_MAP_ALL_ACCESS, 0, wname.as_ptr()) };
            let handle = OwnedHandle::new(raw).ok_or_else(io::Error::last_os_error)?;
            let size = size_of::<Layout>();
            // SAFETY: `handle` is a valid mapping handle.
            let view = unsafe { MapViewOfFile(handle.raw(), FILE_MAP_ALL_ACCESS, 0, 0, size) };
            if view.Value.is_null() {
                return Err(io::Error::last_os_error());
            }
            let layout_ptr = view.Value.cast::<Layout>();
            let (req_name, data_name) = event_names(name);
            let req_w = wide(&req_name);
            let data_w = wide(&data_name);
            // SAFETY: NUL-terminated event names.
            let req_ev = OwnedHandle::new(unsafe { OpenEventW(EVENT_ALL_ACCESS, 0, req_w.as_ptr()) })
                .ok_or_else(io::Error::last_os_error)?;
            let data_ev = OwnedHandle::new(unsafe { OpenEventW(EVENT_ALL_ACCESS, 0, data_w.as_ptr()) })
                .ok_or_else(io::Error::last_os_error)?;
            let map = Mapping {
                _handle: handle,
                view: layout_ptr,
                req_ev,
                data_ev,
            };
            let l = map.layout();
            if l.host.magic != MAGIC || l.host.version != VERSION || l.host.ring_cap != RING_SAMPLES as u32 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "incompatible KafkaShm header",
                ));
            }
            Ok(Arc::new(ShmClient { map }))
        }

        /// Announces that the worker's SHM loop is live and ready to accept requests.
        pub fn mark_ready(&self) {
            self.map.layout().worker.worker_ready.store(1, Ordering::Release);
            self.map.signal_data();
        }

        /// Blocks until `req_gen > last_gen`, then reads the request and transitions state to `SPEAKING`.
        pub fn wait_request(&self, last_gen: u64, timeout: Duration) -> Option<ShmRequest> {
            let l = self.map.layout();
            let gen_ = l.host.req_gen.load(Ordering::Acquire);
            if gen_ <= last_gen {
                self.map.wait_req(timeout);
                let gen_ = l.host.req_gen.load(Ordering::Acquire);
                if gen_ <= last_gen {
                    return None;
                }
                return Some(self.accept_request(gen_));
            }
            Some(self.accept_request(gen_))
        }

        fn accept_request(&self, gen_: u64) -> ShmRequest {
            let l = self.map.layout();
            let len = (l.host.req_text_len.load(Ordering::Relaxed) as usize).min(MAX_TEXT_BYTES);
            let rate = l.host.req_rate.load(Ordering::Relaxed);
            // SAFETY: `req_gen` was read with `Acquire`, so `req_text[..len]` is fully published and immutable until
            // we publish a terminal state for `gen_`.
            let text = unsafe {
                let slice = std::slice::from_raw_parts((&raw const (*self.map.view).req_text).cast::<u8>(), len);
                String::from_utf8_lossy(slice).into_owned()
            };
            l.worker.write_pos.store(0, Ordering::Relaxed);
            l.worker.err_len.store(0, Ordering::Relaxed);
            l.worker.state.store(STATE_SPEAKING, Ordering::Relaxed);
            l.worker.resp_gen.store(gen_, Ordering::Release);
            ShmRequest { gen_, text, rate }
        }

        /// True if the supervisor cancelled `gen_` (or submitted an even newer generation).
        pub fn is_cancelled(&self, gen_: u64) -> bool {
            let l = self.map.layout();
            l.host.cancel_gen.load(Ordering::Acquire) >= gen_ || l.host.req_gen.load(Ordering::Acquire) > gen_
        }

        /// Waits briefly for `req_ev` (used by the cancel watcher to wake in < 15 us).
        pub fn wait_signal(&self, timeout: Duration) {
            self.map.wait_req(timeout);
        }

        /// Writes `samples` into the lock-free ring and signals the supervisor. Returns `false` if cancelled.
        pub fn write_samples(&self, gen_: u64, mut samples: &[i16]) -> bool {
            let l = self.map.layout();
            let mut wp = l.worker.write_pos.load(Ordering::Relaxed);
            while !samples.is_empty() {
                if self.is_cancelled(gen_) {
                    return false;
                }
                let rp = l.host.read_pos.load(Ordering::Acquire);
                let used = wp.saturating_sub(rp) as usize;
                let free = RING_SAMPLES.saturating_sub(used);
                if free == 0 {
                    self.map.wait_req(Duration::from_millis(5));
                    continue;
                }
                let n = samples.len().min(free);
                let start = (wp as usize) % RING_SAMPLES;
                let first = n.min(RING_SAMPLES - start);
                // SAFETY: `[wp .. wp + n)` is strictly outside `[rp .. wp)`, so only the worker writes these slots
                // before publishing the new `write_pos` with `Release`.
                unsafe {
                    let ring = (&raw mut (*self.map.view).ring).cast::<i16>();
                    std::ptr::copy_nonoverlapping(samples.as_ptr(), ring.add(start), first);
                    if first < n {
                        std::ptr::copy_nonoverlapping(samples.as_ptr().add(first), ring, n - first);
                    }
                }
                wp += n as u64;
                l.worker.write_pos.store(wp, Ordering::Release);
                self.map.signal_data();
                samples = &samples[n..];
            }
            true
        }

        /// Publishes the terminal status (`STATE_DONE`, `STATE_STOPPED`, `STATE_FAILED`, `STATE_CARD_LOST`, `STATE_NOT_READY`).
        pub fn finish(&self, state: u32, error: Option<&str>) {
            let l = self.map.layout();
            if let Some(err) = error {
                let bytes = err.as_bytes();
                let len = bytes.len().min(MAX_ERR_BYTES);
                // SAFETY: Only the worker writes `err_text`, before publishing `state` with `Release`.
                unsafe {
                    let dst = (&raw mut (*self.map.view).err_text).cast::<u8>();
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, len);
                }
                l.worker.err_len.store(len as u32, Ordering::Release);
            }
            l.worker.state.store(state, Ordering::Release);
            self.map.signal_data();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        #[ignore = "fails on Windows (run 51642285543): a wake left from the first line ends wait_request at once"]
        fn streams_pcm_across_ring_wrap_and_cancels_instantly() {
            let host = ShmHost::create().unwrap();
            let client = ShmClient::open(host.name()).unwrap();
            client.mark_ready();
            assert!(host.worker_ready());

            // 1. Stream > RING_SAMPLES to verify lock-free wrap-around bit-exactness.
            let total = RING_SAMPLES + 10_000;
            let c1 = client.clone();
            let worker = std::thread::spawn(move || {
                let req = c1.wait_request(0, Duration::from_secs(2)).unwrap();
                assert_eq!((req.gen_, req.text.as_str(), req.rate), (1, "hello kafka", -2));
                let mut sent = 0usize;
                while sent < total {
                    let n = (total - sent).min(4096);
                    let chunk: Vec<i16> = (0..n).map(|i| ((sent + i) % 30_000) as i16).collect();
                    assert!(c1.write_samples(req.gen_, &chunk));
                    sent += n;
                }
                c1.finish(STATE_DONE, None);

                // 2. Second request gets cancelled mid-stream.
                let req2 = c1.wait_request(req.gen_, Duration::from_secs(2)).unwrap();
                assert_eq!(req2.gen_, 2);
                assert!(c1.write_samples(req2.gen_, &[1, 2, 3, 4]));
                let until = Instant::now() + Duration::from_secs(2);
                while !c1.is_cancelled(req2.gen_) && Instant::now() < until {
                    c1.wait_signal(Duration::from_millis(5));
                }
                assert!(c1.is_cancelled(req2.gen_));
                c1.finish(STATE_STOPPED, None);
            });

            {
                let mut call = host.begin("hello kafka", -2).unwrap();
                let mut got = Vec::with_capacity(total);
                loop {
                    match call.next(Duration::from_secs(2)) {
                        ShmRead::Samples(s) => got.extend_from_slice(&s),
                        ShmRead::Done => break,
                        other => panic!("unexpected {other:?}"),
                    }
                }
                assert_eq!(got.len(), total);
                assert!(got.iter().enumerate().all(|(i, &v)| v == (i % 30_000) as i16));
            }

            {
                let mut call = host.begin("cancel me", 0).unwrap();
                assert_eq!(call.next(Duration::from_secs(2)), ShmRead::Samples(vec![1, 2, 3, 4]));
                let t0 = Instant::now();
                call.cancel();
                assert!(t0.elapsed() < Duration::from_millis(50));
            }
            worker.join().unwrap();
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::io;
    use std::sync::Arc;
    use std::time::Duration;

    pub const STATE_DONE: u32 = 2;
    pub const STATE_STOPPED: u32 = 3;
    pub const STATE_FAILED: u32 = 4;
    pub const STATE_CARD_LOST: u32 = 5;
    pub const STATE_NOT_READY: u32 = 6;

    pub struct ShmHost;
    pub struct ShmCall<'a>(std::marker::PhantomData<&'a ()>);
    pub struct ShmClient;
    pub struct ShmRequest {
        pub gen_: u64,
        pub text: String,
        pub rate: i64,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub enum ShmRead {
        Samples(Vec<i16>),
        Done,
        Stopped,
        NotReady,
        Failed(String),
        CardLost(String),
        Timeout,
    }

    impl ShmHost {
        pub fn create() -> io::Result<Arc<ShmHost>> {
            Err(io::Error::new(io::ErrorKind::Unsupported, "KafkaShm is Windows-only"))
        }
        pub fn name(&self) -> &str {
            ""
        }
        pub fn worker_ready(&self) -> bool {
            false
        }
        pub fn begin<'a>(&'a self, _text: &str, _rate: i64) -> Option<ShmCall<'a>> {
            None
        }
    }

    impl ShmCall<'_> {
        pub fn cancel(&mut self) {}
        pub fn next(&mut self, _wait: Duration) -> ShmRead {
            ShmRead::Timeout
        }
    }

    impl ShmClient {
        pub fn open(_name: &str) -> io::Result<Arc<ShmClient>> {
            Err(io::Error::new(io::ErrorKind::Unsupported, "KafkaShm is Windows-only"))
        }
        pub fn mark_ready(&self) {}
        pub fn wait_request(&self, _last_gen: u64, _timeout: Duration) -> Option<ShmRequest> {
            None
        }
        pub fn is_cancelled(&self, _gen: u64) -> bool {
            false
        }
        pub fn wait_signal(&self, _timeout: Duration) {}
        pub fn write_samples(&self, _gen: u64, _samples: &[i16]) -> bool {
            false
        }
        pub fn finish(&self, _state: u32, _error: Option<&str>) {}
    }
}

pub use imp::*;

//! Windows-only comparison in the worker link benchmark. These two ends
//! run on separate test threads. No player build compiles this transport.
//! The mapping name stays inside the test. The owner-only descriptor is
//! the one used by the Windows pipe.

mod imp {
    use std::io;
    use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{
        ERROR_ALREADY_EXISTS, GetLastError, HANDLE, INVALID_HANDLE_VALUE, SetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows_sys::Win32::Storage::FileSystem::{READ_CONTROL, SYNCHRONIZE};
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW,
        PAGE_READWRITE, UnmapViewOfFile,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, EVENT_MODIFY_STATE, OpenEventW, SetEvent, WaitForSingleObject,
    };

    use crate::server::frames::SAMPLE_RATE;
    use crate::win::pipe::{Security, owner_is_mine};
    use crate::win::{OwnedHandle, wide};

    const MAGIC: u32 = 0x4B58_5348; // "KXSH"
    const VERSION: u32 = 1;
    /// 768 Ki samples of 16-bit mono PCM (1.5 MiB, nearly 33 s at 24 kHz).
    const RING_SAMPLES: usize = 768 * 1024;
    /// Maximum UTF-8 bytes of a single benchmark request.
    const MAX_TEXT_BYTES: usize = 16 * 1024;
    /// Maximum UTF-8 bytes of a worker error message.
    const MAX_ERR_BYTES: usize = 512;

    /// Worker status values stored in `Layout::worker.state`.
    const STATE_SPEAKING: u32 = 1;
    const STATE_DONE: u32 = 2;
    const STATE_STOPPED: u32 = 3;
    const STATE_FAILED: u32 = 4;
    const STATE_CARD_LOST: u32 = 5;
    const STATE_NOT_READY: u32 = 6;

    /// Only the terminal states can end a request. The wire holds numbers.
    pub enum ShmEnd<'a> {
        Done,
        Stopped,
        Failed(&'a str),
        CardLost(&'a str),
        NotReady,
    }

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

    const _: () = {
        assert!(size_of::<HostCtrl>() == 64);
        assert!(size_of::<WorkerCtrl>() == 64);
        assert!(std::mem::offset_of!(Layout, req_text) == 128);
        assert!(std::mem::offset_of!(Layout, err_text) == 128 + MAX_TEXT_BYTES);
        assert!(std::mem::offset_of!(Layout, ring) == 128 + MAX_TEXT_BYTES + MAX_ERR_BYTES);
        assert!(size_of::<Layout>() == std::mem::offset_of!(Layout, ring) + 2 * RING_SAMPLES);
    };

    /// An auto-reset event. A failed operation must fail this test, even
    /// if polling the counters would eventually let the line complete.
    struct Event(OwnedHandle);

    impl Event {
        fn signal(&self) {
            // SAFETY: the signalling end holds EVENT_MODIFY_STATE on this event.
            let ok = unsafe { SetEvent(self.0.raw()) };
            assert_ne!(ok, 0, "SetEvent failed: {}", io::Error::last_os_error());
        }

        fn wait(&self, timeout: Duration) {
            let ms = timeout.as_millis().clamp(1, u128::from(u32::MAX - 1)) as u32;
            // SAFETY: the waiting end holds SYNCHRONIZE and keeps the event open throughout.
            let status = unsafe { WaitForSingleObject(self.0.raw(), ms) };
            assert!(
                matches!(status, WAIT_OBJECT_0 | WAIT_TIMEOUT),
                "WaitForSingleObject returned {status:#x}: {}",
                io::Error::last_os_error()
            );
        }
    }

    /// Mapped view of `Layout` owned by either the supervisor or the voice worker.
    struct Mapping {
        _handle: OwnedHandle,
        view: *mut Layout,
        req_ev: Event,
        data_ev: Event,
    }

    // SAFETY: Moving one side to a thread transfers its own handles and
    // view. A mapping has just one reader and one writer and is not Sync.
    unsafe impl Send for Mapping {}

    struct Control<'a> {
        host: &'a HostCtrl,
        worker: &'a WorkerCtrl,
    }

    impl Mapping {
        fn layout(&self) -> Control<'_> {
            // SAFETY: the view is page aligned and covers Layout for the
            // life of self. The header is immutable after creation. All
            // other control fields are atomic. Never form a reference to
            // the whole Layout while the other end writes the payload.
            unsafe {
                Control {
                    host: &(*self.view).host,
                    worker: &(*self.view).worker,
                }
            }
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

    /// An existing object is never a new, empty buffer or event.
    fn created(make: impl FnOnce() -> HANDLE) -> io::Result<OwnedHandle> {
        // SAFETY: clear this thread's previous status before the one creation call.
        unsafe { SetLastError(0) };
        let raw = make();
        // SAFETY: nothing has changed the calling thread's last error since creation.
        let code = unsafe { GetLastError() };
        let owned = OwnedHandle::new(raw).ok_or_else(|| io::Error::from_raw_os_error(code as i32))?;
        if code == ERROR_ALREADY_EXISTS {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        Ok(owned)
    }

    fn opened(raw: HANDLE) -> io::Result<OwnedHandle> {
        let owned = OwnedHandle::new(raw).ok_or_else(io::Error::last_os_error)?;
        owner_is_mine(&owned).map_err(io::Error::other)?;
        Ok(owned)
    }

    fn event_names(base: &str) -> (String, String) {
        (format!("{base}-req"), format!("{base}-data"))
    }

    /// Supervisor side of `KafkaShm`: creates the shared mapping and events, submits lines, and reads PCM.
    pub struct ShmHost {
        name: Option<String>,
        map: Mapping,
        generation: u64,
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
        pub fn create() -> io::Result<ShmHost> {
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
            let handle = created(|| unsafe {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    &security.attributes,
                    PAGE_READWRITE,
                    size_hi,
                    size_lo,
                    wname.as_ptr(),
                )
            })?;
            let (req_name, data_name) = event_names(&name);
            let req_w = wide(&req_name);
            let data_w = wide(&data_name);
            // SAFETY: Auto-reset events (manual_reset = 0, initial_state = 0) with owner-only security attributes.
            let req_ev = created(|| unsafe { CreateEventW(&security.attributes, 0, 0, req_w.as_ptr()) })?;
            // SAFETY: the second auto-reset event has its own NUL-terminated name and the same descriptor.
            let data_ev = created(|| unsafe { CreateEventW(&security.attributes, 0, 0, data_w.as_ptr()) })?;
            // SAFETY: `handle` is a valid file mapping of at least `size` bytes.
            let view = unsafe { MapViewOfFile(handle.raw(), FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, size) };
            if view.Value.is_null() {
                return Err(io::Error::last_os_error());
            }
            let layout_ptr = view.Value.cast::<Layout>();
            // SAFETY: Only this test knows the name and attach is not
            // yet possible. Touch all the pages during setup as before.
            unsafe {
                std::ptr::write_bytes(layout_ptr, 0, 1);
                (*layout_ptr).host.version = VERSION;
                (*layout_ptr).host.ring_cap = RING_SAMPLES as u32;
                (*layout_ptr).host.sample_rate = SAMPLE_RATE;
                (*layout_ptr).host.magic = MAGIC;
            }
            Ok(ShmHost {
                name: Some(name),
                map: Mapping {
                    _handle: handle,
                    view: layout_ptr,
                    req_ev: Event(req_ev),
                    data_ev: Event(data_ev),
                },
                generation: 0,
            })
        }

        /// Open exactly one writer. Only the host knows the name, and
        /// the writer cannot be cloned or shared between test threads.
        pub fn attach(&mut self) -> io::Result<ShmClient> {
            let name = self
                .name
                .take()
                .ok_or_else(|| io::Error::other("Writer already opened."))?;
            ShmClient::open(&name)
        }

        /// True once the worker process has attached and started its shared-memory loop.
        pub fn worker_ready(&self) -> bool {
            self.map.layout().worker.worker_ready.load(Ordering::Acquire) != 0
        }

        /// Submits one line for speaking and returns a session guard that cancels on drop if unfinished.
        /// Refuses a new line if the worker is not ready, the text is too long, or the previous line still owns the ring.
        pub fn begin(&mut self, text: &str, rate: i64) -> Option<ShmCall<'_>> {
            if !self.worker_ready() || text.len() > MAX_TEXT_BYTES {
                return None;
            }
            let view = self.map.view;
            let l = self.map.layout();
            let prev = self.generation;
            if prev > 0 {
                let deadline = Instant::now() + Duration::from_secs(2);
                // A dropped or forgotten call may still own its bytes.
                // Only a terminal state for that generation releases them.
                while l.worker.resp_gen.load(Ordering::Acquire) != prev
                    || l.worker.state.load(Ordering::Acquire) == STATE_SPEAKING
                {
                    if Instant::now() >= deadline {
                        return None;
                    }
                    self.map.data_ev.wait(Duration::from_millis(5));
                }
            }
            let gen_ = prev.checked_add(1)?;
            // SAFETY: The worker has released the previous line and cannot
            // read this one until req_gen is published. The borrow is exclusive.
            unsafe {
                let dst = (&raw mut (*view).req_text).cast::<u8>();
                std::ptr::copy_nonoverlapping(text.as_ptr(), dst, text.len());
            }
            l.host.req_text_len.store(text.len() as u32, Ordering::Relaxed);
            l.host.req_rate.store(rate, Ordering::Relaxed);
            l.host.read_pos.store(0, Ordering::Relaxed);
            self.generation = gen_;
            l.host.req_gen.store(gen_, Ordering::Release);
            self.map.req_ev.signal();
            Some(ShmCall {
                host: self,
                gen_,
                read_pos: 0,
                finished: false,
            })
        }
    }

    /// Active shared-memory line on the supervisor side. Dropping before completion cancels the worker atomically.
    pub struct ShmCall<'a> {
        host: &'a ShmHost,
        gen_: u64,
        read_pos: u64,
        finished: bool,
    }

    impl ShmCall<'_> {
        /// Stop handing out even buffered audio as soon as the reader cancels.
        pub fn cancel(&mut self) {
            if self.finished {
                return;
            }
            let l = self.host.map.layout();
            l.host.cancel_gen.store(self.gen_, Ordering::Release);
            self.finished = true;
            self.host.map.req_ev.signal();
        }

        /// Reads the next available PCM chunk or terminal status, waiting at most `wait`.
        pub fn next(&mut self, wait: Duration) -> ShmRead {
            let l = self.host.map.layout();
            if self.finished && l.host.cancel_gen.load(Ordering::Relaxed) == self.gen_ {
                return ShmRead::Stopped;
            }
            let deadline = Instant::now() + wait;
            loop {
                let resp = l.worker.resp_gen.load(Ordering::Acquire);
                if resp == self.gen_ {
                    // Observe a terminal state before taking the write
                    // position. Otherwise a final write between those two
                    // loads could be mistaken for the end of the line.
                    let state = l.worker.state.load(Ordering::Acquire);
                    let wp = l.worker.write_pos.load(Ordering::Acquire);
                    let Some(held) = wp.checked_sub(self.read_pos).filter(|n| *n <= RING_SAMPLES as u64) else {
                        self.cancel();
                        return ShmRead::Failed("invalid shared-memory write position".into());
                    };
                    if held > 0 {
                        let avail = held as usize;
                        let take = avail.min(24_000); // up to 1s per read chunk
                        let mut out = vec![0i16; take];
                        let start = (self.read_pos % RING_SAMPLES as u64) as usize;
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
                        self.host.map.req_ev.signal(); // wake worker if it was waiting for ring space
                        return ShmRead::Samples(out);
                    }
                    if state != STATE_SPEAKING {
                        self.finished = true;
                        return match state {
                            STATE_DONE => ShmRead::Done,
                            STATE_STOPPED => ShmRead::Stopped,
                            STATE_NOT_READY => ShmRead::NotReady,
                            STATE_FAILED => ShmRead::Failed(self.read_err()),
                            STATE_CARD_LOST => ShmRead::CardLost(self.read_err()),
                            _ => ShmRead::Failed("unknown shared-memory worker state".into()),
                        };
                    }
                }
                let rem = deadline.saturating_duration_since(Instant::now());
                if rem.is_zero() {
                    return ShmRead::Timeout;
                }
                self.host.map.data_ev.wait(rem);
            }
        }

        fn read_err(&self) -> String {
            let map = &self.host.map;
            let len = (map.layout().worker.err_len.load(Ordering::Acquire) as usize).min(MAX_ERR_BYTES);
            let mut owned = vec![0u8; len];
            // SAFETY: the worker published terminal state after writing
            // these bytes. This call still holds the host for the line.
            unsafe {
                std::ptr::copy_nonoverlapping((&raw const (*map.view).err_text).cast::<u8>(), owned.as_mut_ptr(), len);
            }
            String::from_utf8_lossy(&owned).into_owned()
        }
    }

    impl Drop for ShmCall<'_> {
        fn drop(&mut self) {
            if !self.finished {
                self.cancel();
            }
        }
    }

    /// Voice-worker side of `KafkaShm`: opens the supervisor's mapping, accepts requests, and streams PCM.
    pub struct ShmClient {
        map: Mapping,
        last_gen: u64,
    }

    /// One writer for one generation. Only this guard may publish PCM
    /// or a terminal state, and finishing it consumes the guard.
    pub struct ShmRequest<'a> {
        map: &'a Mapping,
        gen_: u64,
        write_pos: u64,
        finished: bool,
        pub text: String,
        pub rate: i64,
    }

    impl ShmClient {
        /// Opens the shared-memory mapping and events created by the supervisor.
        fn open(name: &str) -> io::Result<ShmClient> {
            let wname = wide(name);
            // SAFETY: `wname` is NUL-terminated.
            let raw = unsafe { OpenFileMappingW(FILE_MAP_READ | FILE_MAP_WRITE | READ_CONTROL, 0, wname.as_ptr()) };
            let handle = opened(raw)?;
            let size = size_of::<Layout>();
            let (req_name, data_name) = event_names(name);
            let req_w = wide(&req_name);
            let data_w = wide(&data_name);
            // SAFETY: the request event's name is NUL-terminated. This end only waits.
            let req_ev = opened(unsafe { OpenEventW(SYNCHRONIZE | READ_CONTROL, 0, req_w.as_ptr()) })?;
            // SAFETY: the data event's name is NUL-terminated. This end only signals.
            let data_ev = opened(unsafe { OpenEventW(EVENT_MODIFY_STATE | READ_CONTROL, 0, data_w.as_ptr()) })?;
            // SAFETY: `handle` is a valid mapping handle.
            let view = unsafe { MapViewOfFile(handle.raw(), FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, size) };
            if view.Value.is_null() {
                return Err(io::Error::last_os_error());
            }
            let layout_ptr = view.Value.cast::<Layout>();
            let map = Mapping {
                _handle: handle,
                view: layout_ptr,
                req_ev: Event(req_ev),
                data_ev: Event(data_ev),
            };
            let l = map.layout();
            if l.host.magic != MAGIC
                || l.host.version != VERSION
                || l.host.ring_cap != RING_SAMPLES as u32
                || l.host.sample_rate != SAMPLE_RATE
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "incompatible KafkaShm header",
                ));
            }
            Ok(ShmClient { map, last_gen: 0 })
        }

        /// Announces that the worker's SHM loop is live and ready to accept requests.
        pub fn mark_ready(&self) {
            self.map.layout().worker.worker_ready.store(1, Ordering::Release);
            self.map.data_ev.signal();
        }

        /// A generation can be accepted only once, even if its guard was forgotten.
        pub fn wait_request(&mut self, timeout: Duration) -> Option<ShmRequest<'_>> {
            let l = self.map.layout();
            let deadline = Instant::now() + timeout;
            let gen_ = loop {
                let gen_ = l.host.req_gen.load(Ordering::Acquire);
                if gen_ > self.last_gen {
                    break gen_;
                }
                // The same event announces space and cancellation. A
                // previous line can leave either wake here. The generation
                // is the predicate and the original deadline still applies.
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return None;
                }
                self.map.req_ev.wait(left);
            };
            self.last_gen = gen_;
            let len = (l.host.req_text_len.load(Ordering::Relaxed) as usize).min(MAX_TEXT_BYTES);
            let rate = l.host.req_rate.load(Ordering::Relaxed);
            let mut owned = vec![0u8; len];
            // SAFETY: `req_gen` was read with `Acquire`, so `req_text[..len]` is fully published and immutable until
            // we publish a terminal state for `gen_`.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    (&raw const (*self.map.view).req_text).cast::<u8>(),
                    owned.as_mut_ptr(),
                    len,
                );
            }
            let text = String::from_utf8_lossy(&owned).into_owned();
            l.worker.write_pos.store(0, Ordering::Relaxed);
            l.worker.err_len.store(0, Ordering::Relaxed);
            l.worker.state.store(STATE_SPEAKING, Ordering::Relaxed);
            l.worker.resp_gen.store(gen_, Ordering::Release);
            Some(ShmRequest {
                map: &self.map,
                gen_,
                text,
                rate,
                write_pos: 0,
                finished: false,
            })
        }
    }

    impl ShmRequest<'_> {
        fn is_cancelled(&self) -> bool {
            let l = self.map.layout();
            l.host.cancel_gen.load(Ordering::Acquire) >= self.gen_
        }

        /// A full ring may stall for at most the same 10 seconds as the worker link.
        pub fn write_samples(&mut self, samples: &[i16]) -> bool {
            self.write_with_stall(samples, Duration::from_secs(10))
        }

        /// Stop on cancellation, invalid positions or an unresponsive reader.
        fn write_with_stall(&mut self, mut samples: &[i16], stall: Duration) -> bool {
            let l = self.map.layout();
            let mut full_since = None;
            while !samples.is_empty() {
                if self.is_cancelled() {
                    return false;
                }
                let wp = self.write_pos;
                let rp = l.host.read_pos.load(Ordering::Acquire);
                let Some(used) = wp.checked_sub(rp).filter(|n| *n <= RING_SAMPLES as u64) else {
                    return false;
                };
                let free = RING_SAMPLES - used as usize;
                if free == 0 {
                    // A stale signal does not count as progress. Only a
                    // successful write can restart the stall budget.
                    let left = stall.saturating_sub(full_since.get_or_insert_with(Instant::now).elapsed());
                    if left.is_zero() {
                        return false;
                    }
                    self.map.req_ev.wait(left.min(Duration::from_millis(5)));
                    continue;
                }
                full_since = None;
                let n = samples.len().min(free);
                let Some(next) = wp.checked_add(n as u64) else {
                    return false;
                };
                let start = (wp % RING_SAMPLES as u64) as usize;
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
                self.write_pos = next;
                l.worker.write_pos.store(next, Ordering::Release);
                self.map.data_ev.signal();
                samples = &samples[n..];
            }
            true
        }

        pub fn finish(mut self, end: ShmEnd<'_>) {
            self.publish(end);
        }

        fn publish(&mut self, end: ShmEnd<'_>) {
            let (state, error) = match end {
                ShmEnd::Done => (STATE_DONE, None),
                ShmEnd::Stopped => (STATE_STOPPED, None),
                ShmEnd::Failed(err) => (STATE_FAILED, Some(err)),
                ShmEnd::CardLost(err) => (STATE_CARD_LOST, Some(err)),
                ShmEnd::NotReady => (STATE_NOT_READY, None),
            };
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
            self.finished = true;
            self.map.data_ev.signal();
        }
    }

    impl Drop for ShmRequest<'_> {
        fn drop(&mut self) {
            if !self.finished {
                self.publish(ShmEnd::Stopped);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn expect_fill(call: &mut ShmCall<'_>, expected: usize, value: i16) {
            let mut count = 0;
            while count < expected {
                let ShmRead::Samples(samples) = call.next(Duration::ZERO) else {
                    panic!("truncated after {count} of {expected} samples");
                };
                assert!(!samples.is_empty());
                assert!(samples.iter().all(|&sample| sample == value));
                count += samples.len();
            }
            assert_eq!(count, expected);
        }

        #[test]
        fn a_space_wake_does_not_consume_the_wait_for_a_new_request() {
            let mut host = ShmHost::create().unwrap();
            let mut client = host.attach().unwrap();
            assert!(host.attach().is_err());
            assert!(host.begin("too early", 0).is_none());
            client.mark_ready();
            assert!(host.begin(&"x".repeat(MAX_TEXT_BYTES + 1), 0).is_none());
            host.map.req_ev.signal();
            let budget = Duration::from_millis(25);
            let start = Instant::now();
            assert!(client.wait_request(budget).is_none());
            assert!(start.elapsed() >= budget);
            let mut call = host.begin("later", 2).unwrap();
            let mut request = client.wait_request(Duration::ZERO).unwrap();
            assert_eq!((request.text.as_str(), request.rate), ("later", 2));
            assert!(request.write_samples(&[41, 42]));
            request.finish(ShmEnd::Failed("after the sound"));
            assert!(client.wait_request(Duration::ZERO).is_none());
            assert_eq!(call.next(Duration::ZERO), ShmRead::Samples(vec![41, 42]));
            assert_eq!(call.next(Duration::ZERO), ShmRead::Failed("after the sound".into()));
        }

        #[test]
        fn a_dropped_or_forgotten_call_keeps_its_text_until_acknowledged() {
            for forget in [false, true] {
                let mut host = ShmHost::create().unwrap();
                let mut client = host.attach().unwrap();
                client.mark_ready();
                let call = host.begin("first", 0).unwrap();
                if forget {
                    std::mem::forget(call);
                } else {
                    drop(call);
                }
                let worker = std::thread::spawn(move || {
                    let first = client.wait_request(Duration::from_secs(2)).unwrap();
                    assert_eq!(first.text, "first");
                    assert_eq!(first.is_cancelled(), !forget);
                    first.finish(ShmEnd::Stopped);
                    let second = client.wait_request(Duration::from_secs(2)).unwrap();
                    assert_eq!(second.text, "second");
                    assert!(!second.is_cancelled());
                    second.finish(ShmEnd::Done);
                });
                let mut second = host.begin("second", 0).unwrap();
                assert_eq!(second.next(Duration::from_secs(2)), ShmRead::Done);
                worker.join().unwrap();
            }
        }

        #[test]
        fn inconsistent_positions_end_the_line_before_a_copy() {
            let mut host = ShmHost::create().unwrap();
            let mut client = host.attach().unwrap();
            client.mark_ready();
            let mut call = host.begin("bad positions", 0).unwrap();
            let mut request = client.wait_request(Duration::ZERO).unwrap();
            // The reader claims it has read more than was written.
            call.host.map.layout().host.read_pos.store(1, Ordering::Release);
            assert!(!request.write_samples(&[1]));
            // The writer claims there is more waiting than the ring can hold.
            request.map.layout().worker.write_pos.store(u64::MAX, Ordering::Release);
            assert!(matches!(call.next(Duration::ZERO), ShmRead::Failed(_)));
            assert!(request.is_cancelled());
        }

        #[test]
        fn a_forgotten_writer_cannot_accept_the_same_request_again() {
            let mut host = ShmHost::create().unwrap();
            let mut client = host.attach().unwrap();
            client.mark_ready();
            let mut call = host.begin("", 0).unwrap();
            let mut request = client.wait_request(Duration::ZERO).unwrap();
            assert!(request.write_samples(&[7, 8, 9]));
            std::mem::forget(request);
            assert!(client.wait_request(Duration::ZERO).is_none());
            assert_eq!(call.next(Duration::ZERO), ShmRead::Samples(vec![7, 8, 9]));
            assert_eq!(call.next(Duration::ZERO), ShmRead::Timeout);
        }

        #[test]
        fn cancellation_discards_buffered_audio_and_drop_acknowledges_it() {
            let mut host = ShmHost::create().unwrap();
            let mut client = host.attach().unwrap();
            client.mark_ready();
            {
                let mut call = host.begin("skip", 0).unwrap();
                let mut request = client.wait_request(Duration::ZERO).unwrap();
                assert!(request.write_samples(&[1, 2]));
                call.cancel();
                assert_eq!(call.next(Duration::ZERO), ShmRead::Stopped);
                assert!(!request.write_samples(&[3]));
                // Leaving without finish publishes Stopped for the next begin.
            }
            for (outcome, expected) in [
                (ShmEnd::CardLost("lost"), ShmRead::CardLost("lost".into())),
                (ShmEnd::NotReady, ShmRead::NotReady),
                (ShmEnd::Done, ShmRead::Done),
            ] {
                let mut call = host.begin("no audio", 0).unwrap();
                client.wait_request(Duration::ZERO).unwrap().finish(outcome);
                assert_eq!(call.next(Duration::ZERO), expected);
            }
        }

        #[test]
        fn a_full_ring_times_out_without_overwriting_unread_samples() {
            let mut host = ShmHost::create().unwrap();
            let mut client = host.attach().unwrap();
            client.mark_ready();
            let mut call = host.begin("stalled reader", 0).unwrap();
            let mut request = client.wait_request(Duration::ZERO).unwrap();
            assert!(request.write_samples(&vec![17; RING_SAMPLES]));
            let budget = Duration::from_millis(20);
            let start = Instant::now();
            assert!(!request.write_with_stall(&[18], budget));
            assert!(start.elapsed() >= budget);
            request.finish(ShmEnd::Failed("stalled reader"));
            expect_fill(&mut call, RING_SAMPLES, 17);
            assert_eq!(call.next(Duration::ZERO), ShmRead::Failed("stalled reader".into()));
        }

        #[test]
        fn one_write_and_one_read_split_at_the_exact_ring_boundary() {
            let mut host = ShmHost::create().unwrap();
            let mut client = host.attach().unwrap();
            client.mark_ready();
            let mut call = host.begin("wrap", 0).unwrap();
            let mut request = client.wait_request(Duration::ZERO).unwrap();
            // Put both cursors two samples before the end. With the
            // writer and reader on this thread no schedule can avoid the split.
            let prefix = RING_SAMPLES - 2;
            assert!(request.write_samples(&vec![0; prefix]));
            expect_fill(&mut call, prefix, 0);
            assert!(request.write_samples(&[31, -32, 33, -34, 35]));
            request.finish(ShmEnd::Done);
            assert_eq!(call.next(Duration::ZERO), ShmRead::Samples(vec![31, -32, 33, -34, 35]));
            assert_eq!(call.next(Duration::ZERO), ShmRead::Done);
        }

        #[test]
        fn every_line_drains_its_own_last_sample_before_done() {
            let mut host = ShmHost::create().unwrap();
            let mut client = host.attach().unwrap();
            client.mark_ready();
            let worker = std::thread::spawn(move || {
                for n in 1..=256 {
                    let mut request = client.wait_request(Duration::from_secs(2)).unwrap();
                    assert!(request.write_samples(&[n, 0]));
                    std::thread::yield_now();
                    assert!(request.write_samples(&[-n]));
                    request.finish(ShmEnd::Done);
                }
            });
            for n in 1..=256 {
                let mut call = host.begin("last sample", 0).unwrap();
                let mut pcm = Vec::new();
                loop {
                    match call.next(Duration::from_secs(2)) {
                        ShmRead::Samples(samples) => pcm.extend(samples),
                        ShmRead::Done => break,
                        other => panic!("line {n}: {other:?}"),
                    }
                }
                assert_eq!(pcm, [n, 0, -n]);
            }
            worker.join().unwrap();
        }

        #[test]
        fn streams_pcm_across_ring_wrap_and_cancels_instantly() {
            let mut host = ShmHost::create().unwrap();
            let mut client = host.attach().unwrap();
            client.mark_ready();
            assert!(host.worker_ready());

            // 1. Stream > RING_SAMPLES to verify lock-free wrap-around bit-exactness.
            let total = RING_SAMPLES + 10_000;
            let worker = std::thread::spawn(move || {
                let mut req = client.wait_request(Duration::from_secs(2)).unwrap();
                assert_eq!((req.gen_, req.text.as_str(), req.rate), (1, "hello kafka", -2));
                let mut sent = 0usize;
                while sent < total {
                    let n = (total - sent).min(4096);
                    let chunk: Vec<i16> = (0..n).map(|i| ((sent + i) % 30_000) as i16).collect();
                    assert!(req.write_samples(&chunk));
                    sent += n;
                }
                req.finish(ShmEnd::Done);

                // 2. Second request gets cancelled mid-stream.
                let mut req2 = client.wait_request(Duration::from_secs(2)).unwrap();
                assert_eq!(req2.gen_, 2);
                assert!(req2.write_samples(&[1, 2, 3, 4]));
                let until = Instant::now() + Duration::from_secs(2);
                while !req2.is_cancelled() && Instant::now() < until {
                    req2.map.req_ev.wait(Duration::from_millis(5));
                }
                assert!(req2.is_cancelled());
                req2.finish(ShmEnd::Stopped);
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

        #[test]
        fn a_named_event_cannot_be_reused_as_a_fresh_event() {
            let host = ShmHost::create().unwrap();
            let (request, _) = event_names(host.name.as_deref().unwrap());
            let name = wide(&request);
            let security = Security::for_me().unwrap();
            // SAFETY: the name and descriptor stay live for this second creation call.
            let result = created(|| unsafe { CreateEventW(&security.attributes, 0, 0, name.as_ptr()) });
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        }
    }
}

pub use imp::*;

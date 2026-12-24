//! R2: the bridge's side of the TTS server's named pipe (`\\.\pipe\KafkaTTS-<the user's SID>`, served
//! by the Rust supervisor with `Transport` pipe). The same HTTP/1.1 request and frames as on TCP, but
//! the pipe stays open between runs, so a run costs no connection and no reader thread.
//!
//! Safety rules: the pipe is opened at the identification level only (its server can never act as
//! this process), and before a byte is sent the server process must run as this process's user
//! (anyone may make a pipe by that name while the server's is not there). When there is no such pipe,
//! or it does not open, a run goes over the port, as it must when the Python server had to step in
//! for the Rust one; but port 41729 is there for every account on the PC, so only when the server
//! behind it runs as this user too (`owner.rs`). Failing that it goes to the fallback voice. All this
//! is for `Transport` pipe, the default, and for a process that has met the server's pipe. Otherwise
//! (a player saved `http`, or keeps the Python server) no pipe is even looked for, and a run goes over
//! the port as before R2.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_BUSY,
    ERROR_PIPE_NOT_CONNECTED, GENERIC_READ, GENERIC_WRITE, HANDLE, WAIT_OBJECT_0, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING, ReadFile, SECURITY_IDENTIFICATION,
    SECURITY_SQOS_PRESENT, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{PeekNamedPipe, WaitNamedPipeW};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{HSTRING, PCWSTR};

use crate::client::{self, AudioSink, Chunk, Outcome, ServerConfig, Transport};
use crate::{log, owner};

/// What the process keeps between runs: the open pipe for each name, the names whose server's pipe it
/// has met, and those it last found no pipe for (the log says so once, not for every line).
struct State {
    kept: Vec<(String, Conn)>,
    seen: Vec<String>,
    missing: Vec<String>,
}

static STATE: Mutex<State> = Mutex::new(State {
    kept: Vec::new(),
    seen: Vec::new(),
    missing: Vec::new(),
});

/// Where a run went, or is to go.
#[derive(Debug, PartialEq)]
pub enum Run {
    /// Over the pipe, and this came of it.
    Said(Outcome),
    /// Over the port, as before R2: `Transport` http.
    OverPort,
    /// The TTS server's pipe is not to be had, and why: over the port if the server there is this user's.
    NoPipe(String),
}

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn seen(name: &str) -> bool {
    state().seen.iter().any(|n| n == name)
}

/// Whether runs go over the port, and nobody's pipe is touched: when `Transport` is http (a player
/// saved it, or keeps the Python server) and this process never met the server's pipe.
fn over_the_port(cfg: &ServerConfig) -> bool {
    cfg.transport == Transport::Http && !seen(&cfg.pipe)
}

/// Says `text` over the pipe, or says where else the run is to go.
pub fn speak(cfg: &ServerConfig, text: &str, rate: i32, sink: &mut dyn AudioSink) -> Run {
    if over_the_port(cfg) {
        return Run::OverPort;
    }
    let started = Instant::now();
    let request = client::request_with(cfg, text, rate, "keep-alive");
    // A kept pipe the server has since closed fails before any reply: then once more on a new one.
    for _ in 0..2 {
        // A kept pipe whose server has gone (it stopped or restarted) is closed here, not written to.
        let kept = take_kept(&cfg.pipe).filter(Conn::alive);
        let reused = kept.is_some();
        let mut conn = match kept {
            Some(conn) => conn,
            None => match open(cfg) {
                Ok(conn) => conn,
                Err(why) => return Run::NoPipe(why),
            },
        };
        if let Err(e) = conn.write_all(&request, Duration::from_secs(2)) {
            if reused {
                continue;
            }
            return Run::Said(Outcome::Unavailable(format!("request not sent over the pipe: {e}")));
        }
        let mut replied = false;
        let mut ended_early = false;
        let mut next = |wait: Duration| {
            let chunk = conn.next(wait);
            match &chunk {
                Chunk::Data(_) => replied = true,
                Chunk::End | Chunk::Error(_) if !replied => ended_early = true,
                _ => {}
            }
            chunk
        };
        let (outcome, keep) = client::play(cfg, started, &mut next, sink);
        if reused && ended_early {
            continue;
        }
        if keep && !conn.pending {
            put_kept(&cfg.pipe, conn);
        }
        // Otherwise the pipe closes here: after a skip, the server hears the hang-up and stops.
        return Run::Said(outcome);
    }
    Run::Said(Outcome::Unavailable("the pipe closed twice before a reply".into()))
}

/// Whether the server's pipe is there; `None` when runs go over the port and no pipe is looked for.
pub fn reachable(cfg: &ServerConfig) -> Option<bool> {
    if over_the_port(cfg) {
        return None;
    }
    if let Some(conn) = take_kept(&cfg.pipe).filter(Conn::alive) {
        put_kept(&cfg.pipe, conn);
        return Some(true);
    }
    Some(open(cfg).is_ok())
}

/// Takes this pipe's kept connection out of the state, if any.
fn take_kept(name: &str) -> Option<Conn> {
    let mut st = state();
    let at = st.kept.iter().position(|(n, _)| n == name);
    at.map(|i| st.kept.swap_remove(i).1)
}

/// Keeps `conn` for the next run, unless another is kept already.
fn put_kept(name: &str, conn: Conn) {
    let mut st = state();
    if !st.kept.iter().any(|(n, _)| n == name) {
        st.kept.push((name.to_string(), conn));
    }
}

/// Opens the server's pipe and checks its server's user, or says why a run cannot go over it. The log
/// says when the pipe is first met, and when it is first missed.
fn open(cfg: &ServerConfig) -> Result<Conn, String> {
    let missed_before = state().missing.contains(&cfg.pipe);
    let patience = if missed_before { PATIENCE_AFTER_A_MISS } else { PATIENCE };
    let why = match Conn::open(&cfg.pipe, patience) {
        Ok(conn) => {
            let mut st = state();
            let missed = st.missing.iter().position(|n| *n == cfg.pipe);
            if let Some(at) = missed {
                st.missing.swap_remove(at);
            }
            let first = !st.seen.contains(&cfg.pipe);
            if first {
                st.seen.push(cfg.pipe.clone());
            }
            drop(st);
            if first || missed.is_some() {
                log::write(&format!("the TTS server's pipe {} is open: runs go over it", cfg.pipe));
            }
            return Ok(conn);
        }
        Err(Open::NotThere) => format!("the TTS server's pipe {} is not there", cfg.pipe),
        Err(Open::NotServed) => format!("nobody serves the TTS server's pipe {}", cfg.pipe),
        Err(Open::NotOurs(why)) => format!("{} is not the TTS server's pipe: {why}", cfg.pipe),
        Err(Open::Failed(why)) => format!("cannot open the TTS server's pipe {} ({why})", cfg.pipe),
    };
    let mut st = state();
    if !st.missing.contains(&cfg.pipe) {
        st.missing.push(cfg.pipe.clone());
        drop(st);
        log::write(&format!(
            "{why}: until it opens runs go over port {} if the server there is this user's",
            cfg.port
        ));
    }
    Err(why)
}

/// How long a busy pipe is waited for. The server always keeps an instance free, but for the moment it
/// takes to make the next one. So a pipe that stays busy is one whose server has gone while another
/// program (a second WoW) still holds its end of it, which keeps the name there.
const PATIENCE: Duration = Duration::from_millis(100);
/// The same once the pipe has been missed, so that every line until it is back waits next to nothing,
/// and the first one after a restart still gets in when the app is just being let in too.
const PATIENCE_AFTER_A_MISS: Duration = Duration::from_millis(20);

enum Open {
    NotThere,
    /// Its name is there, but no instance took this client in time.
    NotServed,
    NotOurs(String),
    Failed(String),
}

fn is_gone(code: WIN32_ERROR) -> bool {
    code == ERROR_BROKEN_PIPE || code == ERROR_PIPE_NOT_CONNECTED || code == ERROR_NO_DATA
}

/// One open pipe, read with an overlapped read that may stay pending between waits (so a wait can
/// end every `poll` to look whether SAPI stopped the line, without losing bytes or a thread).
struct Conn {
    handle: HANDLE,
    event: HANDLE,
    ov: Box<OVERLAPPED>,
    buf: Box<[u8]>,
    pending: bool,
}

// SAFETY: the handles are process-wide kernel handles; the OVERLAPPED and buffer are on the heap and
// only used by whoever holds the Conn (one thread at a time, through the state's mutex).
unsafe impl Send for Conn {}

impl Conn {
    fn open(name: &str, patience: Duration) -> Result<Conn, Open> {
        let until = Instant::now() + patience;
        let wide = HSTRING::from(name);
        let handle = loop {
            // SAFETY: opens the pipe for this process; the handle is owned by the Conn below.
            let opened = unsafe {
                CreateFileW(
                    &wide,
                    (GENERIC_READ | GENERIC_WRITE).0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    None,
                )
            };
            match opened {
                Ok(handle) => break handle,
                Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return Err(Open::NotThere),
                Err(e) if e.code() == ERROR_PIPE_BUSY.to_hresult() => {
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(Open::NotServed);
                    }
                    // SAFETY: waits at most `left` for a free instance.
                    let _ = unsafe { WaitNamedPipeW(&wide, left.as_millis().max(1) as u32) };
                }
                Err(e) => return Err(Open::Failed(e.message())),
            }
        };
        // SAFETY: a manual-reset event, owned by the Conn.
        let event = match unsafe { CreateEventW(None, true, false, PCWSTR::null()) } {
            Ok(event) => event,
            Err(e) => {
                // SAFETY: the pipe handle was opened above and is not used again.
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err(Open::Failed(e.message()));
            }
        };
        let conn = Conn {
            handle,
            event,
            // SAFETY: OVERLAPPED is plain data; all zero is its initial state.
            ov: Box::new(unsafe { std::mem::zeroed() }),
            buf: vec![0u8; 32 * 1024].into_boxed_slice(),
            pending: false,
        };
        owner::pipe_is_mine(handle).map_err(Open::NotOurs)?;
        Ok(conn)
    }

    /// Whether the server's end is still there (a peek, which takes nothing).
    fn alive(&self) -> bool {
        // SAFETY: peeks without a buffer; the handle is open.
        !self.pending && unsafe { PeekNamedPipe(self.handle, None, 0, None, None, None) }.is_ok()
    }

    /// Writes all of `data` (no read may be pending), giving up after `timeout`.
    fn write_all(&mut self, mut data: &[u8], timeout: Duration) -> Result<(), String> {
        debug_assert!(!self.pending);
        let until = Instant::now() + timeout;
        // SAFETY: a manual-reset event for the writes, closed below.
        let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.map_err(|e| e.message())?;
        let result = (|| {
            while !data.is_empty() {
                // SAFETY: OVERLAPPED is plain data.
                let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
                ov.hEvent = event;
                let mut moved = 0u32;
                // SAFETY: `data` and `ov` outlive the operation: it is waited for below, or
                // cancelled and waited for.
                unsafe {
                    if let Err(e) = WriteFile(self.handle, Some(data), None, Some(&mut ov)) {
                        if e.code() != ERROR_IO_PENDING.to_hresult() {
                            return Err(e.message());
                        }
                        let left = until.saturating_duration_since(Instant::now()).as_millis().max(1) as u32;
                        if WaitForSingleObject(event, left) != WAIT_OBJECT_0 {
                            let _ = CancelIoEx(self.handle, Some(&ov));
                            let _ = GetOverlappedResult(self.handle, &ov, &mut moved, true);
                            return Err("the pipe took nothing for too long".into());
                        }
                    }
                    GetOverlappedResult(self.handle, &ov, &mut moved, false).map_err(|e| e.message())?;
                }
                if moved == 0 {
                    return Err("the pipe took nothing".into());
                }
                data = &data[moved as usize..];
            }
            Ok(())
        })();
        // SAFETY: the event was made above; no operation uses it any more.
        unsafe {
            let _ = CloseHandle(event);
        }
        result
    }

    /// The next chunk of the reply, waiting at most `wait` (a read still going on stays pending).
    fn next(&mut self, wait: Duration) -> Chunk {
        // SAFETY: the read writes into `buf` and `ov`, both on the heap and owned by the Conn; a
        // pending read is cancelled and waited for before they go (Drop).
        unsafe {
            if !self.pending {
                *self.ov = std::mem::zeroed();
                self.ov.hEvent = self.event;
                match ReadFile(self.handle, Some(&mut self.buf), None, Some(&mut *self.ov)) {
                    Ok(()) => {}
                    Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {}
                    Err(e) => return gone_or(e),
                }
                self.pending = true;
            }
            if WaitForSingleObject(self.event, wait.as_millis().max(1) as u32) != WAIT_OBJECT_0 {
                return Chunk::Timeout;
            }
            self.pending = false;
            let mut moved = 0u32;
            match GetOverlappedResult(self.handle, &*self.ov, &mut moved, false) {
                Ok(()) if moved == 0 => Chunk::End,
                Ok(()) => Chunk::Data(self.buf[..moved as usize].to_vec()),
                Err(e) => gone_or(e),
            }
        }
    }
}

fn gone_or(e: windows::core::Error) -> Chunk {
    if is_gone(WIN32_ERROR::from_error(&e).unwrap_or_default()) {
        Chunk::End
    } else {
        Chunk::Error(std::io::Error::other(e.message()))
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        // SAFETY: a pending read is cancelled and waited for before its buffer goes; then the
        // handles this Conn owns are closed.
        unsafe {
            if self.pending {
                let _ = CancelIoEx(self.handle, Some(&*self.ov));
                let mut moved = 0u32;
                let _ = GetOverlappedResult(self.handle, &*self.ov, &mut moved, true);
            }
            let _ = CloseHandle(self.event);
            let _ = CloseHandle(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::{FlushFileBuffers, PIPE_ACCESS_DUPLEX, PIPE_ACCESS_INBOUND};
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };

    struct VecSink {
        samples: Vec<i16>,
        abort_after: Option<usize>,
    }

    impl AudioSink for VecSink {
        fn aborted(&mut self) -> bool {
            self.abort_after.is_some_and(|n| self.samples.len() >= n)
        }
        fn write(&mut self, samples: &[i16]) -> bool {
            self.samples.extend_from_slice(samples);
            true
        }
    }

    fn sink() -> VecSink {
        VecSink {
            samples: Vec::new(),
            abort_after: None,
        }
    }

    fn name(tag: &str) -> String {
        format!(r"\\.\pipe\KafkaTTS-bridge-{tag}-{}", std::process::id())
    }

    fn frames(chunks: &[Vec<i16>]) -> Vec<u8> {
        let mut out = Vec::new();
        for chunk in chunks {
            out.extend_from_slice(&((chunk.len() * 2) as u32).to_le_bytes());
            for s in chunk {
                out.extend_from_slice(&s.to_le_bytes());
            }
        }
        out.extend_from_slice(&0u32.to_le_bytes());
        out
    }

    fn reply(chunks: &[Vec<i16>]) -> Vec<u8> {
        let mut out = b"HTTP/1.1 200 OK\r\nX-Sample-Rate: 24000\r\nConnection: keep-alive\r\n\r\n".to_vec();
        out.extend(frames(chunks));
        out
    }

    /// A stand-in server on the pipe `name`, with plain blocking I/O: every request gets `reply`.
    /// Counts the connections (instances) clients opened and the requests that came.
    struct Stub {
        connections: Arc<AtomicUsize>,
        requests: Arc<AtomicUsize>,
    }

    fn stub(name: &str, reply: Vec<u8>) -> Stub {
        stub_with(name, reply, false)
    }

    /// Security attributes like the server's: owned by this user, open to this user only. (Left to
    /// the defaults, an elevated test run's pipe would be owned by Administrators, and refused.)
    struct Attributes(SECURITY_ATTRIBUTES);

    // SAFETY: the descriptor is a block that lives as long as the test process; nothing frees it.
    unsafe impl Send for Attributes {}

    fn mine() -> Attributes {
        let sid = owner::my_pipe_name().strip_prefix(client::PIPE_PREFIX).unwrap();
        assert!(sid.starts_with("S-1-5-"), "{sid}");
        let sddl = HSTRING::from(format!("O:{sid}D:P(A;;GA;;;{sid})"));
        // SAFETY: test-only calls; the string and the descriptor are kept for the process's life.
        unsafe {
            let mut descriptor = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(&sddl, SDDL_REVISION_1, &mut descriptor, None)
                .unwrap();
            Attributes(SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor.0,
                bInheritHandle: false.into(),
            })
        }
    }

    /// As `stub`, but each instance may close after its first reply (as a server that stopped).
    fn stub_with(name: &str, reply: Vec<u8>, close_after_reply: bool) -> Stub {
        let attributes = mine();
        let connections = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(AtomicUsize::new(0));
        let (c, r, name) = (connections.clone(), requests.clone(), HSTRING::from(name));
        let ready = Arc::new(std::sync::Barrier::new(2));
        let go = ready.clone();
        std::thread::spawn(move || {
            // The whole wrapper moves here, not just its (not Send) field
            let attributes = attributes;
            let mut first = true;
            loop {
                // SAFETY: a plain instance of the test pipe; closed when its client is done.
                let pipe = unsafe {
                    CreateNamedPipeW(
                        &name,
                        PIPE_ACCESS_DUPLEX,
                        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                        PIPE_UNLIMITED_INSTANCES,
                        65536,
                        65536,
                        0,
                        Some(&attributes.0),
                    )
                };
                if first {
                    go.wait();
                    first = false;
                }
                // SAFETY: waits for a client on that instance.
                let _ = unsafe { ConnectNamedPipe(pipe, None) };
                c.fetch_add(1, Ordering::SeqCst);
                let (r, reply) = (r.clone(), reply.clone());
                // A kernel handle is a plain number any thread may use.
                let raw = pipe.0 as usize;
                std::thread::spawn(move || {
                    let pipe = HANDLE(raw as *mut std::ffi::c_void);
                    let mut request = Vec::new();
                    let mut buf = [0u8; 4096];
                    loop {
                        let mut n = 0u32;
                        // SAFETY: blocking reads and writes on this instance only.
                        if unsafe { ReadFile(pipe, Some(&mut buf), Some(&mut n), None) }.is_err() || n == 0 {
                            break;
                        }
                        request.extend_from_slice(&buf[..n as usize]);
                        if request.windows(4).any(|w| w == b"\r\n\r\n") && request.ends_with(b"}") {
                            request.clear();
                            r.fetch_add(1, Ordering::SeqCst);
                            let mut put = 0u32;
                            // SAFETY: as above.
                            if unsafe { WriteFile(pipe, Some(&reply), Some(&mut put), None) }.is_err() {
                                break;
                            }
                            // SAFETY: as above.
                            let _ = unsafe { FlushFileBuffers(pipe) };
                            if close_after_reply {
                                break;
                            }
                        }
                    }
                    // SAFETY: this thread owns the instance.
                    unsafe {
                        let _ = CloseHandle(pipe);
                    }
                });
            }
        });
        ready.wait();
        Stub { connections, requests }
    }

    fn cfg(pipe: &str, transport: Transport) -> ServerConfig {
        ServerConfig {
            pipe: pipe.into(),
            transport,
            // A port nothing listens on: a run that went to it would show
            port: 9,
            first_audio_timeout: Duration::from_millis(1500),
            ..ServerConfig::default()
        }
    }

    #[test]
    fn runs_share_one_pipe() {
        let name = name("share");
        let stub = stub(&name, reply(&[vec![1, 2, 3], vec![4]]));
        let cfg = cfg(&name, Transport::Pipe);
        for _ in 0..3 {
            let mut out = sink();
            let run = speak(&cfg, "hi", 0, &mut out);
            assert!(
                matches!(run, Run::Said(Outcome::Completed { samples: 4, .. })),
                "{run:?}"
            );
            assert_eq!(out.samples, vec![1, 2, 3, 4]);
        }
        assert_eq!(stub.requests.load(Ordering::SeqCst), 3);
        assert_eq!(stub.connections.load(Ordering::SeqCst), 1, "one pipe for every run");
        assert_eq!(reachable(&cfg), Some(true));
    }

    #[test]
    fn with_the_default_setting_no_pipe_is_even_looked_for() {
        // One is there, and it is this user's: nothing opens it, so a pipe that someone made by the
        // server's name can neither take a line nor hold one up
        let name = name("default");
        let stub = stub(&name, reply(&[vec![1]]));
        let http = cfg(&name, Transport::Http);
        assert_eq!(speak(&http, "hi", 0, &mut sink()), Run::OverPort);
        assert_eq!(reachable(&http), None);
        let run = speak(&cfg(&name, Transport::Pipe), "hi", 0, &mut sink());
        assert!(matches!(run, Run::Said(Outcome::Completed { .. })), "{run:?}");
        assert_eq!(
            stub.connections.load(Ordering::SeqCst),
            1,
            "only the run with the setting on pipe"
        );
    }

    #[test]
    fn without_a_pipe_a_run_is_sent_on_with_the_reason() {
        let name = name("absent");
        assert_eq!(speak(&cfg(&name, Transport::Http), "hi", 0, &mut sink()), Run::OverPort);
        let started = Instant::now();
        let run = speak(&cfg(&name, Transport::Pipe), "hi", 0, &mut sink());
        assert!(
            matches!(run, Run::NoPipe(ref why) if why.ends_with("is not there")),
            "{run:?}"
        );
        assert!(started.elapsed() < Duration::from_millis(500));
        assert_eq!(reachable(&cfg(&name, Transport::Pipe)), Some(false));
        assert_eq!(reachable(&cfg(&name, Transport::Http)), None);
    }

    /// The server has gone, but another program still holds its end of the pipe: the name is there, and busy for good.
    #[test]
    fn a_pipe_nobody_serves_any_more_holds_no_line_up() {
        let name = name("dead");
        let attributes = mine();
        // One instance, taken by another client, and no server to make the next
        // SAFETY: a plain instance of the test pipe and a client's end of it; both live as long as the test process.
        let _ends = unsafe {
            let server = CreateNamedPipeW(
                &HSTRING::from(&name),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                4096,
                4096,
                0,
                Some(&attributes.0),
            );
            (
                server,
                Conn::open(&name, PATIENCE)
                    .map_err(|_| "the first client gets in")
                    .unwrap(),
            )
        };
        let cfg = ServerConfig {
            // Not what a busy pipe is waited for
            connect_timeout: Duration::from_secs(60),
            ..cfg(&name, Transport::Pipe)
        };
        let line = || {
            let started = Instant::now();
            let run = speak(&cfg, "hi", 0, &mut sink());
            assert!(
                matches!(run, Run::NoPipe(ref why) if why.starts_with("nobody serves")),
                "{run:?}"
            );
            started.elapsed()
        };
        let first = line();
        assert!(first < Duration::from_secs(5), "{first:?}");
        // The lines after it wait less than that one: many together, as a busy PC may hold a single one up
        let next: Duration = (0..20).map(|_| line()).sum();
        assert!(next < 20 * PATIENCE, "{next:?}, after a first one of {first:?}");
    }

    /// Something holds the server's name and lets nobody in, so the Rust server could not start and the Python one
    /// stepped in: its port has the run, not the fallback voice.
    #[test]
    fn a_pipe_that_does_not_open_sends_a_run_on_too() {
        let name = name("shut");
        // SAFETY: an instance that only takes what a client writes, so that opening it to read is refused; it lives as
        // long as the test process.
        let shut = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(&name),
                PIPE_ACCESS_INBOUND,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                4096,
                4096,
                0,
                None,
            )
        };
        assert!(!shut.is_invalid());
        let cfg = cfg(&name, Transport::Pipe);
        let run = speak(&cfg, "hi", 0, &mut sink());
        assert!(
            matches!(run, Run::NoPipe(ref why) if why.starts_with("cannot open")),
            "{run:?}"
        );
        assert_eq!(reachable(&cfg), Some(false));
    }

    #[test]
    fn once_the_pipe_was_met_it_is_looked_for_first() {
        let name = name("met");
        let stub = stub(&name, reply(&[vec![5]]));
        assert!(!seen(&name));
        speak(&cfg(&name, Transport::Pipe), "hi", 0, &mut sink());
        assert!(seen(&name));
        // Set back to http while the program runs: its runs stay on the pipe it has met.
        let http = cfg(&name, Transport::Http);
        let run = speak(&http, "hi", 0, &mut sink());
        assert!(matches!(run, Run::Said(Outcome::Completed { .. })), "{run:?}");
        assert_eq!(stub.requests.load(Ordering::SeqCst), 2);
        // Should that pipe go (the stand-in's cannot, so a name with no server behind it is taken to be met), a
        // run is not simply let onto the port, as with http: the server there must be this user's.
        let gone = ServerConfig {
            pipe: format!("{name}-gone"),
            ..http
        };
        state().seen.push(gone.pipe.clone());
        assert!(matches!(speak(&gone, "hi", 0, &mut sink()), Run::NoPipe(_)));
        assert_eq!(reachable(&gone), Some(false));
    }

    #[test]
    fn a_kept_pipe_whose_server_went_is_not_used() {
        let name = name("went");
        let stub = stub_with(&name, reply(&[vec![3, 4]]), true);
        let cfg = cfg(&name, Transport::Pipe);
        for _ in 0..3 {
            let mut out = sink();
            let run = speak(&cfg, "hi", 0, &mut out);
            assert!(
                matches!(run, Run::Said(Outcome::Completed { samples: 2, .. })),
                "{run:?}"
            );
        }
        assert_eq!(stub.requests.load(Ordering::SeqCst), 3);
        assert_eq!(
            stub.connections.load(Ordering::SeqCst),
            3,
            "a new pipe after each close"
        );
    }

    #[test]
    fn a_skip_hangs_up() {
        let name = name("skip");
        let many: Vec<Vec<i16>> = (0..200).map(|_| (0..100).collect()).collect();
        let stub = stub(&name, reply(&many));
        let cfg = cfg(&name, Transport::Pipe);
        let mut out = VecSink {
            samples: Vec::new(),
            abort_after: Some(150),
        };
        assert_eq!(speak(&cfg, "hi", 0, &mut out), Run::Said(Outcome::Aborted));
        assert!(
            !state().kept.iter().any(|(n, _)| *n == name),
            "a skipped run closes its pipe"
        );
        let mut out = sink();
        assert!(matches!(
            speak(&cfg, "hi", 0, &mut out),
            Run::Said(Outcome::Completed { .. })
        ));
        assert_eq!(stub.connections.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn the_stub_runs_as_this_user() {
        let name = name("mine");
        let _stub = stub(&name, reply(&[vec![1]]));
        assert!(Conn::open(&name, Duration::from_secs(1)).is_ok());
    }

    /// Per-run cost of the transport alone (`cargo test --release -- --ignored --nocapture
    /// overhead`): a short reply over a TCP connection per run, against the kept pipe.
    #[test]
    #[ignore]
    fn overhead() {
        const RUNS: u32 = 500;
        let body = reply(&[vec![7; 240]]);
        let bench = name("bench");
        let _stub = stub(&bench, body.clone());
        let pipe_cfg = cfg(&bench, Transport::Pipe);
        speak(&pipe_cfg, "warm", 0, &mut sink());
        let started = Instant::now();
        for _ in 0..RUNS {
            assert!(matches!(
                speak(&pipe_cfg, "hi", 0, &mut sink()),
                Run::Said(Outcome::Completed { .. })
            ));
        }
        let pipe = started.elapsed() / RUNS;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // The same frames after a "Connection: close" head
        let at = body.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let mut tcp_body = b"HTTP/1.1 200 OK\r\nX-Sample-Rate: 24000\r\nConnection: close\r\n\r\n".to_vec();
        tcp_body.extend_from_slice(&body[at..]);
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            for sock in listener.incoming() {
                let Ok(mut sock) = sock else { continue };
                let _ = sock.set_nodelay(true);
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                while !(request.windows(4).any(|w| w == b"\r\n\r\n") && request.ends_with(b"}")) {
                    match sock.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let _ = sock.write_all(&tcp_body);
            }
        });
        let tcp_cfg = ServerConfig {
            port,
            pipe: name("bench-none"),
            ..ServerConfig::default()
        };
        client::speak(&tcp_cfg, "warm", 0, &mut sink());
        let started = Instant::now();
        for _ in 0..RUNS {
            assert!(matches!(
                client::speak(&tcp_cfg, "hi", 0, &mut sink()),
                Outcome::Completed { .. }
            ));
        }
        let tcp = started.elapsed() / RUNS;
        println!("R2 per-run transport overhead over {RUNS} runs: TCP per run {tcp:?}, kept pipe {pipe:?}");
        assert!(pipe < Duration::from_millis(2), "the kept pipe took {pipe:?} a run");
    }
}

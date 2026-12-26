//! R2's named pipe, `\\.\pipe\KafkaTTS-<the user's SID>`: the supervisor's HTTP/1.1 over a Windows named pipe instead
//! of TCP, so the routes, the guard and the bridge's frame parser stay as they are. Only that user may open it: the
//! pipe's security descriptor allows that user's SID alone and denies network and anonymous logons, the first
//! instance is created with `FILE_FLAG_FIRST_PIPE_INSTANCE` (no other process can have made the name first and
//! hand us its pipe), and remote clients are refused. A client opens it at the identification level only (the
//! server can never act as the client) and checks that the server process runs as the same user before it sends
//! a byte (anyone may create a pipe of that name while ours is not there).
//!
//! Everything is overlapped I/O, so one thread can write a line's audio while another waits on the same pipe,
//! and every wait has a deadline (a pipe handle opened for plain blocking I/O serialises them all).

use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING,
    ERROR_NO_DATA, ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED,
    ERROR_SEM_TIMEOUT, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, LocalFree, SetLastError, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    EqualSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeServerProcessId, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, PeekNamedPipe, WaitNamedPipeW,
};
use windows_sys::Win32::System::Threading::{CreateEventW, CreateMutexW, INFINITE, WaitForSingleObject};

use super::owner::{self, TokenUserBuf};
use super::{OwnedHandle, wide};
use crate::server::http::{self, Duplex, Handler, Watch};

/// Each direction's buffer in the pipe: more than a few frames of audio.
const BUFFER: u32 = 64 * 1024;
/// How often the hang-up watch looks whether the client is still there (a skip is heard within this).
const WATCH_EVERY: Duration = Duration::from_millis(20);

/// One end of one pipe instance: the server's for a client, or a client's. Clones share it; the handle closes
/// with the last of them, and the other end then reads what is left and sees the end.
#[derive(Clone)]
pub struct Pipe {
    inner: Arc<Inner>,
}

struct Inner {
    handle: OwnedHandle,
    /// After `shutdown`: reads see the end, writes fail.
    closed: AtomicBool,
    /// Milliseconds, `INFINITE` for none.
    read_ms: AtomicU32,
    write_ms: AtomicU32,
}

fn ms(timeout: Option<Duration>) -> u32 {
    timeout.map_or(INFINITE, |t| t.as_millis().clamp(1, u128::from(INFINITE - 1)) as u32)
}

fn last_error() -> u32 {
    // SAFETY: reads the calling thread's last error.
    unsafe { GetLastError() }
}

/// The other end has gone: a read's end, a write's failure.
fn is_gone(code: u32) -> bool {
    matches!(code, ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_NO_DATA)
}

fn os_error(code: u32) -> io::Error {
    io::Error::from_raw_os_error(code as i32)
}

/// A manual-reset event for one overlapped operation.
fn event() -> io::Result<OwnedHandle> {
    // SAFETY: no name, no security attributes; the handle is owned by the result.
    let raw = unsafe { CreateEventW(null(), 1, 0, null()) };
    OwnedHandle::new(raw).ok_or_else(io::Error::last_os_error)
}

/// Starts an overlapped operation with `start` and waits for it at most `wait_ms`: the bytes it moved, or the
/// Windows error it ended with (`ERROR_SEM_TIMEOUT` when it was given up). A timed-out operation is cancelled
/// and waited for, so nothing writes to the buffer or the `OVERLAPPED` after this returns.
///
/// `stop` says whether the pipe was shut. [`Duplex::shutdown`] sets that first and then cancels what is pending on
/// the handle, and this starts the operation first and then asks. So whichever comes second sees the other: a
/// shutdown after the start finds the operation pending and cancels it, and one before it is seen here. No timer
/// is needed, and an idle pipe wakes nobody.
fn overlapped(
    handle: HANDLE,
    wait_ms: u32,
    stop: &dyn Fn() -> bool,
    start: impl FnOnce(*mut OVERLAPPED) -> i32,
) -> Result<u32, u32> {
    let done = event().map_err(|e| e.raw_os_error().unwrap_or(0) as u32)?;
    // SAFETY: OVERLAPPED is plain data; all zero is its initial state.
    let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
    ov.hEvent = done.raw();
    let mut moved = 0u32;
    if start(&mut ov) == 0 {
        let code = last_error();
        if code != ERROR_IO_PENDING {
            return Err(code);
        }
        let wait_ms = if stop() { 0 } else { wait_ms };
        // SAFETY: the event is open; `ov` lives on this frame until the operation has ended.
        let signalled = unsafe { WaitForSingleObject(done.raw(), wait_ms) } == WAIT_OBJECT_0;
        if !signalled {
            // SAFETY: cancels this operation only; then waits for it to end, as it must before `ov` goes.
            unsafe { CancelIoEx(handle, &ov) };
            if unsafe { GetOverlappedResult(handle, &ov, &mut moved, 1) } != 0 {
                return Ok(moved);
            }
            let code = last_error();
            return Err(if code == ERROR_OPERATION_ABORTED && !stop() {
                ERROR_SEM_TIMEOUT
            } else {
                code
            });
        }
    }
    // SAFETY: the operation has ended (synchronously, or its event is set).
    if unsafe { GetOverlappedResult(handle, &ov, &mut moved, 0) } != 0 {
        Ok(moved)
    } else {
        Err(last_error())
    }
}

impl Pipe {
    fn new(handle: OwnedHandle) -> Pipe {
        Pipe {
            inner: Arc::new(Inner {
                handle,
                closed: AtomicBool::new(false),
                read_ms: AtomicU32::new(INFINITE),
                write_ms: AtomicU32::new(INFINITE),
            }),
        }
    }

    fn raw(&self) -> HANDLE {
        self.inner.handle.raw()
    }

    fn closed(&self) -> bool {
        self.inner.closed.load(Ordering::SeqCst)
    }

    /// Bytes waiting to be read, or `None` once the other end has gone.
    fn waiting(&self) -> Option<u32> {
        let mut avail = 0u32;
        // SAFETY: peeks without reading (no buffer); the handle is open.
        let ok = unsafe { PeekNamedPipe(self.raw(), null_mut(), 0, null_mut(), &mut avail, null_mut()) };
        (ok != 0).then_some(avail)
    }
}

impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.closed() || buf.is_empty() {
            return Ok(0);
        }
        let len = buf.len().min(1 << 20) as u32;
        let ptr = buf.as_mut_ptr();
        let handle = self.raw();
        let inner = &self.inner;
        let result = overlapped(
            handle,
            inner.read_ms.load(Ordering::SeqCst),
            &|| inner.closed.load(Ordering::SeqCst),
            // SAFETY: `buf` outlives the operation (`overlapped` waits for it to end).
            |ov| unsafe { ReadFile(handle, ptr, len, null_mut(), ov) },
        );
        match result {
            Ok(n) => Ok(n as usize),
            Err(code) if is_gone(code) => Ok(0),
            Err(ERROR_OPERATION_ABORTED) if self.closed() => Ok(0),
            Err(ERROR_SEM_TIMEOUT) => Err(io::Error::new(io::ErrorKind::TimedOut, "the pipe read timed out")),
            Err(code) => Err(os_error(code)),
        }
    }
}

impl Write for Pipe {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.closed() {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "the pipe is closed"));
        }
        if buf.is_empty() {
            return Ok(0);
        }
        let len = buf.len().min(1 << 20) as u32;
        let ptr = buf.as_ptr();
        let handle = self.raw();
        let inner = &self.inner;
        let result = overlapped(
            handle,
            inner.write_ms.load(Ordering::SeqCst),
            &|| inner.closed.load(Ordering::SeqCst),
            // SAFETY: `buf` outlives the operation (`overlapped` waits for it to end).
            |ov| unsafe { WriteFile(handle, ptr, len, null_mut(), ov) },
        );
        match result {
            Ok(0) => Err(io::Error::new(io::ErrorKind::WriteZero, "the pipe took nothing")),
            Ok(n) => Ok(n as usize),
            Err(code) if is_gone(code) || code == ERROR_OPERATION_ABORTED => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the other end of the pipe has gone",
            )),
            Err(ERROR_SEM_TIMEOUT) => Err(io::Error::new(io::ErrorKind::TimedOut, "the pipe write timed out")),
            Err(code) => Err(os_error(code)),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Duplex for Pipe {
    fn try_clone(&self) -> io::Result<Box<dyn Duplex>> {
        Ok(Box::new(self.clone()))
    }

    /// Ends the conversation: pending reads and writes on the pipe are cancelled, and later ones see it closed.
    /// What was written already stays readable by the client after the handle closes. A pipe has no half
    /// close, so shutting the write side alone leaves it to the handle's close.
    fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        if how != Shutdown::Write {
            self.inner.closed.store(true, Ordering::SeqCst);
            // SAFETY: cancels every operation pending on the handle; each waits for its own end.
            unsafe { CancelIoEx(self.raw(), null()) };
        }
        Ok(())
    }

    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.inner.read_ms.store(ms(timeout), Ordering::SeqCst);
        Ok(())
    }

    fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.inner.write_ms.store(ms(timeout), Ordering::SeqCst);
        Ok(())
    }

    fn is_pipe(&self) -> bool {
        true
    }

    /// Peeks (never reads, so the next request stays whole) every [`WATCH_EVERY`] until the client has gone or
    /// the watch is dropped.
    fn watch_hangup(&self) -> Watch {
        let (watch, stop) = Watch::new();
        let gone = watch.gone.clone();
        let pipe = self.clone();
        let _ = std::thread::Builder::new()
            .name("kafkatts-hangup".into())
            .spawn(move || {
                while !stop.load(Ordering::SeqCst) && !pipe.closed() {
                    if pipe.waiting().is_none() {
                        gone.store(true, Ordering::SeqCst);
                        return;
                    }
                    std::thread::sleep(WATCH_EVERY);
                }
            });
        watch
    }
}

/// The name of this user's pipe (`launch::pipe_name`), read once.
pub fn my_name() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    // A user that cannot be read (it always can) leaves a name nobody serves
    NAME.get_or_init(|| crate::launch::pipe_name(&owner::my_sid().unwrap_or_default()))
}

/// The pipe's security descriptor in SDDL: owned by `sid`; its DACL protected from inheritance, denying network
/// (`NU`) and anonymous (`AN`) logons, and allowing everything (`GA`) to `sid` alone. No NULL DACL, no Everyone.
pub fn sddl_for(sid: &str) -> String {
    format!("O:{sid}D:P(D;;GA;;;NU)(D;;GA;;;AN)(A;;GA;;;{sid})")
}

/// The security attributes every instance of the pipe (and worker shared memory) is created with.
pub(crate) struct Security {
    descriptor: PSECURITY_DESCRIPTOR,
    pub(crate) attributes: SECURITY_ATTRIBUTES,
}

// SAFETY: the descriptor is a LocalAlloc'd block only this value reads and frees.
unsafe impl Send for Security {}

impl Security {
    pub(crate) fn for_me() -> io::Result<Security> {
        let sddl = wide(&sddl_for(&owner::my_sid()?));
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: `descriptor` receives a LocalAlloc'd block, freed on drop.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Security {
            descriptor,
            attributes: SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            },
        })
    }
}

impl Drop for Security {
    fn drop(&mut self) {
        // SAFETY: frees what ConvertStringSecurityDescriptorToSecurityDescriptorW allocated.
        unsafe { LocalFree(self.descriptor.cast()) };
    }
}

/// Where the listener tells of trouble.
type Note = Box<dyn Fn(&str) + Send>;

/// The server's side: the next instance of the pipe, waiting for a client.
pub struct Listener {
    name: Vec<u16>,
    security: Security,
    next: OwnedHandle,
    /// Where a lasting failure to make instances is told (the server's log).
    note: Option<Note>,
    /// Held as long as this serves the pipe.
    _only: OwnedHandle,
}

/// How long a server waits for the one before it to be gone (a restart).
const RESTART_WAIT: Duration = Duration::from_secs(2);

/// Makes this the only server of the pipe `name`, for as long as the handle is open: a mutex that exists while a
/// server runs. Its name is the whole PC's, as the pipe's is, and any account can take it. So the error is
/// `AlreadyExists` only when a server of this user lets us in; else it is `AddrInUse`, and another way to serve this
/// user (the Python server on the port) is needed.
fn only_server(name: &str) -> io::Result<OwnedHandle> {
    let mutex_name = wide(&format!(r"Global\{}-server", name.trim_start_matches(r"\\.\pipe\")));
    let until = Instant::now() + RESTART_WAIT;
    loop {
        // SAFETY: a NUL-terminated name and default security; the handle is owned here. The last error is read right
        // after the call that sets it.
        let (mutex, error) = unsafe {
            SetLastError(0);
            let raw = CreateMutexW(null(), 0, mutex_name.as_ptr());
            (OwnedHandle::new(raw), GetLastError())
        };
        match mutex {
            Some(mutex) if error != ERROR_ALREADY_EXISTS => return Ok(mutex),
            // Another server's: this handle to it must go too, or the name would never be free
            other => drop(other),
        }
        if !matches!(error, ERROR_ALREADY_EXISTS | ERROR_ACCESS_DENIED) {
            return Err(os_error(error));
        }
        if Instant::now() >= until {
            return Err(match connect(name, PATIENCE) {
                Ok(_) => io::Error::new(io::ErrorKind::AlreadyExists, "this user's server is running already"),
                Err(why) => io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!("another program holds its name, and {why}"),
                ),
            });
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl Listener {
    /// Creates the pipe `name` as its first instance, so that no other program can have made the name first.
    ///
    /// The name can outlive a server of ours that stopped: a client (the bridge keeps its pipe open between
    /// lines) still holds an instance. Then the pipe is joined with a further instance, which the pipe's own
    /// security allows only for its owner's user, and only once its owner is this user (no other account can
    /// make this user the owner of what it creates). A server of ours that still runs is no such case: only one
    /// serves the pipe at a time ([`only_server`]).
    pub fn bind(name: &str) -> io::Result<Listener> {
        let only = only_server(name)?;
        let security = Security::for_me()?;
        let name = wide(name);
        let next = match create_instance(&name, &security, true) {
            Ok(h) => h,
            Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {
                let joined = create_instance(&name, &security, false)
                    .map_err(|_| io::Error::new(io::ErrorKind::AddrInUse, "another program holds the pipe's name"))?;
                owner_is_mine(&joined).map_err(|why| io::Error::new(io::ErrorKind::AddrInUse, why))?;
                joined
            }
            Err(e) => return Err(e),
        };
        Ok(Listener {
            name,
            security,
            next,
            note: None,
            _only: only,
        })
    }

    /// Tells `note` when making the next instance keeps failing.
    pub fn with_note(mut self, note: impl Fn(&str) + Send + 'static) -> Listener {
        self.note = Some(Box::new(note));
        self
    }

    /// Waits for a client on the waiting instance, makes the next one, and returns the client's.
    pub fn accept(&mut self) -> io::Result<Pipe> {
        loop {
            let handle = self.next.raw();
            // SAFETY: the instance is open; `overlapped` waits until it is connected (no deadline).
            let connected = overlapped(handle, INFINITE, &|| false, |ov| unsafe {
                ConnectNamedPipe(handle, ov)
            });
            let ok = match connected {
                Ok(_) => true,
                // The client came between the instance's creation and this call.
                Err(code) if code == ERROR_PIPE_CONNECTED => true,
                // The client came and went: this instance is spent.
                Err(_) => false,
            };
            let mut failures = 0u32;
            let fresh = loop {
                match create_instance(&self.name, &self.security, false) {
                    Ok(h) => break h,
                    // Out of resources for a moment: the connected instance keeps the name ours meanwhile.
                    Err(e) => {
                        failures += 1;
                        if failures % 100 == 1
                            && let Some(note) = &self.note
                        {
                            note(&format!(
                                "cannot make the next instance of the pipe ({e}); new clients wait"
                            ));
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            };
            let taken = std::mem::replace(&mut self.next, fresh);
            if ok {
                return Ok(Pipe::new(taken));
            }
        }
    }
}

fn create_instance(name: &[u16], security: &Security, first: bool) -> io::Result<OwnedHandle> {
    let mut open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
    if first {
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    // SAFETY: `name` is NUL-terminated; the attributes point at a descriptor that outlives the call.
    let raw = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            open_mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            BUFFER,
            BUFFER,
            0,
            &security.attributes,
        )
    };
    OwnedHandle::new(raw).ok_or_else(io::Error::last_os_error)
}

/// Serves the pipe as `http::serve` serves the port: each client on a thread of its own, at most
/// `http::MAX_CONNECTIONS` at once (more are closed at once).
pub fn serve(mut listener: Listener, handle: Handler) {
    let active = http::Active::default();
    loop {
        let Ok(pipe) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        let Some(place) = active.take() else {
            continue;
        };
        http::spawn_conn(Box::new(pipe), place, handle.clone());
    }
}

/// Why a client could not open the pipe.
#[derive(Debug)]
pub enum OpenError {
    /// No pipe of that name: no server serves one.
    NotThere,
    /// Its name is there, but no instance took this client within [`PATIENCE`].
    NotServed,
    /// A pipe of that name, but its server is not this user's, or could not be checked (nothing was sent).
    NotOurs(String),
    /// Opening failed otherwise.
    Failed(io::Error),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::NotThere => write!(f, "the TTS server's pipe is not there"),
            OpenError::NotServed => write!(f, "nobody serves the TTS server's pipe"),
            OpenError::NotOurs(why) => write!(f, "the pipe is not the TTS server's: {why}"),
            OpenError::Failed(e) => write!(f, "cannot open the TTS server's pipe: {e}"),
        }
    }
}

/// How long a client waits for a busy pipe. The server always keeps an instance free, but for the moment it takes to
/// make the next one ([`Listener::accept`]). So a pipe that stays busy is one whose server hangs, or is no TTS server.
/// (Of a pipe whose server has gone Windows says that it is not there, also while a program such as WoW still holds its
/// end: `bridge/tests/sapi_pipe.ps1` shows it.)
const PATIENCE: Duration = Duration::from_millis(100);

/// Opens the pipe `name` as a client, waiting at most `timeout`, and never longer than [`PATIENCE`], for a free
/// instance, and checks that its server runs as this process's user.
pub fn connect(name: &str, timeout: Duration) -> Result<Pipe, OpenError> {
    let until = Instant::now() + timeout.min(PATIENCE);
    let wide_name = wide(name);
    let handle = loop {
        // SAFETY: `wide_name` is NUL-terminated; the handle is owned below.
        let raw = unsafe {
            CreateFileW(
                wide_name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                null_mut(),
            )
        };
        if let Some(h) = OwnedHandle::new(raw) {
            break h;
        }
        match last_error() {
            ERROR_FILE_NOT_FOUND => return Err(OpenError::NotThere),
            ERROR_PIPE_BUSY => {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(OpenError::NotServed);
                }
                // SAFETY: waits for a free instance at most `left`.
                unsafe { WaitNamedPipeW(wide_name.as_ptr(), ms(Some(left))) };
            }
            code => return Err(OpenError::Failed(os_error(code))),
        }
    };
    check_server_is_mine(&handle).map_err(OpenError::NotOurs)?;
    Ok(Pipe::new(handle))
}

/// Whether the pipe is this user's: the pipe object's owner must be this user (only its own creator could have
/// made it so), and the process serving it must not run as anyone else (`GetNamedPipeServerProcessId`; a
/// server whose user cannot be read, such as an elevated one, is judged by the owner alone).
fn check_server_is_mine(pipe: &OwnedHandle) -> Result<(), String> {
    owner_is_mine(pipe)?;
    let mut pid = 0u32;
    // SAFETY: the handle is an open pipe client.
    if unsafe { GetNamedPipeServerProcessId(pipe.raw(), &mut pid) } == 0 {
        return Err(format!("no server process ({})", io::Error::last_os_error()));
    }
    match owner::runs_as_me(pid)? {
        Some(false) => Err(format!("process {pid} runs as another user")),
        _ => Ok(()),
    }
}

/// The owner check for an open kernel object. The comparison test uses
/// the same check for its mapping and events as the bridge uses for a pipe.
pub(super) fn owner_is_mine(handle: &OwnedHandle) -> Result<(), String> {
    let mut owner: PSID = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: `owner` points into `descriptor`, a LocalAlloc'd block freed below.
    let status = unsafe {
        GetSecurityInfo(
            handle.raw(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(format!("cannot read the pipe's owner ({})", os_error(status)));
    }
    let mine = TokenUserBuf::mine().map(|me| {
        // SAFETY: both SIDs point into live buffers.
        unsafe { EqualSid(owner, me.sid()) != 0 }
    });
    // SAFETY: frees what GetSecurityInfo allocated; `owner` is not used after.
    unsafe { LocalFree(descriptor.cast()) };
    match mine {
        Ok(true) => Ok(()),
        Ok(false) => Err("the pipe belongs to another user".into()),
        Err(e) => Err(format!("cannot read this process's user ({e})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;
    use windows_sys::Win32::Security::{ImpersonateAnonymousToken, RevertToSelf};
    use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_INBOUND;
    use windows_sys::Win32::System::Threading::GetCurrentThread;

    fn unique(tag: &str) -> String {
        format!(r"\\.\pipe\KafkaTTS-test-{tag}-{}", std::process::id())
    }

    /// An HTTP/1.1 echo over the pipe: each request's body comes back; a body of "keep" keeps the connection.
    fn echo_server(name: &str) {
        echo_server_on(Listener::bind(name).unwrap());
    }

    fn echo_server_on(listener: Listener) {
        let handle: Handler = Arc::new(|conn: &mut http::Conn| {
            let n = conn.content_length().unwrap_or(0) as usize;
            let body = conn.read_body(n);
            conn.keep = body == b"keep";
            let _ = conn.send(&http::head(200, &[("Content-Length", &body.len().to_string())]));
            let _ = conn.send(&body);
        });
        std::thread::spawn(move || serve(listener, handle));
    }

    fn ask(pipe: &mut Pipe, body: &str) -> String {
        let request = format!(
            "POST /x HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        pipe.write_all(request.as_bytes()).unwrap();
        let mut reader = BufReader::new(pipe.clone());
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if let Some(v) = line.strip_prefix("Content-Length: ") {
                length = v.trim().parse().unwrap();
            }
            if line == "\r\n" {
                break;
            }
        }
        let mut out = vec![0u8; length];
        reader.read_exact(&mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn a_request_goes_round_and_a_kept_pipe_takes_the_next() {
        let name = unique("round");
        echo_server(&name);
        let mut pipe = connect(&name, Duration::from_secs(2)).unwrap();
        pipe.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        assert_eq!(ask(&mut pipe, "keep"), "keep");
        assert_eq!(ask(&mut pipe, "last"), "last");
        // Not kept: the server closed it after its answer
        let mut rest = Vec::new();
        assert_eq!(pipe.read_to_end(&mut rest).unwrap(), 0);
    }

    #[test]
    fn a_server_starts_again_while_a_client_holds_the_old_pipe() {
        let name = unique("again");
        let mut first = Listener::bind(&name).unwrap();
        let accepted = std::thread::spawn(move || {
            let pipe = first.accept().unwrap();
            drop(first);
            pipe
        });
        let held = connect(&name, Duration::from_secs(2)).unwrap();
        // The old server is gone; its client still holds its end. Nobody else waits for a server that is not there.
        drop(accepted.join().unwrap());
        let started = Instant::now();
        let nobody = connect(&name, Duration::from_secs(5)).err().expect("no server");
        assert!(matches!(nobody, OpenError::NotServed | OpenError::NotThere), "{nobody}");
        assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
        eprintln!("a pipe whose server has gone while a client holds its end: {nobody}");
        echo_server_on(Listener::bind(&name).expect("joined: the pipe is this user's"));
        let mut pipe = connect(&name, Duration::from_secs(2)).unwrap();
        pipe.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        assert_eq!(ask(&mut pipe, "again"), "again");
        drop(held);
        assert!(matches!(
            connect(&unique("none"), Duration::from_millis(100)),
            Err(OpenError::NotThere)
        ));
    }

    #[test]
    fn only_one_server_of_this_user_serves_the_pipe() {
        let name = unique("one");
        let first = Listener::bind(&name).unwrap();
        let second = Listener::bind(&name).err().expect("the first still serves it");
        assert_eq!(second.kind(), io::ErrorKind::AlreadyExists, "{second}");
        // Some other program may hold the name of that mutex (every account can make one): that is no server of this
        // user, and whoever starts the servers must not take it for one
        let squatted = unique("squatted");
        let mutex_name = wide(&format!(r"Global\{}-server", squatted.trim_start_matches(r"\\.\pipe\")));
        // SAFETY: a NUL-terminated name and default security; the handle is owned here.
        let _held = OwnedHandle::new(unsafe { CreateMutexW(null(), 0, mutex_name.as_ptr()) }).unwrap();
        let refused = Listener::bind(&squatted).err().expect("its name is held");
        assert_eq!(refused.kind(), io::ErrorKind::AddrInUse, "{refused}");
        // A restart: the first ends while the second waits
        let ending = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(first);
        });
        Listener::bind(&name).expect("the first is gone");
        ending.join().unwrap();
    }

    #[test]
    fn only_this_user_may_open_it() {
        let name = unique("acl");
        let _listener = Listener::bind(&name).unwrap();
        let sid = owner::my_sid().unwrap();
        assert_eq!(
            sddl_for(&sid),
            format!("O:{sid}D:P(D;;GA;;;NU)(D;;GA;;;AN)(A;;GA;;;{sid})")
        );
        // An anonymous caller is refused by the pipe's DACL.
        let code = std::thread::spawn(move || {
            let wide_name = wide(&name);
            // SAFETY: this thread impersonates the anonymous token, opens, and reverts.
            unsafe {
                assert_ne!(
                    ImpersonateAnonymousToken(GetCurrentThread()),
                    0,
                    "{}",
                    io::Error::last_os_error()
                );
                let raw = CreateFileW(
                    wide_name.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    null_mut(),
                );
                let code = GetLastError();
                RevertToSelf();
                drop(OwnedHandle::new(raw));
                code
            }
        })
        .join()
        .unwrap();
        assert_eq!(code, ERROR_ACCESS_DENIED);
    }

    #[test]
    fn the_apps_client_goes_over_the_pipe_and_without_one_to_this_users_port() {
        use crate::server::pyjson::Json;
        use crate::server_api::{ApiError, Client};
        // The port, held by something that would hear a call that went there
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        port.set_nonblocking(true).unwrap();
        let client = Client::new(port.local_addr().unwrap().port());

        let name: &'static str = unique("client").leak();
        let listener = Listener::bind(name).unwrap();
        let handle: Handler = Arc::new(|conn: &mut http::Conn| {
            let answer = Json::obj().with("state", "ready").with("route", conn.request.route());
            conn.send_json(200, &answer);
        });
        std::thread::spawn(move || serve(listener, handle));
        // The poll and the page call at the same time
        let calls: Vec<_> = (0..12)
            .map(|_| std::thread::spawn(move || client.with_pipe(name).get_json("/models", Duration::from_secs(5))))
            .collect();
        for call in calls {
            let (status, body) = call.join().unwrap().unwrap();
            assert_eq!((status, body["route"].as_str()), (200, Some("/models")));
        }
        assert_eq!(client.with_pipe(name).health().unwrap()["state"], "ready");

        assert_eq!(
            port.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock,
            "a call went to the port"
        );

        // No such pipe, or one that lets nobody in: the server on the port gets the call, when it is seen to run as
        // this user (this process does)
        let gone: &'static str = unique("client-gone").leak();
        let shut: &'static str = unique("client-shut").leak();
        // SAFETY: an instance that only takes what a client writes, so that opening it to read is refused.
        let _shut = OwnedHandle::new(unsafe {
            CreateNamedPipeW(
                wide(shut).as_ptr(),
                PIPE_ACCESS_INBOUND,
                PIPE_TYPE_BYTE,
                1,
                4096,
                4096,
                0,
                null(),
            )
        })
        .unwrap();
        assert!(matches!(
            connect(shut, Duration::from_secs(1)),
            Err(OpenError::Failed(_))
        ));
        port.set_nonblocking(false).unwrap();
        for name in [gone, shut] {
            let port = port.try_clone().unwrap();
            let heard = std::thread::spawn(move || {
                let (mut stream, _) = port.accept().unwrap();
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.ends_with(b"\r\n\r\n") {
                    match stream.read(&mut buf).unwrap() {
                        0 => break,
                        n => request.extend_from_slice(&buf[..n]),
                    }
                }
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
                request
            });
            let answer = client.with_pipe(name).get_json("/models", Duration::from_secs(5));
            let request = String::from_utf8(heard.join().unwrap()).unwrap();
            match answer {
                Ok((status, _)) => {
                    assert_eq!(status, 200);
                    assert!(request.starts_with("GET /models "), "{request}");
                }
                // Wine does not say whose process it is: then not a byte is sent
                Err(ApiError::Connect(why)) => {
                    assert!(std::env::var_os("CI").is_none(), "{why}");
                    assert!(why.to_string().contains("is not this user's"), "{why}");
                    assert_eq!(request, "");
                }
                other => panic!("{other:?}"),
            }
        }
    }

    /// A client and the server's end for it.
    fn pair(tag: &str) -> (Pipe, Pipe) {
        let name = unique(tag);
        let mut listener = Listener::bind(&name).unwrap();
        let accepted = std::thread::spawn(move || listener.accept().unwrap());
        let client = connect(&name, Duration::from_secs(2)).unwrap();
        (client, accepted.join().unwrap())
    }

    /// Ends the test when `done` has not come within 5 s (a wait that never ends would hang the whole run).
    fn soon<T: Send + 'static>(done: impl FnOnce() -> T + Send + 'static) -> (T, Duration) {
        let (tx, rx) = std::sync::mpsc::channel();
        let started = Instant::now();
        std::thread::spawn(move || {
            let _ = tx.send(done());
        });
        let out = rx.recv_timeout(Duration::from_secs(5)).expect("it still waits");
        (out, started.elapsed())
    }

    #[test]
    fn a_shutdown_ends_a_wait_whenever_it_comes() {
        // While a read waits with no deadline (a kept pipe between two lines): at once, not at a timer's next tick
        let (client, server) = pair("shut-during");
        let mut reading = server.clone();
        let reader = std::thread::spawn(move || {
            let result = reading.read(&mut [0u8; 8]);
            (result, Instant::now())
        });
        std::thread::sleep(Duration::from_millis(120));
        let asked = Instant::now();
        server.shutdown(Shutdown::Both).unwrap();
        let ((result, ended), _) = soon(move || reader.join().unwrap());
        assert_eq!(result.unwrap(), 0);
        assert!(
            ended.duration_since(asked) < Duration::from_millis(60),
            "{:?}",
            ended - asked
        );
        drop(client);

        // Just before the operation starts (the read had looked, and the cancel found nothing to cancel)
        let (client, server) = pair("shut-before");
        let handle = server.clone();
        let (result, took) = soon(move || {
            let mut buf = [0u8; 8];
            let ptr = buf.as_mut_ptr();
            overlapped(handle.raw(), INFINITE, &|| true, |ov| {
                // SAFETY: `buf` outlives the operation (`overlapped` waits for it to end).
                unsafe { ReadFile(handle.raw(), ptr, 8, null_mut(), ov) }
            })
        });
        assert_eq!(result, Err(ERROR_OPERATION_ABORTED));
        assert!(took < Duration::from_millis(100), "{took:?}");
        drop(client);
    }

    #[test]
    fn a_hang_up_is_seen_and_a_read_times_out() {
        let name = unique("hangup");
        let mut listener = Listener::bind(&name).unwrap();
        let accepted = std::thread::spawn(move || listener.accept().unwrap());
        let client = connect(&name, Duration::from_secs(2)).unwrap();
        let mut server = accepted.join().unwrap();
        server.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        let started = Instant::now();
        let mut buf = [0u8; 8];
        assert_eq!(server.read(&mut buf).unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(2));
        let watch = server.watch_hangup();
        std::thread::sleep(Duration::from_millis(60));
        assert!(!watch.gone.load(Ordering::SeqCst));
        drop(client);
        let until = Instant::now() + Duration::from_secs(2);
        while !watch.gone.load(Ordering::SeqCst) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(watch.gone.load(Ordering::SeqCst));
        assert_eq!(server.read(&mut buf).unwrap(), 0);
    }
}

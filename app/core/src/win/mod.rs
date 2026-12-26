//! Windows-only calls, each in its own file: the app's settings in the registry and the speak mode (C3); the
//! mutex and events, the Job Object, processes and the tray balloon (C2); the voice checks (WinVerifyTrust, the
//! certificate stores, SAPI's voice list) and where WoW is (C4); the HTTPS requests of the update check (C6) and of
//! the supervisor's Hugging Face downloads (R1); the window's page suspended at rest (C2); the supervisor's hardware
//! readout (R1); the named pipe the supervisor serves and the app opens, and whose process is at the other end (R2);
//! a program started as administrator (Edit lexicon); the installer's window (its probes, the folder picker, the
//! installer it starts and follows).

pub mod checks;
pub mod diagnostics;
pub mod elevate;
pub mod front;
pub mod hardware;
pub mod install;
pub mod instance;
pub mod job;
pub mod notify;
pub mod owner;
pub mod pipe;
pub mod process;
pub mod session;
pub mod settings;
pub mod setup;
// Only Windows unit tests can use the comparison transport.
#[cfg(test)]
pub(crate) mod shm;
pub mod speech;
pub mod sysstats;
pub mod time;
pub mod webview;
pub mod winhttp;
pub mod wow;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};

/// `CreateProcess` flag: a console program gets no console window (pythonw needs none either way).
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A crash ends this process at once, and so whoever waits for it sees it end: Windows would otherwise keep it alive
/// behind a "has stopped working" box that a fullscreen game hides, a server still holding its port (`die_on_crash`
/// in `server/kafkatts/launch.py`). The processes it starts get the same.
pub fn no_crash_boxes() {
    use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode};
    // SAFETY: sets a process-wide flag; no pointers.
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
}

/// Fills `buf` from Windows' random number generator.
pub fn random(buf: &mut [u8]) -> std::io::Result<()> {
    use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
    // SAFETY: writes `buf.len()` bytes into `buf`; no algorithm handle is needed for the system's own generator.
    unsafe { BCryptGenRandom(None, buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }
        .ok()
        .map_err(std::io::Error::other)
}

/// `s` as a NUL-terminated UTF-16 string.
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A kernel handle this process owns, closed when dropped. Kernel handles may be used from any thread.
#[derive(Debug)]
pub struct OwnedHandle(HANDLE);

// SAFETY: a kernel object handle is a process-wide value; the kernel serialises calls on it.
unsafe impl Send for OwnedHandle {}
// SAFETY: as above; nothing here mutates the handle value itself.
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    /// Takes `handle` (null or `INVALID_HANDLE_VALUE`: `None`, and `GetLastError` still says why).
    pub(crate) fn new(handle: HANDLE) -> Option<OwnedHandle> {
        (!handle.is_null() && handle != windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE)
            .then(|| OwnedHandle(handle)) // (`then_some` would make one of a null too, and close it)
    }

    pub fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle is open and owned by this value alone.
        unsafe { CloseHandle(self.0) };
    }
}

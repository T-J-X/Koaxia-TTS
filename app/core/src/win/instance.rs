//! One app: the mutex `Local\KafkaTTS-App` and the events `Local\KafkaTTS-App-Show` (a second start asks the
//! first to show its window) and `Local\KafkaTTS-App-Exit` (the installer asks the app to close). The same
//! names as `install/common.ps1`, so the installer, the WPF app and the exe all see one another.

use std::io;

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError, SetLastError, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent,
    WaitForMultipleObjects,
};

use super::{OwnedHandle, wide};

pub use crate::launch::{APP_MUTEX, EXIT_EVENT, SHOW_EVENT};

/// What the app is asked through its events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppSignal {
    /// A second start: show the window.
    Show,
    /// The installer: close, without marking a quit.
    Exit,
}

/// The running app's hold on its name and its two events (auto-reset, as the WPF app made them).
pub struct AppInstance {
    _mutex: OwnedHandle,
    show: OwnedHandle,
    exit: OwnedHandle,
}

/// Whether this is the first app or a second start.
pub enum Claim {
    First(AppInstance),
    /// Another app holds the name.
    Second,
}

/// Takes the app's name, or finds that another app holds it.
pub fn claim() -> io::Result<Claim> {
    claim_as(APP_MUTEX, SHOW_EVENT, EXIT_EVENT)
}

/// [`claim`] under other names (tests).
pub fn claim_as(mutex: &str, show: &str, exit: &str) -> io::Result<Claim> {
    let name = wide(mutex);
    // SAFETY: a valid NUL-terminated name; the handle is owned below. GetLastError right after the call.
    let (mutex, error) = unsafe {
        SetLastError(0);
        let h = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
        (OwnedHandle::new(h), GetLastError())
    };
    match mutex {
        // The events only once the name is ours: a second start never needs to make them (it retries
        // setting the show event while a first app that is starting makes it), and an app started elevated
        // would refuse it the access.
        Some(mutex) if error != ERROR_ALREADY_EXISTS => Ok(Claim::First(AppInstance {
            _mutex: mutex,
            show: create_event(show)?,
            exit: create_event(exit)?,
        })),
        Some(_) => Ok(Claim::Second),
        // Another app holds the name with rights this one lacks (one started elevated).
        None if error == ERROR_ACCESS_DENIED => Ok(Claim::Second),
        None => Err(io::Error::from_raw_os_error(error as i32)),
    }
}

fn create_event(name: &str) -> io::Result<OwnedHandle> {
    let name = wide(name);
    // SAFETY: a valid NUL-terminated name; auto-reset, not signalled.
    OwnedHandle::new(unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) })
        .ok_or_else(io::Error::last_os_error)
}

/// Sets the named event of a running app (`Set()` on `TryOpenExisting`). False when there is none.
pub fn signal(name: &str) -> bool {
    let name = wide(name);
    // SAFETY: a valid NUL-terminated name; the handle is closed when `event` drops.
    let event = OwnedHandle::new(unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) });
    // SAFETY: an open event handle with EVENT_MODIFY_STATE.
    event.is_some_and(|e| unsafe { SetEvent(e.raw()) } != 0)
}

impl AppInstance {
    /// Waits for the next signal. The exit event wins when both are set.
    pub fn wait(&self) -> io::Result<AppSignal> {
        let handles = [self.exit.raw(), self.show.raw()];
        // SAFETY: two open event handles.
        let at = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
        match at.wrapping_sub(WAIT_OBJECT_0) {
            0 => Ok(AppSignal::Exit),
            1 => Ok(AppSignal::Show),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_app_and_its_two_events() {
        let tag = format!("{}-{}", std::process::id(), line!());
        let (m, s, e) = (
            format!(r"Local\KafkaTTS-Test-{tag}"),
            format!(r"Local\KafkaTTS-Test-{tag}-Show"),
            format!(r"Local\KafkaTTS-Test-{tag}-Exit"),
        );
        assert!(!signal(&s), "no app yet: no event to set");
        assert!(!signal(&e));
        let Claim::First(app) = claim_as(&m, &s, &e).unwrap() else {
            panic!("the first claim must win")
        };
        assert!(matches!(claim_as(&m, &s, &e).unwrap(), Claim::Second));
        assert!(signal(&s));
        assert_eq!(app.wait().unwrap(), AppSignal::Show);
        // Both set: exit first; auto-reset, so each is seen once.
        assert!(signal(&s) && signal(&e));
        assert_eq!(app.wait().unwrap(), AppSignal::Exit);
        assert_eq!(app.wait().unwrap(), AppSignal::Show);
        drop(app);
        // The name is free again once the app is gone.
        assert!(matches!(claim_as(&m, &s, &e).unwrap(), Claim::First(_)));
    }
}

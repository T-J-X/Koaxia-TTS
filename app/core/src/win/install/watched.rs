//! An install that a window watches (`--window <run>`; docs/REDESIGN.md, section 12): where it is goes into a file that
//! only administrators can write (`setup/progress.rs`), and the window can ask it to stop through an event that lets the
//! player's account set it and nothing more. Neither tells the installer anything else: what it installs, and where, it
//! decides from its own arguments by its own rules. Without a window every call here does nothing.

use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, LocalFree, SetLastError, WAIT_OBJECT_0};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use super::{console, steps, sys};
use crate::setup::progress::{self, Note, Report, Step};
use crate::win::{OwnedHandle, owner, wide};

/// The window that watches this process's install.
struct Watched {
    file: PathBuf,
    report: Mutex<Report>,
    cancel: Option<OwnedHandle>,
}

static WATCHED: OnceLock<Watched> = OnceLock::new();

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// A window watches from here on. Only the installer that holds the install mutex says so: one more start must not write
/// over the first one's file. Without a safe folder for the file there is no install.
pub fn begin(run: &str, fast: bool) -> io::Result<()> {
    let file = console::log_path().with_file_name(progress::FILE);
    if !file.parent().is_some_and(sys::admin_data_folder) {
        return Err(io::Error::other("the installer has no safe folder to say where it is"));
    }
    let cancel = player_sid().and_then(|sid| cancel_event(run, &sid).ok());
    let mut report = Report::new(run, fast, now_ms());
    if cancel.is_none() {
        console::to_log("the window cannot cancel this install");
        report.cannot_cancel();
    }
    let watched = Watched {
        file,
        report: Mutex::new(report),
        cancel,
    };
    if WATCHED.set(watched).is_ok() {
        tell(|_, _| ());
    }
    Ok(())
}

/// Whether a window watches: then this process has no console, and asks nothing.
pub fn is() -> bool {
    WATCHED.get().is_some()
}

/// How often the last word is tried again, 100 ms apart: another program may have the file open for a moment.
const LAST_WORD_TRIES: usize = 30;

/// Changes what the window is told, and writes it. A file that cannot be written is no reason to stop the install.
fn tell(change: impl FnOnce(&mut Report, u64)) {
    let Some(watched) = WATCHED.get() else { return };
    let mut report = watched.report.lock().unwrap_or_else(PoisonError::into_inner);
    let now = now_ms();
    change(&mut report, now);
    let mut wrote = progress::write(&watched.file, &report, now);
    if report.state().is_end() {
        for _ in 0..LAST_WORD_TRIES {
            if wrote.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
            wrote = progress::write(&watched.file, &report, now);
        }
    }
    if let Err(e) = wrote {
        console::to_log(&format!("{}: {e}", watched.file.display()));
    }
}

/// Step `index` of the installer's seven begins.
pub fn step(index: usize) {
    if let Some(step) = Step::from_number(index as u64) {
        tell(|report, now| report.step(step, now));
    }
}

/// World of Warcraft runs, or has closed.
pub fn game(runs: bool) {
    tell(|report, now| report.game(runs, now));
}

/// From here on it cannot be cancelled.
pub fn changes() {
    tell(|report, _| report.changes());
}

/// The app was open when this began, and the window opens it again when this is over.
pub fn reopen() {
    tell(|report, _| report.reopen());
}

pub fn stopped(why: &str, full_kit: bool) {
    tell(|report, _| report.stopped(why, full_kit));
}

pub fn cancelled() {
    tell(|report, _| report.cancelled());
}

pub fn done(notes: &[Note]) {
    tell(|report, _| report.done(notes));
}

/// The player pressed Cancel in the window. Asked only before anything changes.
pub fn asks_to_cancel() -> bool {
    WATCHED
        .get()
        .and_then(|w| w.cancel.as_ref())
        // SAFETY: an open event handle; a wait of 0 only asks.
        .is_some_and(|event| unsafe { WaitForSingleObject(event.raw(), 0) == WAIT_OBJECT_0 })
}

/// The account of this session, whose window it is: the installer may run as another one (an administrator's password at
/// Windows' question).
fn player_sid() -> Option<String> {
    use windows::Win32::System::RemoteDesktop::{
        WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_INFO_CLASS, WTSDomainName, WTSFreeMemory,
        WTSQuerySessionInformationW, WTSUserName,
    };
    let query = |class: WTS_INFO_CLASS| -> Option<String> {
        let mut buf = windows::core::PWSTR::null();
        let mut len = 0u32;
        // SAFETY: the buffer is allocated by the call, read, and freed once with WTSFreeMemory.
        unsafe {
            let server = Some(WTS_CURRENT_SERVER_HANDLE);
            WTSQuerySessionInformationW(server, WTS_CURRENT_SESSION, class, &mut buf, &mut len).ok()?;
            let text = buf.to_string().ok();
            WTSFreeMemory(buf.0.cast());
            text.filter(|t| !t.is_empty())
        }
    };
    query(WTSUserName)
        .zip(query(WTSDomainName))
        .and_then(|(user, domain)| steps::user_sid(&format!(r"{domain}\{user}")))
        .or_else(|| owner::my_sid().ok())
}

/// Who may do what with the event: administrators everything, the player set it (`EVENT_MODIFY_STATE`, 2). Its label is
/// medium, the player's own, so that a program of theirs may.
fn cancel_sddl(player: &str) -> String {
    format!("D:P(A;;0x1f0003;;;SY)(A;;0x1f0003;;;BA)(A;;0x2;;;{player})S:(ML;;NW;;;ME)")
}

fn cancel_event(run: &str, player: &str) -> io::Result<OwnedHandle> {
    let sddl = wide(&cancel_sddl(player));
    let name = wide(&progress::cancel_event(run));
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: NUL-terminated strings; the descriptor is the system's, freed once after its last use; the handle is owned.
    // GetLastError right after the call it is of.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        SetLastError(0);
        let event = CreateEventW(&attributes, 1, 0, name.as_ptr());
        let error = GetLastError();
        LocalFree(descriptor.cast());
        match OwnedHandle::new(event) {
            // Somebody else made it first, with rights of their own: not used
            Some(_) if error == ERROR_ALREADY_EXISTS => Err(io::Error::from_raw_os_error(error.cast_signed())),
            Some(event) => Ok(event),
            None => Err(io::Error::from_raw_os_error(error.cast_signed())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::setup;
    use windows_sys::Win32::System::Threading::{EVENT_ALL_ACCESS, EVENT_MODIFY_STATE, OpenEventW};

    /// A SID nobody has: what is left is what administrators may.
    const NOBODY: &str = "S-1-5-21-1-2-3-1001";

    #[test]
    fn the_player_may_set_the_event_and_nothing_more() {
        let sddl = cancel_sddl(NOBODY);
        assert!(
            sddl.starts_with("D:P(") && sddl.contains(&format!("(A;;0x2;;;{NOBODY})")),
            "{sddl}"
        );
        assert_eq!(sddl.matches("(A;").count(), 3, "{sddl}");
        assert_eq!(EVENT_MODIFY_STATE, 2);
        let run = setup::new_run().unwrap();
        let _event = cancel_event(&run, NOBODY).unwrap();
        let name = wide(&progress::cancel_event(&run));
        // SAFETY: a NUL-terminated name; the handle is owned.
        let opened = unsafe { OwnedHandle::new(OpenEventW(EVENT_ALL_ACCESS, 0, name.as_ptr())) };
        assert_eq!(opened.is_some(), super::super::run::is_admin());
        // Not over one that is there already
        assert!(cancel_event(&run, NOBODY).is_err());
    }

    #[test]
    fn a_cancel_is_heard() {
        let run = setup::new_run().unwrap();
        let sid = player_sid().expect("this session's account");
        let event = cancel_event(&run, &sid).unwrap();
        // SAFETY: an open event handle; a wait of 0 only asks.
        let set = || unsafe { WaitForSingleObject(event.raw(), 0) == WAIT_OBJECT_0 };
        assert!(!set());
        assert!(setup::ask_to_cancel(&run).unwrap() && set());
    }

    #[test]
    fn without_a_window_nothing_is_written() {
        assert!(!is() && !asks_to_cancel());
        step(3);
        game(true);
        done(&[]);
        assert!(!is());
    }
}

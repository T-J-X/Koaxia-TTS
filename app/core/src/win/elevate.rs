//! A program started as administrator: Windows asks the player first.

use std::io;
use std::path::Path;

use windows::Win32::Foundation::ERROR_CANCELLED;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HRESULT, HSTRING, PCWSTR, w};

use super::OwnedHandle;

/// Starts `exe` (a full path) with `params` as administrator and does not wait for it to end. It blocks while Windows
/// asks, for as long as the player takes. `false`: they answered No.
pub fn start(exe: &Path, params: &str) -> io::Result<bool> {
    ask(exe, params).map(|started| started.is_some())
}

/// [`start`], for a caller that waits for the program: its process. `None`: they answered No.
pub fn launch(exe: &Path, params: &str) -> io::Result<Option<OwnedHandle>> {
    match ask(exe, params)? {
        Some(None) => Err(io::Error::other("Windows did not say what it started")),
        Some(process) => Ok(process),
        None => Ok(None),
    }
}

/// `None`: they answered No. Windows may start a program and not say which process it is.
fn ask(exe: &Path, params: &str) -> io::Result<Option<Option<OwnedHandle>>> {
    let file = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(params);
    // Never the folder of whoever asks, which would then be in use
    let dir = HSTRING::from(super::install::sys::system32("").as_os_str());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // No error box of Windows' own when it fails: the caller says it (the question itself still shows)
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        lpDirectory: PCWSTR(dir.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call; COM, which the shell may need on this thread, is let go when it was taken.
    let started = unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let started = ShellExecuteExW(&mut info);
        if com {
            CoUninitialize();
        }
        started
    };
    match started {
        Ok(()) => Ok(Some(OwnedHandle::new(info.hProcess.0))),
        Err(e) if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => Ok(None),
        Err(e) => Err(io::Error::other(format!("{} ({:#010x})", e.message(), e.code().0))),
    }
}

/// The exit code of a process that ends within `ms`; `None`: it still runs.
pub(crate) fn ended_within(process: &OwnedHandle, ms: u32) -> io::Result<Option<i32>> {
    use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    // SAFETY: an open process handle with SYNCHRONIZE and query rights (ShellExecuteExW's).
    unsafe {
        match WaitForSingleObject(process.raw(), ms) {
            WAIT_OBJECT_0 => {}
            WAIT_TIMEOUT => return Ok(None),
            _ => return Err(io::Error::last_os_error()),
        }
        let mut code = 0u32;
        if GetExitCodeProcess(process.raw(), &mut code) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Some(code.cast_signed()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// An administrator gets no question, so CI's runner starts one for real, with quoted paths that have a space and an
    /// ampersand in them. Anybody else would get Windows' question: nothing to test then.
    #[test]
    fn an_administrator_starts_a_program_with_quoted_paths() {
        if !crate::win::install::run::is_admin() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("kafka elevate & co {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let from = dir.join("from & co.txt");
        std::fs::write(&from, "whole").unwrap();
        let mark = dir.join("to & co.txt");
        let params = format!("/d /c copy /y \"{}\" \"{}\"", from.display(), mark.display());
        assert!(start(&crate::win::install::sys::system32("cmd.exe"), &params).unwrap());
        let until = Instant::now() + Duration::from_secs(20);
        while !mark.is_file() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(mark.is_file(), "the program did not start with its paths whole");
        assert!(start(&dir.join("no such program.exe"), "").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! This process's logon session, and how long Windows has been running.

use std::time::Duration;

use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_STATISTICS, TokenStatistics};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use super::OwnedHandle;

/// The logon session's id, as `windows_session` in httpd.py writes it: another one after signing out, a shutdown (also
/// with Fast Startup) or a restart.
pub fn logon_id() -> Option<String> {
    let mut token = std::ptr::null_mut();
    // SAFETY: this process's own pseudo handle; `token` receives a handle that is owned below.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let token = OwnedHandle::new(token)?;
    let size = size_of::<TOKEN_STATISTICS>() as u32;
    let mut need = 0;
    // SAFETY: a plain struct of numbers, for which all zeros is a value; the call writes at most its size into it.
    let stats = unsafe {
        let mut stats: TOKEN_STATISTICS = std::mem::zeroed();
        let out = (&raw mut stats).cast();
        if GetTokenInformation(token.raw(), TokenStatistics, out, size, &mut need) == 0 {
            return None;
        }
        stats
    };
    let id = stats.AuthenticationId;
    Some(format!("{:x}-{:x}", id.HighPart as u32, id.LowPart))
}

/// Since Windows started, time asleep included.
pub fn running_for() -> Duration {
    // SAFETY: takes nothing and only reads a counter.
    Duration::from_millis(unsafe { GetTickCount64() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logon_has_an_id_that_stays() {
        let id = logon_id().expect("this process has a token");
        let (high, low) = id.split_once('-').expect("two halves");
        assert!(u32::from_str_radix(high, 16).is_ok() && u32::from_str_radix(low, 16).is_ok_and(|v| v != 0));
        assert_eq!(logon_id(), Some(id));
        assert!(running_for() > Duration::from_secs(1));
    }
}

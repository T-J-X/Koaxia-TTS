//! The local time, as the logs write it, and how far it is from UTC.

use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};

/// `yyyy-MM-dd HH:mm:ss` in local time.
pub fn local_stamp() -> String {
    // SAFETY: GetLocalTime only writes the struct it is given.
    let t = unsafe {
        let mut t: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// How many minutes the player's clock is ahead of UTC now, summer time included (a clock behind UTC gives what it is
/// ahead of the day before: 960 for UTC-8). For a time of day only.
pub fn utc_offset_minutes() -> i32 {
    // SAFETY: both only write the struct they are given.
    let (utc, local) = unsafe {
        let (mut utc, mut local): (SYSTEMTIME, SYSTEMTIME) = (std::mem::zeroed(), std::mem::zeroed());
        GetSystemTime(&mut utc);
        GetLocalTime(&mut local);
        (utc, local)
    };
    let minute = |t: &SYSTEMTIME| i32::from(t.wHour) * 60 + i32::from(t.wMinute);
    // Every zone is a whole number of quarters off: a minute that turned between the two readings is rounded away
    ((minute(&local) - minute(&utc) + 7).div_euclid(15) * 15).rem_euclid(24 * 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offset_leads_from_utc_to_the_local_time() {
        let offset = utc_offset_minutes();
        assert!((0..24 * 60).contains(&offset) && offset % 15 == 0, "{offset}");
        // Read again if the minute turns in between
        let same = (0..5).any(|_| {
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let local = (i32::try_from(secs / 60 % (24 * 60)).unwrap() + offset) % (24 * 60);
            local_stamp()[11..16] == format!("{:02}:{:02}", local / 60, local % 60)
        });
        assert!(same, "UTC and {offset} minutes is not {}", local_stamp());
    }
}

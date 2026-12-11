//! The registry values the app reads and writes: `HKLM\SOFTWARE\KafkaTTS` (what the install says: `Port`,
//! `TokenKey`, `ServerPythonw`, `ServerArgs`, `ServerDir`), `HKCU\SOFTWARE\KafkaTTS` (the player's:
//! `QuitWithoutAsking`, `TrayHintShown`, ...), and the voice token's `StartCommand`. HKLM is read in its
//! 64-bit view, as the installer writes it.

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_DWORD, RRF_RT_REG_DWORD, RRF_RT_REG_EXPAND_SZ,
    RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW, RegSetKeyValueW,
};

use super::wide;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hive {
    LocalMachine,
    CurrentUser,
}

impl Hive {
    fn key(self) -> HKEY {
        match self {
            Hive::LocalMachine => HKEY_LOCAL_MACHINE,
            Hive::CurrentUser => HKEY_CURRENT_USER,
        }
    }
}

/// A string value (`REG_SZ`, or `REG_EXPAND_SZ` expanded), or `None` when it is not there.
pub fn read_string(hive: Hive, key: &str, name: &str) -> Option<String> {
    let (key, name) = (wide(key), wide(name));
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_SUBKEY_WOW6464KEY;
    let mut size: u32 = 0;
    // SAFETY: valid NUL-terminated names; a size query first, then a buffer of that size.
    unsafe {
        if RegGetValueW(
            hive.key(),
            key.as_ptr(),
            name.as_ptr(),
            flags,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        ) != ERROR_SUCCESS
        {
            return None;
        }
        // The value may grow between the calls: a little room, and one retry.
        for _ in 0..2 {
            let mut buf = vec![0u16; (size as usize).div_ceil(2) + 8];
            let mut bytes = (buf.len() * 2) as u32;
            let status = RegGetValueW(
                hive.key(),
                key.as_ptr(),
                name.as_ptr(),
                flags,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            );
            if status == ERROR_SUCCESS {
                let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                return Some(String::from_utf16_lossy(&buf[..len]));
            }
            size = bytes;
        }
    }
    None
}

/// A `REG_DWORD` value, or `None`.
pub fn read_dword(hive: Hive, key: &str, name: &str) -> Option<u32> {
    let (key, name) = (wide(key), wide(name));
    let mut value: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: valid NUL-terminated names and a DWORD-sized buffer.
    let status = unsafe {
        RegGetValueW(
            hive.key(),
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD | RRF_SUBKEY_WOW6464KEY,
            std::ptr::null_mut(),
            (&raw mut value).cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some(value)
}

/// A value read as PowerShell's `if (Get-RegValue ...)` reads it: a DWORD that is not 0, or a string that is
/// not empty.
pub fn read_flag(hive: Hive, key: &str, name: &str) -> bool {
    match read_dword(hive, key, name) {
        Some(v) => v != 0,
        None => read_string(hive, key, name).is_some_and(|s| !s.is_empty()),
    }
}

/// A number from a DWORD, or from a string of digits.
pub fn read_number(hive: Hive, key: &str, name: &str) -> Option<u32> {
    read_dword(hive, key, name)
        .or_else(|| read_string(hive, key, name).and_then(|s| s.trim().parse().ok()))
}

/// Writes a `REG_DWORD` under `HKCU` (the key is made when missing).
pub fn write_user_dword(key: &str, name: &str, value: u32) -> std::io::Result<()> {
    let (key, name) = (wide(key), wide(name));
    // SAFETY: valid NUL-terminated names and a DWORD's bytes.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_DWORD,
            (&raw const value).cast(),
            size_of::<u32>() as u32,
        )
    };
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(std::io::Error::from_raw_os_error(status as i32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_values_round_trip() {
        let key = format!(r"SOFTWARE\KafkaTTS-Test-{}", std::process::id());
        assert_eq!(read_dword(Hive::CurrentUser, &key, "Flag"), None);
        assert!(!read_flag(Hive::CurrentUser, &key, "Flag"));
        write_user_dword(&key, "Flag", 1).unwrap();
        assert_eq!(read_dword(Hive::CurrentUser, &key, "Flag"), Some(1));
        assert!(read_flag(Hive::CurrentUser, &key, "Flag"));
        assert_eq!(read_number(Hive::CurrentUser, &key, "Flag"), Some(1));
        assert_eq!(
            read_string(Hive::CurrentUser, &key, "Flag"),
            None,
            "a DWORD is not a string"
        );
        write_user_dword(&key, "Flag", 0).unwrap();
        assert!(!read_flag(Hive::CurrentUser, &key, "Flag"));
        let wkey = wide(&key);
        // SAFETY: a valid NUL-terminated key name under HKCU.
        unsafe {
            windows_sys::Win32::System::Registry::RegDeleteTreeW(HKEY_CURRENT_USER, wkey.as_ptr())
        };
        // A machine value every Windows has.
        let root = read_string(
            Hive::LocalMachine,
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "SystemRoot",
        );
        assert!(root.is_some_and(|r| r.len() > 3));
    }
}

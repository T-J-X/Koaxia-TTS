//! The app's registry helper: [`read_string`] and [`write_string`] are the one registry wrapper in the app,
//! so other settings (the host's) are added here. With them, the values the Voice tab reads and writes: the
//! player's name (`HKCU\SOFTWARE\KafkaTTS\PlayerName`, with the installer's `HKLM` value as a fallback, as
//! `helper-ui.ps1` reads it), the voice token's key (`HKLM\SOFTWARE\KafkaTTS\TokenKey`) and the voice's
//! name (its token's default value).

use std::io;

use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_MULTI_SZ,
    REG_OPTION_NON_VOLATILE, REG_ROUTINE_FLAGS, REG_SZ, REG_VALUE_TYPE, RRF_RT_ANY, RRF_RT_REG_DWORD,
    RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_MULTI_SZ, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyExW, RegGetValueW,
    RegOpenKeyExW, RegSetValueExW,
};
use windows::core::{HSTRING, PCWSTR};

use crate::checks::VOICE_TOKENS;
use crate::launch::{self, ServerSettings};
use crate::speech::{DEFAULT_TOKEN_KEY, DEFAULT_VOICE_NAME};

/// `SOFTWARE\KafkaTTS` (under HKCU for the player's own settings, HKLM for the installer's).
pub use crate::launch::SETTINGS_KEY;

/// The saved name, trimmed: the player's own (HKCU), else, when that is missing or blank, the installer's HKLM
/// value, as `helper-ui.ps1` reads it (owner's ruling, 2026-12-14). `None` when neither has one.
pub fn player_name() -> Option<String> {
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .filter_map(|hive| read_string(hive, SETTINGS_KEY, "PlayerName"))
        .map(|name| name.trim().to_string())
        .find(|name| !name.is_empty())
}

/// Saves the name in `HKCU\SOFTWARE\KafkaTTS\PlayerName` (no elevation needed).
pub fn set_player_name(name: &str) -> io::Result<()> {
    write_string(HKEY_CURRENT_USER, SETTINGS_KEY, "PlayerName", name)
}

/// The voice token's key: `HKLM\SOFTWARE\KafkaTTS\TokenKey`, or the kit's default.
pub fn token_key() -> String {
    read_string(HKEY_LOCAL_MACHINE, SETTINGS_KEY, "TokenKey")
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| DEFAULT_TOKEN_KEY.to_string())
}

/// The voice's name: the default value of its token (`HKLM\...\Voices\Tokens\<key>`), or the kit's default.
pub fn voice_name(token_key: &str) -> String {
    read_string(HKEY_LOCAL_MACHINE, &format!(r"{VOICE_TOKENS}\{token_key}"), "")
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_VOICE_NAME.to_string())
}

// ---- The host's settings (C2) ---------------------------------------------------------------------------

/// The port the install chose, when it is a port: `HKLM\SOFTWARE\KafkaTTS\Port`, else the voice token's `ServerPort`,
/// which every install writes and the bridge goes by. Native setup also
/// writes the machine setting. Earlier kits wrote the voice token alone.
pub fn installed_port() -> Option<u16> {
    read_dword(HKEY_LOCAL_MACHINE, SETTINGS_KEY, "Port")
        .or_else(|| {
            read_string(HKEY_LOCAL_MACHINE, SETTINGS_KEY, "Port")?
                .trim()
                .parse()
                .ok()
        })
        .or_else(|| read_dword(HKEY_LOCAL_MACHINE, &launch::voice_token_key(&token_key()), "ServerPort"))
        .and_then(|p| u16::try_from(p).ok())
        .filter(|&p| p != 0)
}

/// The folder the kit is installed in (`HKLM\SOFTWARE\KafkaTTS\InstallDir`, which only administrators can write).
pub fn installed_dir() -> Option<std::path::PathBuf> {
    read_string(HKEY_LOCAL_MACHINE, SETTINGS_KEY, "InstallDir")
        .map(|dir| dir.trim().to_string())
        .filter(|dir| !dir.is_empty())
        .map(Into::into)
}

/// True only for the installed exe in a kit without the Python supervisor.
pub fn native_server() -> bool {
    native_server_exe().is_some()
}

pub(crate) fn native_server_exe() -> Option<std::path::PathBuf> {
    let app = std::env::current_exe().ok()?;
    launch::native_install(&app, &installed_dir()?).then_some(app)
}

/// A native kit writes just the port. Only Alpha needs the interpreter,
/// working directory and the voice token's launch command too.
pub(crate) fn server_args() -> Option<String> {
    read_string(HKEY_LOCAL_MACHINE, SETTINGS_KEY, "ServerArgs").filter(|v| !v.is_empty())
}

/// How the install says to start the server (`ServerPythonw`, `ServerArgs`, `ServerDir` under
/// `HKLM\SOFTWARE\KafkaTTS`, written by `install.ps1`), and the voice token's `StartCommand`.
pub fn installed_server() -> (ServerSettings, Option<String>) {
    let get = |name: &str| read_string(HKEY_LOCAL_MACHINE, SETTINGS_KEY, name).filter(|v| !v.is_empty());
    let settings = ServerSettings {
        pythonw: get("ServerPythonw"),
        args: server_args(),
        dir: get("ServerDir"),
    };
    let start = read_string(
        HKEY_LOCAL_MACHINE,
        &launch::voice_token_key(&token_key()),
        "StartCommand",
    );
    (settings, start)
}

/// A native server always runs in the exe. Only an Alpha install looks at
/// `ServerEngine` under `HKCU`, then `HKLM\SOFTWARE\KafkaTTS`.
pub fn server_engine() -> launch::Engine {
    engine_for(native_server(), |key| {
        read_string(key, SETTINGS_KEY, launch::SERVER_ENGINE_VALUE)
    })
}

fn engine_for(native: bool, read: impl Fn(HKEY) -> Option<String>) -> launch::Engine {
    if native {
        return launch::Engine::Rust;
    }
    launch::engine(read(HKEY_CURRENT_USER).as_deref(), read(HKEY_LOCAL_MACHINE).as_deref())
}

/// Native installs always use the installed Rust updater. Alpha follows the setting (`InstallerEngine` under `HKCU`, then `HKLM\SOFTWARE\KafkaTTS`; PowerShell unless it
/// says `rust`).
pub fn installer_engine() -> crate::install::options::Engine {
    use crate::install::names::ENGINE_VALUE;
    if native_server() {
        return crate::install::options::Engine::Rust;
    }
    crate::install::options::Engine::from_values(
        read_string(HKEY_CURRENT_USER, SETTINGS_KEY, ENGINE_VALUE).as_deref(),
        read_string(HKEY_LOCAL_MACHINE, SETTINGS_KEY, ENGINE_VALUE).as_deref(),
    )
}

/// How the bridge and the app reach the server (`Transport` under `HKCU`, then `HKLM\SOFTWARE\KafkaTTS`; the pipe
/// unless it says `http` or an Alpha install uses the Python supervisor).
pub fn transport() -> launch::Transport {
    launch::transport(
        read_string(HKEY_CURRENT_USER, SETTINGS_KEY, launch::TRANSPORT_VALUE).as_deref(),
        read_string(HKEY_LOCAL_MACHINE, SETTINGS_KEY, launch::TRANSPORT_VALUE).as_deref(),
        server_engine(),
    )
}

/// What of the own voice's speed work is tried (`SpeedTrial` under `HKCU`, then `HKLM\SOFTWARE\KafkaTTS`; nothing
/// unless it says `padding`, `chunks` or `both`). The voice worker reads it when it loads the voice.
pub fn speed_trial() -> launch::SpeedTrial {
    launch::speed_trial(
        read_string(HKEY_CURRENT_USER, SETTINGS_KEY, launch::SPEED_TRIAL_VALUE).as_deref(),
        read_string(HKEY_LOCAL_MACHINE, SETTINGS_KEY, launch::SPEED_TRIAL_VALUE).as_deref(),
    )
}

/// One of the player's values under `HKCU\SOFTWARE\KafkaTTS` (`QuitWithoutAsking`, `TrayHintShown`), read
/// as `if (Get-RegValue ...)` reads it: a DWORD that is not 0, or a string that is not empty.
pub fn user_flag(name: &str) -> bool {
    match read_dword(HKEY_CURRENT_USER, SETTINGS_KEY, name) {
        Some(v) => v != 0,
        None => read_string(HKEY_CURRENT_USER, SETTINGS_KEY, name).is_some_and(|s| !s.is_empty()),
    }
}

/// Sets one of the player's values to the DWORD 1 (as `Set-ItemProperty -Value 1` did).
pub fn set_user_flag(name: &str) -> io::Result<()> {
    write_dword(HKEY_CURRENT_USER, SETTINGS_KEY, name, 1)
}

// ---- The update channel (C6) -----------------------------------------------------------------------------

/// `Get-UpdateChannel`: `HKCU\SOFTWARE\KafkaTTS\UpdateChannel`, alpha unless it says stable.
pub fn update_channel() -> crate::update::Channel {
    crate::update::Channel::parse(read_string(HKEY_CURRENT_USER, SETTINGS_KEY, crate::update::CHANNEL_VALUE).as_deref())
}

/// `Set-UpdateChannel`: saves `alpha` or `stable` (no elevation needed).
pub fn set_update_channel(channel: crate::update::Channel) -> io::Result<()> {
    write_string(
        HKEY_CURRENT_USER,
        SETTINGS_KEY,
        crate::update::CHANNEL_VALUE,
        channel.as_str(),
    )
}

/// A `REG_DWORD` value, or `None`.
pub(crate) fn read_dword(hive: HKEY, subkey: &str, value: &str) -> Option<u32> {
    let subkey = HSTRING::from(subkey);
    let value = HSTRING::from(value);
    let mut data: u32 = 0;
    let mut bytes = size_of::<u32>() as u32;
    // SAFETY: the strings outlive the call, which writes at most 4 bytes into `data`.
    let read = unsafe {
        RegGetValueW(
            hive,
            &subkey,
            &value,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast()),
            Some(&mut bytes),
        )
    };
    ok(read).ok().map(|()| data)
}

/// Writes a `REG_DWORD` value, making the key when it is not there.
pub(crate) fn write_dword(hive: HKEY, subkey: &str, value: &str, data: u32) -> io::Result<()> {
    write_value(hive, subkey, value, REG_DWORD, &data.to_le_bytes())
}

/// A `REG_SZ` or `REG_EXPAND_SZ` value (`""` names the key's default value). `None` when the key or value
/// is missing.
pub(crate) fn read_string(hive: HKEY, subkey: &str, value: &str) -> Option<String> {
    let text = read_text(hive, subkey, value, RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ)?;
    let len = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    Some(String::from_utf16_lossy(&text[..len]))
}

/// A `REG_MULTI_SZ` value's strings; none when it is missing.
pub(crate) fn read_strings(hive: HKEY, subkey: &str, value: &str) -> Vec<String> {
    let text = read_text(hive, subkey, value, RRF_RT_REG_MULTI_SZ).unwrap_or_default();
    text.split(|&c| c == 0)
        .take_while(|one| !one.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

/// Writes a `REG_MULTI_SZ` value (none of the strings may be empty: that would end it).
pub(crate) fn write_strings(hive: HKEY, subkey: &str, value: &str, data: &[String]) -> io::Result<()> {
    let bytes: Vec<u8> = data
        .iter()
        .flat_map(|one| one.encode_utf16().chain(std::iter::once(0)))
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    write_value(hive, subkey, value, REG_MULTI_SZ, &bytes)
}

fn read_text(hive: HKEY, subkey: &str, value: &str, kinds: REG_ROUTINE_FLAGS) -> Option<Vec<u16>> {
    let subkey = HSTRING::from(subkey);
    let value = HSTRING::from(value);
    let name = if value.is_empty() {
        PCWSTR::null()
    } else {
        PCWSTR(value.as_ptr())
    };
    let mut bytes: u32 = 0;
    // SAFETY: the strings outlive the calls; the first call only asks for the size, the second writes at
    // most `bytes` bytes into a buffer of that many.
    unsafe {
        // The value can grow between asking its size and reading it: ask again a few times.
        for _ in 0..3 {
            ok(RegGetValueW(hive, &subkey, name, kinds, None, None, Some(&mut bytes))).ok()?;
            let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
            let read = RegGetValueW(
                hive,
                &subkey,
                name,
                kinds,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut bytes),
            );
            if read == ERROR_MORE_DATA {
                continue;
            }
            ok(read).ok()?;
            buf.truncate((bytes as usize).div_ceil(2));
            return Some(buf);
        }
        None
    }
}

/// Whether a key is there (and this user may read it).
pub(crate) fn key_exists(hive: HKEY, subkey: &str) -> bool {
    let subkey = HSTRING::from(subkey);
    let mut key = HKEY::default();
    // SAFETY: the string outlives the call, and a key opened here is closed here.
    unsafe {
        let opened = RegOpenKeyExW(hive, &subkey, None, KEY_READ, &mut key).is_ok();
        if opened {
            let _ = RegCloseKey(key);
        }
        opened
    }
}

/// Whether a value of any type is there (`""` names the key's default value).
pub(crate) fn value_exists(hive: HKEY, subkey: &str, value: &str) -> bool {
    let subkey = HSTRING::from(subkey);
    let value = HSTRING::from(value);
    let name = if value.is_empty() {
        PCWSTR::null()
    } else {
        PCWSTR(value.as_ptr())
    };
    let mut bytes: u32 = 0;
    // SAFETY: the strings outlive the call, which only asks for the value's size.
    unsafe { RegGetValueW(hive, &subkey, name, RRF_RT_ANY, None, None, Some(&mut bytes)).is_ok() }
}

/// Writes a `REG_SZ` value, making the key when it is not there.
pub(crate) fn write_string(hive: HKEY, subkey: &str, value: &str, data: &str) -> io::Result<()> {
    let bytes: Vec<u8> = data
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    write_value(hive, subkey, value, REG_SZ, &bytes)
}

fn write_value(hive: HKEY, subkey: &str, value: &str, kind: REG_VALUE_TYPE, bytes: &[u8]) -> io::Result<()> {
    let subkey = HSTRING::from(subkey);
    let value = HSTRING::from(value);
    let mut key = HKEY::default();
    // SAFETY: the strings and buffer outlive the calls, and the key opened here is closed here.
    unsafe {
        let options = REG_OPTION_NON_VOLATILE;
        ok(RegCreateKeyExW(
            hive,
            &subkey,
            None,
            PCWSTR::null(),
            options,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        ))?;
        let set = ok(RegSetValueExW(key, &value, None, kind, Some(bytes)));
        let _ = RegCloseKey(key);
        set
    }
}

fn ok(code: WIN32_ERROR) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code.0 as i32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::RegDeleteTreeW;

    #[test]
    fn strings_round_trip_through_the_registry() {
        // A key of the test's own, removed after: the player's real settings are never touched.
        let key = format!(r"SOFTWARE\KafkaTTS-Test-{}", std::process::id());
        assert_eq!(read_string(HKEY_CURRENT_USER, &key, "PlayerName"), None);
        for name in ["Arthas", "Ma'ev Shadowsong", "\u{00C9}lune \u{1F319}", ""] {
            write_string(HKEY_CURRENT_USER, &key, "PlayerName", name).unwrap();
            assert_eq!(
                read_string(HKEY_CURRENT_USER, &key, "PlayerName").as_deref(),
                Some(name)
            );
        }
        write_string(HKEY_CURRENT_USER, &key, "", "default value").unwrap();
        assert_eq!(
            read_string(HKEY_CURRENT_USER, &key, "").as_deref(),
            Some("default value")
        );
        assert_eq!(read_string(HKEY_CURRENT_USER, &key, "Missing"), None);
        let folders = [r"D:\Games\Koaxia TTS".to_string(), "E:\\\u{00C9}lune".into()];
        for some in [&folders[..], &folders[..1], &[]] {
            write_strings(HKEY_CURRENT_USER, &key, "MovedFrom", some).unwrap();
            assert_eq!(read_strings(HKEY_CURRENT_USER, &key, "MovedFrom"), some);
        }
        assert!(read_strings(HKEY_CURRENT_USER, &key, "Missing").is_empty());
        assert!(key_exists(HKEY_CURRENT_USER, &key));
        assert!(value_exists(HKEY_CURRENT_USER, &key, "PlayerName"));
        assert!(value_exists(HKEY_CURRENT_USER, &key, ""));
        assert!(!value_exists(HKEY_CURRENT_USER, &key, "Missing"));
        // SAFETY: deletes only the key made above.
        unsafe { ok(RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key.as_str()))).unwrap() };
        assert!(!key_exists(HKEY_CURRENT_USER, &key));
        assert!(!value_exists(HKEY_CURRENT_USER, &key, "PlayerName"));
    }

    #[test]
    fn a_native_server_ignores_the_old_engine_without_reading_it() {
        let native = engine_for(true, |_| panic!("read ServerEngine"));
        assert_eq!(native, launch::Engine::Rust);
        assert_eq!(launch::transport(None, None, native), launch::Transport::Pipe);
        assert_eq!(launch::transport(Some("http"), None, native), launch::Transport::Http);
        let alpha = engine_for(false, |_| Some("python".into()));
        assert_eq!(alpha, launch::Engine::Python);
        assert_eq!(launch::transport(Some("pipe"), None, alpha), launch::Transport::Http);
    }

    #[test]
    fn keys_and_values_windows_has() {
        let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        assert!(key_exists(HKEY_LOCAL_MACHINE, key));
        assert!(value_exists(HKEY_LOCAL_MACHINE, key, "ProductName"));
        assert!(read_string(HKEY_LOCAL_MACHINE, key, "ProductName").is_some_and(|n| n.contains("Windows")));
        assert!(!key_exists(HKEY_LOCAL_MACHINE, r"SOFTWARE\KafkaTTS-No-Such-Key"));
    }

    #[test]
    fn the_hosts_flags_round_trip() {
        let key = format!(r"SOFTWARE\KafkaTTS-Test-Flags-{}", std::process::id());
        assert_eq!(read_dword(HKEY_CURRENT_USER, &key, "Flag"), None);
        write_dword(HKEY_CURRENT_USER, &key, "Flag", 1).unwrap();
        assert_eq!(read_dword(HKEY_CURRENT_USER, &key, "Flag"), Some(1));
        assert_eq!(
            read_string(HKEY_CURRENT_USER, &key, "Flag"),
            None,
            "a DWORD is not a string"
        );
        write_string(HKEY_CURRENT_USER, &key, "Text", "1").unwrap();
        assert_eq!(
            read_dword(HKEY_CURRENT_USER, &key, "Text"),
            None,
            "a string is not a DWORD"
        );
        // SAFETY: deletes only the key made above.
        unsafe { ok(RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key.as_str()))).unwrap() };
        // The real flags read without failing, whatever they are on this machine.
        let _ = (user_flag("QuitWithoutAsking"), installed_port(), installed_server());
    }

    #[test]
    fn the_voice_has_a_name_and_a_key() {
        assert!(!token_key().is_empty());
        assert!(!voice_name(&token_key()).is_empty());
        assert_eq!(voice_name("No-Such-Token-Key"), DEFAULT_VOICE_NAME);
    }
}

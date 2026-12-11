//! Where the app keeps its files: `%LOCALAPPDATA%\KafkaTTS` (the same folder as the server's logs),
//! `app.log` in it, and `app-quit.flag`, which says the app was quit on purpose (while it is there,
//! nothing starts the server again: the logon task, the bridge's wake-up).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The folder's name under `%LOCALAPPDATA%`.
pub const DATA_DIR_NAME: &str = "KafkaTTS";
pub const APP_LOG: &str = "app.log";
pub const QUIT_FLAG: &str = "app-quit.flag";
/// The bridge's log (`bridge/src/log.rs`), in the same folder: what WoW last said.
pub const BRIDGE_LOG: &str = "bridge.log";
/// The server's lexicon, in the install folder's `server` folder (Edit lexicon opens it).
pub const LEXICON: &str = "lexicon.txt";

/// `%LOCALAPPDATA%\KafkaTTS` from the environment (the home folder when LOCALAPPDATA is not set, as
/// `kafka_tray.py` does).
pub fn data_dir() -> PathBuf {
    data_dir_from(std::env::var_os("LOCALAPPDATA"), home_dir())
}

/// [`data_dir`] with the environment passed in, for tests.
pub fn data_dir_from(local_appdata: Option<OsString>, home: Option<PathBuf>) -> PathBuf {
    let base = local_appdata
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or(home)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join(DATA_DIR_NAME)
}

/// `%LOCALAPPDATA%` itself (get-kafka.ps1 keeps its note in `KafkaKit` there).
pub fn local_appdata() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn app_log(data_dir: &Path) -> PathBuf {
    data_dir.join(APP_LOG)
}

pub fn quit_flag(data_dir: &Path) -> PathBuf {
    data_dir.join(QUIT_FLAG)
}

pub fn bridge_log(data_dir: &Path) -> PathBuf {
    data_dir.join(BRIDGE_LOG)
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn under_local_appdata() {
        let base = PathBuf::from("base");
        let dir = data_dir_from(Some(base.clone().into_os_string()), None);
        assert_eq!(dir, base.join("KafkaTTS"));
        assert_eq!(app_log(&dir), base.join("KafkaTTS").join("app.log"));
        assert_eq!(quit_flag(&dir), base.join("KafkaTTS").join("app-quit.flag"));
    }

    #[test]
    fn falls_back_to_home() {
        let home = PathBuf::from("home");
        assert_eq!(data_dir_from(None, Some(home.clone())), home.join("KafkaTTS"));
        assert_eq!(data_dir_from(Some(OsString::new()), Some(home.clone())), home.join("KafkaTTS"));
        assert_eq!(data_dir_from(None, None), PathBuf::from(".").join("KafkaTTS"));
    }
}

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
/// The server's record of load tries that did not end well (`server/kafkatts/httpd.py`), in its state folder
/// (the data folder: `kafka_server.py` keeps it beside its log): removed when the server is started on
/// purpose, so that it loads at once (`Clear-LoadTries`).
pub const RESTARTS_FILE: &str = "restarts.txt";
/// `app.log` is moved to `app.log.1` when it grows past this (`Write-AppLog`).
pub const APP_LOG_LIMIT: u64 = 200_000;
/// What the flag file says (`Set-AppQuitFlag`); only its presence matters.
const QUIT_FLAG_TEXT: &str = "opening it starts the voice again";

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

/// `Set-AppQuitFlag`: leaves the flag, so that nothing starts the server again until the app is opened.
/// `stamp` is when, as text.
pub fn set_quit_flag(data_dir: &Path, stamp: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    std::fs::write(
        quit_flag(data_dir),
        format!("Koaxia TTS was quit at {stamp}; {QUIT_FLAG_TEXT}\r\n"),
    )
}

/// `Clear-AppQuitFlag`: opening the app asks for the voice again. No flag is not an error.
pub fn clear_quit_flag(data_dir: &Path) -> std::io::Result<()> {
    remove_if_there(&quit_flag(data_dir))
}

/// `Clear-LoadTries`: the server loads at once when started on purpose.
pub fn clear_load_tries(data_dir: &Path) -> std::io::Result<()> {
    remove_if_there(&data_dir.join(RESTARTS_FILE))
}

fn remove_if_there(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// `Write-AppLog`: one line, `<stamp> <text>`, CRLF, appended to `log`; a log over [`APP_LOG_LIMIT`] is
/// moved to `<log>.1` first (replacing the one there).
pub fn append_log(log: &Path, stamp: &str, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    // The app logs from several threads: one rotation and one line at a time.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::metadata(log).map(|m| m.len() > APP_LOG_LIMIT).unwrap_or(false) {
        let mut old = log.as_os_str().to_owned();
        old.push(".1");
        // A log that cannot be moved (app.log.1 held open) still takes the line.
        let _ = std::fs::rename(log, PathBuf::from(old));
    }
    // One line, whatever the text holds.
    let text = text.replace(['\r', '\n'], " ");
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(log)?;
    file.write_all(format!("{stamp} {text}\r\n").as_bytes())
}

/// The time of day in `wait` from now, `HH:MM`, on the clock the logs use.
pub fn clock_in(wait: std::time::Duration) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    #[cfg(windows)]
    let ahead = u64::try_from(crate::win::time::utc_offset_minutes()).unwrap_or(0);
    #[cfg(not(windows))]
    let ahead = 0;
    let minute = ((secs + wait.as_secs()) / 60 + ahead) % (24 * 60);
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

/// Local time as the logs write it, `yyyy-MM-dd HH:mm:ss` (UTC where the local time is not known).
pub fn log_stamp() -> String {
    #[cfg(windows)]
    {
        crate::win::time::local_stamp()
    }
    #[cfg(not(windows))]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        utc_stamp(secs)
    }
}

/// `yyyy-MM-dd HH:mm:ss` for seconds since 1970 (UTC).
pub fn utc_stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

pub fn bridge_log(data_dir: &Path) -> PathBuf {
    data_dir.join(BRIDGE_LOG)
}

/// The user's own folder.
pub(crate) fn home_dir() -> Option<PathBuf> {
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

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kafka-paths-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_quit_flag_is_set_and_cleared() {
        let dir = scratch("flag");
        assert!(!quit_flag(&dir).exists());
        clear_quit_flag(&dir).unwrap(); // nothing there: fine
        set_quit_flag(&dir, "2026-12-11 10:00:00").unwrap();
        assert!(quit_flag(&dir).is_file());
        let text = std::fs::read_to_string(quit_flag(&dir)).unwrap();
        assert!(text.starts_with("Koaxia TTS was quit at 2026-12-11 10:00:00;") && text.ends_with("\r\n"));
        clear_quit_flag(&dir).unwrap();
        assert!(!quit_flag(&dir).exists());
        std::fs::write(dir.join(RESTARTS_FILE), "x").unwrap();
        clear_load_tries(&dir).unwrap();
        assert!(!dir.join(RESTARTS_FILE).exists());
        clear_load_tries(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_log_rotates_past_200_kb() {
        let dir = scratch("log");
        let log = app_log(&dir);
        append_log(&log, "2026-12-11 10:00:00", "first\r\nline").unwrap();
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "2026-12-11 10:00:00 first  line\r\n"
        );
        std::fs::write(&log, vec![b'x'; APP_LOG_LIMIT as usize]).unwrap();
        append_log(&log, "s", "still one file").unwrap(); // at the limit, not past it
        assert!(!dir.join("app.log.1").exists());
        append_log(&log, "s", "now two").unwrap();
        assert!(dir.join("app.log.1").exists());
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "s now two\r\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn utc_stamps() {
        assert_eq!(utc_stamp(0), "1970-01-01 00:00:00");
        assert_eq!(utc_stamp(951_782_400), "2000-02-29 00:00:00");
        assert_eq!(utc_stamp(1_796_986_799), "2026-12-11 10:59:59");
    }

    #[test]
    fn the_time_of_day_is_the_one_after_the_wait() {
        let at = |wait: u64| {
            let text = clock_in(std::time::Duration::from_secs(wait));
            let (hours, minutes) = text.split_once(':').unwrap();
            assert_eq!((hours.len(), minutes.len()), (2, 2), "{text}");
            hours.parse::<u32>().unwrap() * 60 + minutes.parse::<u32>().unwrap()
        };
        let later = (at(61 * 60) + 24 * 60 - at(0)) % (24 * 60);
        assert!((60..=62).contains(&later), "{later} minutes"); // a minute may pass between the two
    }

    #[test]
    fn falls_back_to_home() {
        let home = PathBuf::from("home");
        assert_eq!(data_dir_from(None, Some(home.clone())), home.join("KafkaTTS"));
        assert_eq!(
            data_dir_from(Some(OsString::new()), Some(home.clone())),
            home.join("KafkaTTS")
        );
        assert_eq!(data_dir_from(None, None), PathBuf::from(".").join("KafkaTTS"));
    }
}

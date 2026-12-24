//! The record of loads that did not end well (`restarts.txt` next to the logs: `<tries> <unix time> <logon session>`),
//! which the Python worker (`httpd.py`) and `voice_worker` share. A try is written down as its load starts and taken off
//! when the voice is ready, so a crash, a hang and an error all count, and the next worker waits before it tries again.
//! Beside it, `last-load.txt`: how long the last good load took.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::pyjson::py_round;

/// Tries older than this are forgotten (`RESTARTS_FORGOTTEN_AFTER_S`).
const FORGOTTEN_AFTER: f64 = 3600.0;

/// When and where a try belongs. One from another logon or from before the PC started is forgotten: "update the driver
/// and restart the PC" must not be answered with half an hour of waiting (`windows_session`).
#[derive(Debug, Clone, Default)]
pub struct Session {
    /// The logon session's id; empty when it is not known, and everywhere but on Windows.
    pub logon: String,
    /// The unix time the PC started.
    pub booted: Option<f64>,
}

impl Session {
    pub fn now() -> Session {
        #[cfg(windows)]
        {
            Session {
                logon: crate::win::session::logon_id().unwrap_or_default(),
                booted: Some(unix_now() - crate::win::session::running_for().as_secs_f64()),
            }
        }
        #[cfg(not(windows))]
        Session::default()
    }
}

pub fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// The two files of one state folder.
pub struct LoadTries {
    record: PathBuf,
    last_load: PathBuf,
}

impl LoadTries {
    pub fn in_folder(dir: &Path) -> LoadTries {
        LoadTries {
            record: dir.join(crate::paths::RESTARTS_FILE),
            last_load: dir.join("last-load.txt"),
        }
    }

    /// How many tries in a row did not end well, of the last hour, this logon and this start of the PC
    /// (`earlier_failed_tries`).
    pub fn failed(&self, now: f64, session: &Session) -> u32 {
        let read = || {
            let text = std::fs::read_to_string(&self.record).ok()?;
            let mut parts = text.split_whitespace();
            let tries: i64 = parts.next()?.parse().ok()?;
            let at: f64 = parts.next()?.parse().ok()?;
            let counts = now - at < FORGOTTEN_AFTER
                && parts.next().unwrap_or("") == session.logon
                && session.booted.is_none_or(|booted| at > booted - 60.0); // the clock may have moved a little
            counts.then_some(tries.clamp(0, i64::from(u32::MAX)) as u32)
        };
        read().unwrap_or(0)
    }

    /// Writes down that a load starts now, after `failed` that did not end well (`note_load_try`).
    pub fn note(&self, failed: u32, now: f64, session: &Session) {
        let line = format!(
            "{} {} {}",
            failed.saturating_add(1),
            py_round(now, 0) as i64,
            session.logon
        );
        write(&self.record, line.trim_end());
    }

    /// The load ended well, in `took`: earlier tries are forgotten.
    pub fn loaded(&self, took: Duration) {
        write(&self.last_load, &format!("{:.1}", took.as_secs_f64()));
        let _ = std::fs::remove_file(&self.record);
    }

    /// How long the last good load took, in seconds, whichever model it was.
    pub fn last_load(&self) -> Option<f64> {
        let text = std::fs::read_to_string(&self.last_load).ok()?;
        text.split_whitespace().next()?.parse().ok()
    }
}

/// How long to wait before a load, after `failed` tries that did not end well: `first`, doubling up to `most`
/// (`retry_wait`).
pub fn wait_after(failed: u32, first: Duration, most: Duration) -> Duration {
    match failed {
        0 => Duration::ZERO,
        n => first.saturating_mul(1 << (n - 1).min(16)).min(most),
    }
}

/// Swapped in whole: the server may end this process at any moment. A folder that cannot be written is no error.
fn write(path: &Path, line: &str) {
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, format!("{line}\n")).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> (PathBuf, LoadTries) {
        let dir = std::env::temp_dir().join(format!("kafka-tries-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tries = LoadTries::in_folder(&dir);
        (dir, tries)
    }

    fn session(logon: &str, booted: f64) -> Session {
        Session {
            logon: logon.into(),
            booted: Some(booted),
        }
    }

    fn wait(failed: u32) -> f64 {
        wait_after(failed, Duration::from_secs(120), Duration::from_secs(1800)).as_secs_f64()
    }

    // test_retries_back_off_while_loads_keep_failing
    #[test]
    fn the_waits_grow_while_loads_keep_failing() {
        let (dir, tries) = folder("grow");
        let here = session("0-3e7", 500.0);
        let waits: Vec<f64> = (0..7)
            .map(|i| {
                let now = 1000.0 + 300.0 * f64::from(i);
                let failed = tries.failed(now, &here);
                tries.note(failed, now, &here);
                wait(failed)
            })
            .collect();
        assert_eq!(waits, [0.0, 120.0, 240.0, 480.0, 960.0, 1800.0, 1800.0]);
        assert_eq!(wait(u32::MAX), 1800.0);
        assert_eq!(
            std::fs::read_to_string(dir.join("restarts.txt")).unwrap(),
            "7 2800 0-3e7\n"
        );
        assert_eq!(tries.failed(2800.0 + 3601.0, &here), 0); // an hour without one
        for broken in ["garbage", "", "3", "x 2800 0-3e7", "-4 2800 0-3e7"] {
            std::fs::write(dir.join("restarts.txt"), broken).unwrap();
            assert_eq!(tries.failed(2800.0, &here), 0, "{broken:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(tries.failed(2800.0, &here), 0);
        tries.note(0, 1.0, &here); // no folder: nothing written, no error
    }

    // test_signing_out_or_restarting_forgets_failed_tries
    #[test]
    fn signing_out_or_a_restart_forgets_them() {
        let (dir, tries) = folder("forget");
        tries.note(4, 5000.0, &session("0-3e7", 1000.0));
        assert_eq!(tries.failed(5100.0, &session("0-3e7", 1000.0)), 5);
        assert_eq!(tries.failed(5100.0, &session("0-9a1", 1000.0)), 0); // a new logon
        assert_eq!(tries.failed(5100.0, &session("0-3e7", 5070.0)), 0); // started since
        assert_eq!(tries.failed(5100.0, &session("0-3e7", 5030.0)), 5); // the clock moved a little
        std::fs::write(dir.join("restarts.txt"), "2 5000\r\n").unwrap(); // no logon known; as Python ends a line on Windows
        assert_eq!(tries.failed(5100.0, &session("0-3e7", 1000.0)), 0);
        assert_eq!(tries.failed(5100.0, &Session::default()), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_good_load_leaves_its_time_and_no_tries() {
        let (dir, tries) = folder("good");
        assert_eq!(tries.last_load(), None);
        tries.note(2, 5000.0, &Session::default());
        tries.loaded(Duration::from_millis(12_340));
        assert_eq!(tries.failed(5001.0, &Session::default()), 0);
        assert_eq!(tries.last_load(), Some(12.3));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1); // no record, no .tmp
        let _ = std::fs::remove_dir_all(&dir);
    }
}

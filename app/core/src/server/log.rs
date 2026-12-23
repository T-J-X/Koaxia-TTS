//! `server.log`, written as the Python supervisor writes it (`setup_logging` in `kafka_server.py`):
//! `2026-12-14 10:00:00,123 INFO message`, rotated at 2 MB with two old copies (`server.log.1`, `.2`).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const MAX_BYTES: u64 = 2_000_000;
pub const BACKUPS: u32 = 2;

pub struct Log {
    path: PathBuf,
    verbose: bool,
    file: Mutex<Option<File>>,
}

impl Log {
    pub fn open(path: &Path, verbose: bool) -> Log {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let file = OpenOptions::new().create(true).append(true).open(path).ok();
        Log {
            path: path.to_path_buf(),
            verbose,
            file: Mutex::new(file),
        }
    }

    /// A log that writes nowhere (tests).
    pub fn none() -> Log {
        Log {
            path: PathBuf::new(),
            verbose: false,
            file: Mutex::new(None),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn info(&self, text: &str) {
        self.write("INFO", text);
    }
    pub fn warning(&self, text: &str) {
        self.write("WARNING", text);
    }
    pub fn error(&self, text: &str) {
        self.write("ERROR", text);
    }
    pub fn debug(&self, text: &str) {
        if self.verbose {
            self.write("DEBUG", text);
        }
    }

    fn write(&self, level: &str, text: &str) {
        let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
        let Some(f) = file.as_mut() else {
            return;
        };
        let line = format!("{} {level} {text}\n", stamp());
        if f.metadata()
            .map(|m| m.len() + line.len() as u64 > MAX_BYTES)
            .unwrap_or(false)
        {
            *file = None;
            rotate(&self.path);
            *file = OpenOptions::new().create(true).append(true).open(&self.path).ok();
        }
        if let Some(f) = file.as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

/// `RotatingFileHandler.doRollover`: `.1` to `.2`, the log to `.1`.
fn rotate(path: &Path) {
    let numbered = |n: u32| {
        let mut p = path.as_os_str().to_owned();
        p.push(format!(".{n}"));
        PathBuf::from(p)
    };
    for n in (1..BACKUPS).rev() {
        let (from, to) = (numbered(n), numbered(n + 1));
        if from.exists() {
            let _ = std::fs::remove_file(&to);
            let _ = std::fs::rename(&from, &to);
        }
    }
    let _ = std::fs::remove_file(numbered(1));
    let _ = std::fs::rename(path, numbered(1));
}

/// Local time with milliseconds, as Python's logging writes `asctime`.
fn stamp() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_millis());
    format!("{},{millis:03}", crate::paths::log_stamp())
}

/// Appends why the server did not start to the default log (`note_startup_failure`): a failure before
/// logging is set up would otherwise leave no trace at all.
pub fn note_startup_failure(server_log: &Path, text: &str) {
    if let Some(dir) = server_log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(server_log) {
        let _ = writeln!(
            f,
            "{} ERROR the server did not start: {}",
            crate::paths::log_stamp(),
            text.trim()
        );
    }
}

/// Has every panic from now on leave a line in the log at `path`: what, where, and in which thread. The exe is built
/// with `panic = "abort"`, so a panic ends the process, and what it prints goes to a console file at best. The line is
/// written past [`Log`], whose lock the panicking thread may hold.
pub fn note_panics(path: &Path) {
    let path = path.to_path_buf();
    let print = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let what = info.to_string().replace(['\r', '\n'], " ");
        let thread = std::thread::current();
        let line = format!(
            "{} ERROR crashed in thread {}: {what}\n",
            stamp(),
            thread.name().unwrap_or("without a name")
        );
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = f.write_all(line.as_bytes());
        }
        print(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not a test of its own: `a_panic_leaves_a_line_in_the_log` runs it in a process of its own, where it panics.
    #[test]
    #[ignore = "run by a_panic_leaves_a_line_in_the_log"]
    fn panics_while_it_holds_the_log() {
        let path = PathBuf::from(std::env::var_os("KAFKA_TTS_TEST_PANIC_LOG").expect("run by the other test"));
        note_panics(&path);
        let log = Log::open(&path, false);
        log.info("before");
        let _held = log.file.lock();
        let numbers: Vec<u32> = Vec::new();
        let _ = std::hint::black_box(&numbers)[7];
    }

    #[test]
    fn a_panic_leaves_a_line_in_the_log() {
        let path = std::env::temp_dir().join(format!("kafka-panic-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "--ignored",
                "server::log::tests::panics_while_it_holds_the_log",
            ])
            .env("KAFKA_TTS_TEST_PANIC_LOG", &path)
            .output()
            .unwrap();
        assert!(!out.status.success());
        let text = std::fs::read_to_string(&path).unwrap();
        let last = text.lines().last().unwrap();
        assert!(
            last.contains(" ERROR crashed in thread server::log::tests::panics_while_it_holds_the_log: panicked at ")
                && last.contains("log.rs:")
                && last.contains("index out of bounds: the len is 0 but the index is 7"),
            "{text}"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn lines_and_rotation() {
        let dir = std::env::temp_dir().join(format!("kafka-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("server.log");
        let log = Log::open(&path, false);
        log.info("hello");
        log.debug("hidden");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with(" INFO hello\n") && !text.contains("hidden"), "{text}");
        let stamp = text.split(" INFO").next().unwrap();
        assert_eq!(stamp.len(), "2026-12-14 10:00:00,123".len());
        let big = "x".repeat(700_000);
        for _ in 0..7 {
            log.warning(&big);
        }
        assert!(dir.join("server.log.1").exists() && dir.join("server.log.2").exists());
        assert!(std::fs::metadata(&path).unwrap().len() <= MAX_BYTES);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

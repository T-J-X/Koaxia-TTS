//! The bridge's log: %LOCALAPPDATA%\KafkaTTS\bridge.log (one line per spoken line, plus anything
//! that went wrong), cut back to its newer half once past 1 MB.

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 1 << 20;

pub fn folder() -> Option<PathBuf> {
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER
        .get_or_init(|| {
            let base = std::env::var_os("KAFKA_TTS_LOG_DIR")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("KafkaTTS")))?;
            std::fs::create_dir_all(&base).ok()?;
            Some(base)
        })
        .clone()
}

pub fn start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

fn lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (h, m, s) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    format!("{h:02}:{m:02}:{s:02}Z")
}

pub fn write(message: &str) {
    let Some(folder) = folder() else { return };
    let path = folder.join("bridge.log");
    let Ok(_guard) = lock().lock() else { return };
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES)
        && let Ok(bytes) = std::fs::read(&path)
    {
        // Keep the newer half, from a line start (bytes, so a cut never splits a character).
        let half = bytes.len() / 2;
        let cut = bytes[half..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(half, |i| half + i + 1);
        let _ = std::fs::write(&path, &bytes[cut..]);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{} [{}] {message}", timestamp(), std::process::id());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rotation_keeps_whole_lines_of_multibyte_text() {
        const CHILD: &str = "KAFKA_BRIDGE_ROTATION_TEST_CHILD";
        let line = "Kafka sagt Ã¤â†’Ã¼ ðŸŽ» ".repeat(40);
        if std::env::var_os(CHILD).is_some() {
            // This child runs only this test. Its log directory was set before process startup.
            for _ in 0..1500 {
                super::write(&line);
            }
            return;
        }

        let dir = std::env::temp_dir().join(format!("kafka_log_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (_, module) = module_path!().split_once("::").unwrap();
        let test = format!("{module}::rotation_keeps_whole_lines_of_multibyte_text");
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &test, "--nocapture"])
            .env(CHILD, "1")
            .env("KAFKA_TTS_LOG_DIR", &dir)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "child test failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = std::fs::read_to_string(dir.join("bridge.log")).unwrap();
        assert!(text.len() as u64 <= super::MAX_BYTES + 2 * line.len() as u64 + 200);
        assert!(text.lines().all(|l| l.ends_with(line.as_str())));
        assert!(
            text.lines()
                .next()
                .is_some_and(|l| { l.as_bytes().first().is_some_and(u8::is_ascii_digit) && l.contains("Z [") })
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

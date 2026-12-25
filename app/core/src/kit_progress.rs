//! The update download's progress, for the update banner's liquid bar (docs/REDESIGN.md, section 9).
//!
//! Download update runs get-kafka.ps1 in a window of its own ([`crate::update::update_args`]). That script
//! already tells its own download screen how far it is: it writes a small JSON file, `ui\progress.json` in
//! the kit folder (`KAFKA_KIT_DIR`, else `%LOCALAPPDATA%\KafkaKit`), with the stage (1 connecting,
//! 2 downloading, 3 joining, 4 verifying, 5 unpacking), a percent or the bytes done and the total, and, while a
//! part downloads, the part file's path (its length is the live byte count). The exe's own updater
//! (`win::install::fetch`) writes the same file in its own folder, and in it also `wow` (it waits for the game to
//! close), `retry` (for the connection to come back; `retryAt`: how long the part was then) and `full` (a fast update did
//! not do).
//! This module reads either, read-only, and says what the banner shows. Nothing here starts, stops or writes anything.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::Serialize;
use serde_json::Value;

/// The largest progress file read: it is a few hundred bytes; anything far bigger is not one.
const MAX_FILE_BYTES: u64 = 64 * 1024;

/// What the banner shows of the download.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct KitProgress {
    /// 0 to 100, for the bar.
    pub percent: f64,
    /// 1 connecting, 2 downloading, 3 joining, 4 verifying, 5 unpacking (get-kafka.ps1's own stages).
    pub stage: u8,
    /// A short sentence-case label for the stage ("Downloading", "Verifying"...).
    pub label: String,
    /// While downloading: the bytes done and the total.
    pub bytes: Option<(u64, u64)>,
    /// The kit is ready and its installer starts (it closes this app).
    pub done: bool,
    /// The download stopped with an error (get-kafka.ps1 says how in its own window).
    pub failed: bool,
    /// The download screen was closed (cancelled, finished, or the script ended).
    pub closed: bool,
    /// The newest kit is already installed: nothing was downloaded.
    pub current: bool,
    /// Why it stopped, on one line, when the file says.
    pub error: Option<String>,
    /// When the file was last written (milliseconds since 1970), so a page can ignore a file from an earlier
    /// download.
    pub updated_ms: u64,
}

/// The longest reason shown.
const MAX_ERROR_CHARS: usize = 400;

impl KitProgress {
    /// A stop the app saw itself (the updater never started, or ended without a word).
    pub fn stopped(why: &str, updated_ms: u64) -> KitProgress {
        KitProgress {
            percent: 0.0,
            stage: 1,
            label: STOPPED.into(),
            bytes: None,
            done: false,
            failed: true,
            closed: false,
            current: false,
            error: one_line(why),
            updated_ms,
        }
    }

    /// The newest kit is installed already, which the app heard another way than from the script's own file.
    pub fn current(updated_ms: u64) -> KitProgress {
        KitProgress {
            percent: 100.0,
            failed: false,
            closed: true,
            current: true,
            label: CURRENT.into(),
            error: None,
            ..KitProgress::stopped("", updated_ms)
        }
    }

    /// Whether this is an end without an install: stopped, nothing newer, or its window closed before the kit was
    /// ready (`isOver` in `js/update.js`).
    pub fn is_over(&self) -> bool {
        self.failed || self.current || (self.closed && !self.done)
    }

    /// An update that runs and has written nothing about how far it is.
    pub fn at_work(updated_ms: u64) -> KitProgress {
        KitProgress {
            failed: false,
            label: AT_WORK.into(),
            error: None,
            ..KitProgress::stopped("", updated_ms)
        }
    }
}

const STOPPED: &str = "Download stopped";
const AT_WORK: &str = "Working";
const CURRENT: &str = "Already up to date";
/// The banner promised a fast update, and the new kit needs all of it (`js/update.js` says why on the card).
const FULL_KIT: &str = "Full kit";

/// Of several progress files' snapshots, the one written last: the download that runs now.
pub fn newest(all: impl IntoIterator<Item = Option<KitProgress>>) -> Option<KitProgress> {
    all.into_iter().flatten().max_by_key(|p| p.updated_ms)
}

/// Text from a file as one short line: no control characters, runs of spaces and line ends as one space.
fn one_line(text: &str) -> Option<String> {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| w.chars().filter(|c| !c.is_control()).collect())
        .collect();
    let line: String = words.join(" ").chars().take(MAX_ERROR_CHARS).collect();
    (!line.is_empty()).then_some(line)
}

/// Where get-kafka.ps1 writes its progress: `<kit dir>\ui\progress.json`, the kit dir being `KAFKA_KIT_DIR`
/// when set, else `%LOCALAPPDATA%\KafkaKit` (get-kafka.ps1's `$Root`). None without either.
pub fn progress_file(kit_dir: Option<&OsStr>, local_app_data: Option<&OsStr>) -> Option<PathBuf> {
    let root = match kit_dir.filter(|d| !d.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => Path::new(local_app_data.filter(|d| !d.is_empty())?).join("KafkaKit"),
    };
    Some(root.join("ui").join("progress.json"))
}

/// Reads the progress file and, while a part downloads, that part's length. None when there is no file, it
/// is too big, or it does not read as get-kafka.ps1's progress.
pub fn read_progress(path: &Path) -> Option<KitProgress> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    // Windows PowerShell 5.1 may write a byte order mark.
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    // The part's length counts only for a part file get-kafka.ps1 itself keeps: under the kit folder, in one of
    // its download-<tag> folders (never a UNC path, a ".." or anywhere else the file might name).
    let kit_dir = path.parent().and_then(Path::parent);
    let partial = value
        .get("partialPath")
        .and_then(Value::as_str)
        .map(Path::new)
        .filter(|p| kit_dir.is_some_and(|kit| is_kit_download(kit, p)))
        .and_then(|p| std::fs::metadata(p).ok())
        .filter(std::fs::Metadata::is_file)
        .map(|m| m.len());
    let updated_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    progress_from(&value, partial, updated_ms)
}

/// Whether `part` is a file in one of the kit's own download folders: `<kit>\download-<tag>\...`, with no
/// `..` anywhere (a path the progress file names is only followed when the script could have written there).
fn is_kit_download(kit: &Path, part: &Path) -> bool {
    if part.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    let Ok(rest) = part.strip_prefix(kit) else {
        return false;
    };
    let mut parts = rest.components();
    matches!(parts.next(), Some(Component::Normal(folder)) if folder.to_string_lossy().starts_with("download-"))
        && parts.next().is_some()
}

/// What one progress snapshot means for the bar (pure: the file's JSON, the part file's length if any).
pub fn progress_from(value: &Value, partial_len: Option<u64>, updated_ms: u64) -> Option<KitProgress> {
    let object = value.as_object()?;
    let flag = |key: &str| object.get(key).and_then(Value::as_bool).unwrap_or(false);
    let number = |key: &str| object.get(key).and_then(Value::as_f64);
    let closed = flag("close");
    let done = flag("done");
    let current = flag("current");
    let failed = object.get("error").is_some_and(|e| !e.is_null());
    let stage = number("stage").map_or(0, |s| s.clamp(0.0, 5.0) as u8);
    if stage == 0 && !closed && !done && !current {
        return None;
    }

    let total = number("totalBytes").filter(|t| *t > 0.0);
    let bytes = match (stage, total) {
        (2, Some(total)) => {
            let done_bytes = number("doneBytes").unwrap_or(0.0).max(0.0) + partial_len.unwrap_or(0) as f64;
            Some((done_bytes.min(total) as u64, total as u64))
        }
        _ => None,
    };
    let percent = if done || current {
        100.0
    } else if let Some((now, total)) = bytes {
        // get-kafka.ps1's own scale: the download runs from 5% to 75% of the whole job.
        5.0 + 70.0 * (now as f64 / total as f64)
    } else {
        number("pct").unwrap_or(match stage {
            1 => 2.0,
            2 => 5.0,
            3 => 76.0,
            4 => 82.0,
            _ => 92.0,
        })
    }
    .clamp(0.0, 100.0);

    let label = if failed {
        STOPPED
    } else if current {
        CURRENT
    } else if done {
        "Ready to install"
    } else if flag("wow") {
        "Ready: close World of Warcraft to install it"
    } else {
        // (it is written before the next try; once the part grows, the connection is back)
        let still = number("retryAt").is_none_or(|at| partial_len.unwrap_or(0) as f64 <= at);
        // One line on the card, before the amount: a longer one would push that out of sight
        match stage {
            1 => "Connecting",
            2 if flag("retry") && still => "Reconnecting",
            2 if flag("full") => FULL_KIT,
            2 => "Downloading",
            3 => "Joining the parts",
            4 => "Verifying",
            5 => "Unpacking",
            _ => "Closed",
        }
    }
    .to_string();

    Some(KitProgress {
        percent,
        stage,
        label,
        bytes,
        done,
        failed,
        closed,
        current,
        error: object.get("error").and_then(Value::as_str).and_then(one_line),
        updated_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_update_at_work_is_neither_over_nor_silent() {
        let p = KitProgress::at_work(42);
        assert!(!p.failed && !p.done && !p.closed && !p.current && p.error.is_none());
        assert_eq!((p.stage, p.label.as_str(), p.updated_ms), (1, "Working", 42));
        // The newest word wins: a stop said after it ends the update on the page
        let stop = KitProgress::stopped("No was clicked", 43);
        assert_eq!(newest([Some(p), Some(stop.clone())]), Some(stop));
    }

    #[test]
    fn the_file_is_in_the_kit_folder() {
        let local = OsStr::new(r"D:\Local");
        assert_eq!(
            progress_file(None, Some(local)),
            Some(Path::new(r"D:\Local").join("KafkaKit").join("ui").join("progress.json"))
        );
        assert_eq!(
            progress_file(Some(OsStr::new("D:/kit")), Some(local)),
            Some(Path::new("D:/kit").join("ui").join("progress.json"))
        );
        // An empty KAFKA_KIT_DIR is not a folder: the default stands.
        assert_eq!(
            progress_file(Some(OsStr::new("")), Some(local)),
            progress_file(None, Some(local))
        );
        assert_eq!(progress_file(None, None), None);
    }

    #[test]
    fn a_part_downloading_counts_its_live_bytes() {
        let snapshot = json!({ "stage": 2, "doneBytes": 1_000, "totalBytes": 4_000, "partialPath": "x" });
        let p = progress_from(&snapshot, Some(1_000), 7).unwrap();
        assert_eq!(p.bytes, Some((2_000, 4_000)));
        assert!((p.percent - 40.0).abs() < 1e-9, "5 + 70 * 0.5");
        assert_eq!(p.label, "Downloading");
        assert_eq!(p.updated_ms, 7);
        assert!(!p.done && !p.failed && !p.closed);
    }

    #[test]
    fn bytes_never_pass_the_total() {
        let snapshot = json!({ "stage": 2, "doneBytes": 3_900, "totalBytes": 4_000 });
        let p = progress_from(&snapshot, Some(500), 0).unwrap();
        assert_eq!(p.bytes, Some((4_000, 4_000)));
        assert!((p.percent - 75.0).abs() < 1e-9);
    }

    #[test]
    fn the_later_stages_use_the_scripts_percent() {
        let p = progress_from(&json!({ "stage": 4, "pct": 86 }), None, 0).unwrap();
        assert_eq!((p.stage, p.percent, p.label.as_str()), (4, 86.0, "Verifying"));
        assert_eq!(p.bytes, None);
        let p = progress_from(&json!({ "stage": 3, "watchFile": "kit.zip", "totalBytes": 9 }), None, 0).unwrap();
        assert_eq!((p.percent, p.label.as_str()), (76.0, "Joining the parts"));
    }

    #[test]
    fn done_failed_and_closed_are_said() {
        let p = progress_from(&json!({ "stage": 5, "pct": 100, "done": true }), None, 0).unwrap();
        assert!(p.done);
        assert_eq!((p.percent, p.label.as_str()), (100.0, "Ready to install"));
        let p = progress_from(&json!({ "stage": 2, "error": "the network went away" }), None, 0).unwrap();
        assert!(p.failed);
        assert_eq!(p.label, "Download stopped");
        let p = progress_from(&json!({ "close": true }), None, 0).unwrap();
        assert!(p.closed);
        // The kit ready and its window closed: still done, never read as a cancel.
        let p = progress_from(&json!({ "close": true, "done": true }), None, 0).unwrap();
        assert!(p.done && p.closed);
        // Already installed: nothing was downloaded.
        let p = progress_from(&json!({ "close": true, "current": true }), None, 0).unwrap();
        assert!(p.current && p.closed && !p.done);
        assert_eq!((p.percent, p.label.as_str()), (100.0, "Already up to date"));
    }

    #[test]
    fn why_it_stopped_is_passed_on_as_one_clean_line() {
        let p = progress_from(
            &json!({ "stage": 2, "error": "not enough room on C:\r\n  Empty the \u{1b}[31mRecycle Bin" }),
            None,
            0,
        )
        .unwrap();
        assert_eq!(
            p.error.as_deref(),
            Some("not enough room on C: Empty the [31mRecycle Bin")
        );
        let long = progress_from(&json!({ "stage": 2, "error": "\u{e9}".repeat(2000) }), None, 0).unwrap();
        assert_eq!(long.error.unwrap().chars().count(), MAX_ERROR_CHARS);
        assert_eq!(progress_from(&json!({ "stage": 2 }), None, 0).unwrap().error, None);
        // An error with no words is still a stop
        let p = progress_from(&json!({ "stage": 2, "error": "" }), None, 0).unwrap();
        assert!(p.failed && p.error.is_none());
    }

    /// The banner promised a fast update; the new kit needs all of it. And a connection that is gone is waited for.
    #[test]
    fn a_long_download_says_why_it_is_long() {
        let at = |more: Value, part: u64| {
            let mut v = json!({ "stage": 2, "doneBytes": 10, "totalBytes": 100 });
            for (k, x) in more.as_object().unwrap() {
                v[k.as_str()] = x.clone();
            }
            progress_from(&v, Some(part), 0).unwrap()
        };
        assert_eq!(at(json!({}), 0).label, "Downloading");
        assert_eq!(at(json!({ "full": true }), 0).label, FULL_KIT);
        let waits = at(json!({ "full": true, "retry": true, "retryAt": 20 }), 20);
        assert_eq!(waits.label, "Reconnecting");
        assert_eq!(waits.bytes, Some((30, 100)));
        // It is back: the part grows, and nothing writes the file until the part is there
        assert_eq!(
            at(json!({ "full": true, "retry": true, "retryAt": 20 }), 21).label,
            FULL_KIT
        );
        // The page knows the word, and says why on the card
        let page = include_str!("../../ui/js/update.js");
        assert!(page.contains(&format!(
            "p.label === '{FULL_KIT}' ? 'This version needs the full kit. '"
        )));
    }

    #[test]
    fn an_update_that_waits_for_the_game_says_so() {
        let p = progress_from(&json!({ "stage": 5, "pct": 97, "wow": true }), None, 0).unwrap();
        assert_eq!(p.label, "Ready: close World of Warcraft to install it");
        assert!(!p.done && !p.failed && p.percent == 97.0);
    }

    #[test]
    fn the_file_written_last_is_the_live_download() {
        let at = |ms| progress_from(&json!({ "stage": 2 }), None, ms);
        assert_eq!(newest([at(5), at(9), None]).unwrap().updated_ms, 9);
        assert_eq!(newest([at(9), at(5)]).unwrap().updated_ms, 9);
        assert_eq!(newest([None, at(1)]).unwrap().updated_ms, 1);
        assert_eq!(newest([None, None]), None);
    }

    #[test]
    fn a_stop_the_app_saw_itself_reads_like_any_other() {
        let p = KitProgress::stopped("Windows was not given a Yes", 12);
        assert!(p.failed && !p.done && !p.closed);
        assert_eq!((p.label.as_str(), p.updated_ms), ("Download stopped", 12));
        assert_eq!(p.error.as_deref(), Some("Windows was not given a Yes"));
    }

    #[test]
    fn anything_else_is_no_progress() {
        assert_eq!(progress_from(&json!([1, 2]), None, 0), None);
        assert_eq!(progress_from(&json!({}), None, 0), None);
        assert_eq!(progress_from(&json!({ "stage": "two" }), None, 0), None);
    }

    #[test]
    fn the_file_and_its_part_are_read_from_disk() {
        let dir = std::env::temp_dir().join(format!("kafka-kit-progress-{}", std::process::id()));
        let ui = dir.join("ui");
        let downloads = dir.join("download-kit-v0.13.3");
        std::fs::create_dir_all(&ui).unwrap();
        std::fs::create_dir_all(&downloads).unwrap();
        let part = downloads.join("part.001");
        std::fs::write(&part, vec![0u8; 250]).unwrap();
        let file = ui.join("progress.json");
        // With a byte order mark, as Windows PowerShell may write.
        let body = format!(
            "\u{feff}{}",
            json!({ "stage": 2, "doneBytes": 250, "totalBytes": 1_000, "partialPath": part.to_string_lossy() })
        );
        std::fs::write(&file, body).unwrap();
        let p = read_progress(&file).unwrap();
        assert_eq!(p.bytes, Some((500, 1_000)));
        assert!(p.updated_ms > 0);
        // A part anywhere else (outside the kit's download folders) is not followed.
        let stray = dir.join("stray.bin");
        std::fs::write(&stray, vec![0u8; 400]).unwrap();
        for elsewhere in [stray.clone(), downloads.join("..").join("stray.bin")] {
            let body = json!({ "stage": 2, "doneBytes": 250, "totalBytes": 1_000, "partialPath": elsewhere.to_string_lossy() });
            std::fs::write(&file, body.to_string()).unwrap();
            assert_eq!(
                read_progress(&file).unwrap().bytes,
                Some((250, 1_000)),
                "{}",
                elsewhere.display()
            );
        }
        // No file: no progress.
        assert_eq!(read_progress(&dir.join("missing.json")), None);
        // Not JSON: no progress.
        std::fs::write(&file, "not json").unwrap();
        assert_eq!(read_progress(&file), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

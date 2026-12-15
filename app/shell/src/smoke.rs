//! `--smoke-test <report.json>`: start, load the UI, and exit. The page's `ui_ready` call writes its
//! report (what it built) to the file and the app exits 0; with no call within the time limit it exits 3.
//! Windows CI runs the exe this way to prove it starts and its UI loads in WebView2.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Value, json};
use tauri::{AppHandle, Runtime};

const FLAG: &str = "--smoke-test";
const TIME_LIMIT: Duration = Duration::from_secs(90);

#[derive(Default)]
pub struct SmokeTest {
    report: Mutex<Option<PathBuf>>,
}

impl SmokeTest {
    /// From the command line: `--smoke-test <path>` or `--smoke-test=<path>`.
    pub fn from_args(args: impl IntoIterator<Item = OsString>) -> Self {
        let mut args = args.into_iter();
        let mut report = None;
        while let Some(arg) = args.next() {
            if arg == FLAG {
                report = args.next().map(PathBuf::from);
            } else if let Some(path) = arg
                .to_str()
                .and_then(|a| a.strip_prefix(FLAG).and_then(|r| r.strip_prefix('=')))
            {
                report = Some(PathBuf::from(path));
            }
        }
        SmokeTest {
            report: Mutex::new(report),
        }
    }

    pub fn active(&self) -> bool {
        self.report.lock().map(|r| r.is_some()).unwrap_or(false)
    }

    /// In a smoke test, exits with 3 if the page has not called `ui_ready` in time.
    pub fn arm(&self) {
        if self.active() {
            std::thread::spawn(|| {
                std::thread::sleep(TIME_LIMIT);
                std::process::exit(3);
            });
        }
    }

    /// The page is up: in a smoke test, write `page` (with the app's own part) and exit.
    pub fn finish<R: Runtime>(&self, app: &AppHandle<R>, page: Value) {
        let Some(path) = self.report.lock().ok().and_then(|mut r| r.take()) else {
            return;
        };
        let report = json!({
            "app": kafka_app_core::PRODUCT_NAME,
            "app_version": kafka_app_core::APP_VERSION,
            "page": page,
        });
        let written = serde_json::to_vec_pretty(&report)
            .map_err(std::io::Error::other)
            .and_then(|b| std::fs::write(&path, b));
        app.exit(if written.is_ok() { 0 } else { 4 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn reads_the_flag() {
        assert!(!SmokeTest::from_args(args(&["app"])).active());
        assert!(SmokeTest::from_args(args(&["app", "--smoke-test", "r.json"])).active());
        assert!(SmokeTest::from_args(args(&["app", "--smoke-test=r.json"])).active());
        assert!(!SmokeTest::from_args(args(&["app", "--smoke-test"])).active());
        let s = SmokeTest::from_args(args(&["app", "--minimized", "--smoke-test", "out/r.json"]));
        assert_eq!(
            s.report.lock().unwrap().as_deref(),
            Some(std::path::Path::new("out/r.json"))
        );
    }
}

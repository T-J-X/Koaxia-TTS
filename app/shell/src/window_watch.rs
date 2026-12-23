//! A word to the player when the window does not come up. A WebView2 Runtime that is installed but broken can keep the
//! app waiting for its window for ever, or give it one whose page never runs: then nothing is on the screen, and nothing
//! says why. (A runtime that is missing, or a window that fails with a reason, is `host::window_failed`'s.)

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use kafka_app_core::launch;
use tauri::{AppHandle, Manager, Runtime};

use crate::host::{self, HostState};

/// From the start of making a window to its page's first word (`ui_ready`): a few seconds on a slow PC.
const WAIT: Duration = Duration::from_secs(45);
/// One more look after that: a PC that slept through the wait gives the page no time of its own.
const ONCE_MORE: Duration = Duration::from_secs(5);

/// A window that is being made, until it is `over`: its page runs, it failed with a reason, or it went out of sight (a
/// hidden page is suspended, and says nothing).
#[derive(Default)]
struct Making {
    over: Mutex<bool>,
    changed: Condvar,
}

impl Making {
    fn is_over(&self) {
        *self.over.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.changed.notify_all();
    }

    /// Whether it was over within `wait`.
    fn over_within(&self, wait: Duration) -> bool {
        let over = self.over.lock().unwrap_or_else(PoisonError::into_inner);
        let waited = self.changed.wait_timeout_while(over, wait, |over| !*over);
        *waited.unwrap_or_else(PoisonError::into_inner).0
    }
}

static NOW: Mutex<Option<Arc<Making>>> = Mutex::new(None);

/// A window is being made: unless it is [`over`] in time, the player is told, once while the app runs. From a thread of its
/// own: making the window can hold up every other.
pub fn begun<R: Runtime>(app: &AppHandle<R>) {
    let making = Arc::new(Making::default());
    over(); // (of an earlier window, which this one takes the place of)
    *host::lock(&NOW) = Some(making.clone());
    let app = app.clone();
    let spawned = std::thread::Builder::new().name("window-watch".into()).spawn(move || {
        // (a test's own wait stands for both)
        let (wait, once_more) = host::window_wait().map_or((WAIT, ONCE_MORE), |wait| (wait, wait));
        if making.over_within(wait) || making.over_within(once_more) || app.state::<HostState>().life.ending() {
            return;
        }
        host::log("the window did not come up: the WebView2 Runtime is there and does not answer");
        static TOLD: AtomicBool = AtomicBool::new(false);
        if !TOLD.swap(true, Ordering::SeqCst) {
            host::warn_box(&launch::window_failed_text(true));
        }
    });
    if let Err(e) = spawned {
        host::log(&format!("the window is not watched: {e}"));
    }
}

/// The window being made is up, has failed with a reason, or is out of sight.
pub fn over() {
    if let Some(making) = host::lock(&NOW).take() {
        making.is_over();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_that_comes_up_in_time_is_no_news() {
        let making = Arc::new(Making::default());
        assert!(!making.over_within(Duration::from_millis(20)));
        let other = making.clone();
        let page = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            other.is_over();
        });
        assert!(making.over_within(Duration::from_secs(20)));
        page.join().unwrap();
        assert!(making.over_within(Duration::ZERO), "over stays over");
    }
}

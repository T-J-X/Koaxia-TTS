//! The window at rest (the owner's "lightweight"). Hidden to the tray or minimised, the window's WebView2 is
//! suspended at once. Left in the tray for [`RELEASE_AFTER`], the window is closed (and the tray menu's with
//! it), so no WebView2 process is left; it is made again the next time it is shown.
//!
//! [`Rest`] says which hide a release belongs to: each hide gives a [`Ticket`], and showing the window (or a
//! release) makes every earlier ticket stale, so a timer from an old hide never closes a window shown since.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How long the window stays in the tray before it is closed.
pub const RELEASE_AFTER: Duration = Duration::from_secs(5 * 60);

/// When a release is put off (the window is only minimised, or the tray menu is open), how soon it is tried
/// again.
pub const RETRY_AFTER: Duration = Duration::from_secs(60);

/// The lifecycle test's shorter wait (`test-hooks` builds only): whole seconds.
pub const TEST_RELEASE_ENV: &str = "KAFKA_APP_TEST_RELEASE_SECS";

/// The test's wait from [`TEST_RELEASE_ENV`], when it gives a whole number of seconds from 1 to 3600.
pub fn test_release_after(env: impl Fn(&str) -> Option<String>) -> Option<Duration> {
    let secs: u64 = env(TEST_RELEASE_ENV)?.trim().parse().ok()?;
    (1..=3600)
        .contains(&secs)
        .then(|| Duration::from_secs(secs))
}

/// One hide of the window, good until the window is shown again or released.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket(u64);

#[derive(Debug, Default)]
pub struct Rest {
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    generation: u64,
    hidden: bool,
}

impl Rest {
    pub const fn new() -> Self {
        Rest {
            state: Mutex::new(State {
                generation: 0,
                hidden: false,
            }),
        }
    }

    /// The window can no longer be seen. A ticket when it was seen until now (the caller starts the release
    /// timer); `None` when it was already hidden, whose timer still runs.
    pub fn hidden(&self) -> Option<Ticket> {
        let mut s = self.lock();
        if s.hidden {
            return None;
        }
        s.hidden = true;
        s.generation += 1;
        Some(Ticket(s.generation))
    }

    /// The window can be seen again: every ticket so far is stale.
    pub fn shown(&self) {
        let mut s = self.lock();
        s.hidden = false;
        s.generation += 1;
    }

    /// Whether the window is still hidden since the hide that gave `ticket`.
    pub fn due(&self, ticket: Ticket) -> bool {
        let s = self.lock();
        s.hidden && s.generation == ticket.0
    }

    /// The release itself: true (once) when `ticket` is still due; the ticket is then spent. The window stays
    /// hidden: the next show makes it again.
    pub fn take(&self, ticket: Ticket) -> bool {
        let mut s = self.lock();
        if s.hidden && s.generation == ticket.0 {
            s.generation += 1;
            true
        } else {
            false
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_left_hidden_is_released_once() {
        let rest = Rest::new();
        let t = rest.hidden().expect("the first hide gives a ticket");
        assert!(rest.due(t));
        assert!(rest.take(t), "still hidden: released");
        assert!(!rest.take(t), "only once");
        assert!(!rest.due(t));
    }

    #[test]
    fn showing_the_window_makes_the_old_hide_stale() {
        let rest = Rest::new();
        let t = rest.hidden().unwrap();
        rest.shown();
        assert!(!rest.due(t));
        assert!(!rest.take(t), "shown since: not released");
        let again = rest.hidden().expect("hidden again: a new ticket");
        assert_ne!(again, t);
        assert!(!rest.take(t), "the old timer still does nothing");
        assert!(rest.take(again));
    }

    #[test]
    fn a_second_hide_keeps_the_first_timer() {
        // Minimised, then hidden to the tray: the window was already out of sight, so the wait is not
        // started again.
        let rest = Rest::new();
        let t = rest.hidden().unwrap();
        assert_eq!(rest.hidden(), None);
        assert!(rest.due(t));
    }

    #[test]
    fn released_then_shown_then_hidden_starts_over() {
        let rest = Rest::new();
        let t = rest.hidden().unwrap();
        assert!(rest.take(t));
        // The window is made again and shown, then hidden.
        rest.shown();
        let t2 = rest.hidden().unwrap();
        assert!(rest.due(t2));
        assert!(rest.take(t2));
    }

    #[test]
    fn the_test_wait_is_whole_seconds_within_an_hour() {
        let env =
            |v: &'static str| move |name: &str| (name == TEST_RELEASE_ENV).then(|| v.to_string());
        assert_eq!(test_release_after(env("12")), Some(Duration::from_secs(12)));
        assert_eq!(
            test_release_after(env(" 3600 ")),
            Some(Duration::from_secs(3600))
        );
        for bad in ["0", "3601", "-5", "1.5", "soon", ""] {
            assert_eq!(test_release_after(env(bad)), None, "{bad:?}");
        }
        assert_eq!(test_release_after(|_| None), None);
    }
}

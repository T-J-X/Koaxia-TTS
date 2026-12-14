//! The window at rest (the owner's "lightweight"). Hidden to the tray or minimised, the window's WebView2 is
//! suspended at once. Left in the tray for [`RELEASE_AFTER`], the window is closed (and the tray menu's with
//! it), so no WebView2 process is left; it is made again the next time it is shown.
//!
//! [`Rest`] says when the window is due and which hide a release belongs to: showing the window (or a release)
//! makes every earlier [`Ticket`] stale, so a release from an old hide never closes a window shown since.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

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

/// What the rest thread does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Release the window now (the caller then calls [`Rest::take`] or [`Rest::put_off`]).
    Release(Ticket),
    /// Nothing before this long.
    Wait(Duration),
    /// Nothing until the window is hidden.
    Idle,
}

/// The window's rest: one thread waits on it ([`Rest::wait_due`]), so showing and hiding the window many
/// times never piles up timers.
#[derive(Debug, Default)]
pub struct Rest {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Debug, Default)]
struct State {
    generation: u64,
    hidden: bool,
    /// When the hidden window is released; `None` when it is seen, or a release is being made.
    due_at: Option<Instant>,
}

impl State {
    fn current(&self, ticket: Ticket) -> bool {
        self.hidden && self.generation == ticket.0
    }
}

impl Rest {
    pub const fn new() -> Self {
        Rest {
            state: Mutex::new(State {
                generation: 0,
                hidden: false,
                due_at: None,
            }),
            changed: Condvar::new(),
        }
    }

    /// The window can no longer be seen (at `now`): it is released `after` from now. False when it was
    /// already out of sight (minimised, then hidden to the tray), whose wait goes on.
    pub fn hidden(&self, now: Instant, after: Duration) -> bool {
        let mut s = self.lock();
        if s.hidden {
            return false;
        }
        s.hidden = true;
        s.generation += 1;
        s.due_at = Some(now + after);
        self.changed.notify_all();
        true
    }

    /// The window can be seen again: no release, and every ticket so far is stale.
    pub fn shown(&self) {
        let mut s = self.lock();
        s.hidden = false;
        s.generation += 1;
        s.due_at = None;
        self.changed.notify_all();
    }

    /// What to do at `now`. A release is handed out once: until it is taken or put off, nothing else is due.
    pub fn next(&self, now: Instant) -> Next {
        Self::next_locked(&mut self.lock(), now)
    }

    fn next_locked(s: &mut State, now: Instant) -> Next {
        match s.due_at {
            Some(at) if s.hidden && now >= at => {
                s.due_at = None;
                Next::Release(Ticket(s.generation))
            }
            Some(at) if s.hidden => Next::Wait(at - now),
            _ => Next::Idle,
        }
    }

    /// Blocks until a release is due, and hands it out (the rest thread's loop).
    pub fn wait_due(&self) -> Ticket {
        let mut s = self.lock();
        loop {
            s = match Self::next_locked(&mut s, Instant::now()) {
                Next::Release(ticket) => return ticket,
                Next::Wait(d) => {
                    self.changed
                        .wait_timeout(s, d)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                Next::Idle => self.changed.wait(s).unwrap_or_else(PoisonError::into_inner),
            };
        }
    }

    /// The release could not be made now (the window is only minimised, or the tray menu is open): it is
    /// tried again `after` from `now`, if the window is still hidden since that hide.
    pub fn put_off(&self, ticket: Ticket, now: Instant, after: Duration) {
        let mut s = self.lock();
        if s.current(ticket) {
            s.due_at = Some(now + after);
            self.changed.notify_all();
        }
    }

    /// The release itself: true (once) when the window is still hidden since the hide that gave `ticket`.
    /// The window stays out of sight: the next show makes it again.
    pub fn take(&self, ticket: Ticket) -> bool {
        let mut s = self.lock();
        if s.current(ticket) {
            s.generation += 1;
            s.due_at = None;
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
    use std::sync::Arc;
    use std::sync::mpsc;

    const AFTER: Duration = Duration::from_secs(300);

    fn release(next: Next) -> Ticket {
        match next {
            Next::Release(t) => t,
            other => panic!("expected a release, got {other:?}"),
        }
    }

    #[test]
    fn a_window_left_hidden_is_released_once_after_its_time() {
        let rest = Rest::new();
        let t0 = Instant::now();
        assert_eq!(rest.next(t0), Next::Idle, "seen: nothing to do");
        assert!(rest.hidden(t0, AFTER));
        assert_eq!(
            rest.next(t0 + Duration::from_secs(60)),
            Next::Wait(Duration::from_secs(240))
        );
        let t = release(rest.next(t0 + AFTER));
        assert_eq!(rest.next(t0 + AFTER * 2), Next::Idle, "handed out once");
        assert!(rest.take(t), "still hidden: released");
        assert!(!rest.take(t), "only once");
        assert_eq!(
            rest.next(t0 + AFTER * 3),
            Next::Idle,
            "released: nothing more until shown and hidden"
        );
    }

    #[test]
    fn showing_the_window_makes_the_old_hide_stale() {
        let rest = Rest::new();
        let t0 = Instant::now();
        rest.hidden(t0, AFTER);
        let t = release(rest.next(t0 + AFTER));
        // Shown between the hand-out and the release on the main thread.
        rest.shown();
        assert!(!rest.take(t), "shown since: not released");
        assert_eq!(rest.next(t0 + AFTER * 2), Next::Idle);
        assert!(
            rest.hidden(t0 + AFTER * 2, AFTER),
            "hidden again: a new wait"
        );
        assert!(!rest.take(t), "the old ticket still does nothing");
        let again = release(rest.next(t0 + AFTER * 3));
        assert_ne!(again, t);
        assert!(rest.take(again));
    }

    #[test]
    fn a_second_hide_keeps_the_first_wait() {
        // Minimised, then hidden to the tray: the window was already out of sight, so the wait goes on.
        let rest = Rest::new();
        let t0 = Instant::now();
        assert!(rest.hidden(t0, AFTER));
        assert!(!rest.hidden(t0 + Duration::from_secs(200), AFTER));
        assert!(matches!(rest.next(t0 + AFTER), Next::Release(_)));
    }

    #[test]
    fn a_put_off_release_comes_back_later() {
        let rest = Rest::new();
        let t0 = Instant::now();
        rest.hidden(t0, AFTER);
        let t = release(rest.next(t0 + AFTER));
        rest.put_off(t, t0 + AFTER, Duration::from_secs(60));
        assert_eq!(rest.next(t0 + AFTER), Next::Wait(Duration::from_secs(60)));
        let again = release(rest.next(t0 + AFTER + Duration::from_secs(60)));
        assert_eq!(again, t, "the same hide");
        assert!(rest.take(again));
        // Put off after a show: nothing comes back.
        rest.shown();
        rest.put_off(again, t0, Duration::ZERO);
        assert_eq!(rest.next(t0 + AFTER * 9), Next::Idle);
    }

    #[test]
    fn many_shows_and_hides_leave_one_wait() {
        let rest = Rest::new();
        let t0 = Instant::now();
        for i in 0..1000 {
            rest.hidden(t0 + Duration::from_millis(i), AFTER);
            rest.shown();
        }
        assert_eq!(
            rest.next(t0 + AFTER * 2),
            Next::Idle,
            "shown last: nothing due"
        );
        rest.hidden(t0 + Duration::from_secs(1), AFTER);
        assert_eq!(
            rest.next(t0 + AFTER),
            Next::Wait(Duration::from_secs(1)),
            "only the last hide counts"
        );
    }

    #[test]
    fn the_waiting_thread_wakes_for_a_hide_and_not_for_a_show() {
        let rest = Arc::new(Rest::new());
        let (tx, rx) = mpsc::channel();
        let waiter = Arc::clone(&rest);
        std::thread::spawn(move || {
            let _ = tx.send(waiter.wait_due());
        });
        // Hidden, then shown before its time: nothing is handed out.
        rest.hidden(Instant::now(), Duration::from_millis(100));
        rest.shown();
        assert!(
            rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "shown in time: no release"
        );
        // Hidden and left: handed out after its time.
        let hidden_at = Instant::now();
        rest.hidden(hidden_at, Duration::from_millis(50));
        let t = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("released after its time");
        assert!(hidden_at.elapsed() >= Duration::from_millis(50));
        assert!(rest.take(t));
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

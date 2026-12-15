//! When to start the server again: pure policy with the clock passed in. A port of `Update-TrayState` in
//! `install/helper-ui.ps1`.
//!
//! While the app runs, a server down for 20 s and not started in the last 5 minutes is started again: a
//! server takes a while to listen, and one that will not start is not started over and over.

use std::time::{Duration, Instant};

/// How long the server must be down before the app starts it again.
pub const DOWN_FOR: Duration = Duration::from_secs(20);
/// The app does not start the server again within this long of the last start.
pub const NOT_STARTED_WITHIN: Duration = Duration::from_secs(5 * 60);

/// What the app knows about the server it keeps running.
#[derive(Debug, Clone, Default)]
pub struct Supervision {
    /// When the app last started (or restarted) the server; `None`: never (`[DateTime]::MinValue`).
    started_at: Option<Instant>,
    /// Since when the server has been down; `None` while it answers.
    down_since: Option<Instant>,
}

impl Supervision {
    pub fn new() -> Self {
        Self::default()
    }

    /// The app started the server (`Start-AppServer`, or Restart): the 5 minutes start again, and so does
    /// the 20 s.
    pub fn started(&mut self, now: Instant) {
        self.started_at = Some(now);
        self.down_since = None;
    }

    /// Whether the app started the server less than `within` ago (a start from Restart that the poll did not
    /// see yet).
    pub fn started_within(&self, now: Instant, within: Duration) -> bool {
        self.started_at
            .is_some_and(|at| now.saturating_duration_since(at) < within)
    }

    /// Whether the app started the server at or after `at` (a Restart that waited for another one: that one's
    /// start answers both).
    pub fn started_since(&self, at: Instant) -> bool {
        self.started_at.is_some_and(|started| started >= at)
    }

    /// One health poll: `up` says whether the server answered. True when the app should start it now; the
    /// caller then calls [`Supervision::started`].
    pub fn observe(&mut self, now: Instant, up: bool) -> bool {
        if up {
            self.down_since = None;
            return false;
        }
        let since = *self.down_since.get_or_insert(now);
        let down_long_enough = now.saturating_duration_since(since) >= DOWN_FOR;
        let not_started_lately = self
            .started_at
            .is_none_or(|at| now.saturating_duration_since(at) >= NOT_STARTED_WITHIN);
        down_long_enough && not_started_lately
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_after_an_ask_answers_it() {
        let t0 = Instant::now();
        let mut s = Supervision::new();
        assert!(!s.started_since(t0), "never started");
        s.started(t0);
        assert!(s.started_since(t0), "started at the moment it was asked");
        let asked = t0 + Duration::from_secs(1);
        assert!(
            !s.started_since(asked),
            "started before the ask: not its answer"
        );
        s.started(asked + Duration::from_millis(500));
        assert!(s.started_since(asked), "started while the ask waited");
    }

    const S: Duration = Duration::from_secs(1);

    #[test]
    fn down_20_s_and_never_started_starts_it() {
        let t0 = Instant::now();
        let mut s = Supervision::new();
        assert!(!s.observe(t0, false));
        assert!(!s.observe(t0 + 19 * S, false));
        assert!(s.observe(t0 + 20 * S, false));
    }

    #[test]
    fn an_answer_resets_the_20_s() {
        let t0 = Instant::now();
        let mut s = Supervision::new();
        assert!(!s.observe(t0, false));
        assert!(!s.observe(t0 + 15 * S, true));
        assert!(!s.observe(t0 + 16 * S, false));
        assert!(!s.observe(t0 + 35 * S, false));
        assert!(s.observe(t0 + 36 * S, false));
    }

    #[test]
    fn not_started_again_within_5_minutes() {
        let t0 = Instant::now();
        let mut s = Supervision::new();
        s.started(t0);
        // Down from the start: 20 s pass, but the start was less than 5 minutes ago.
        assert!(!s.observe(t0 + S, false));
        assert!(!s.observe(t0 + 60 * S, false));
        assert!(!s.observe(t0 + 299 * S, false));
        assert!(s.observe(t0 + 300 * S, false));
        // Started again: the 5 minutes count from now.
        s.started(t0 + 300 * S);
        assert!(!s.observe(t0 + 330 * S, false));
        assert!(!s.observe(t0 + 599 * S, false));
        assert!(s.observe(t0 + 600 * S, false));
    }

    #[test]
    fn starting_resets_the_down_time() {
        let t0 = Instant::now();
        let mut s = Supervision::new();
        assert!(!s.observe(t0, false));
        s.started(t0 + 10 * 60 * S - 5 * 60 * S); // started 5 minutes before the check below
        // Down since the start only (not since t0): 20 s have not passed on the new count.
        assert!(!s.observe(t0 + 10 * 60 * S - 5 * 60 * S + 10 * S, false));
        assert!(!s.observe(t0 + 10 * 60 * S - 5 * 60 * S + 29 * S, false));
    }

    #[test]
    fn a_clock_that_goes_back_does_not_start_it() {
        let t0 = Instant::now() + 600 * S;
        let mut s = Supervision::new();
        assert!(!s.observe(t0, false));
        assert!(!s.observe(t0 - 60 * S, false));
    }

    #[test]
    fn a_start_just_made_is_seen() {
        let t0 = Instant::now();
        let mut s = Supervision::new();
        assert!(!s.started_within(t0, 10 * S));
        s.started(t0);
        assert!(s.started_within(t0 + 9 * S, 10 * S));
        assert!(!s.started_within(t0 + 10 * S, 10 * S));
    }
}

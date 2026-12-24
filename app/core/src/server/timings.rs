//! The supervisor's times (supervisor.py's constants). Tests shorten some of them, as the Python tests
//! monkeypatch them: only a build with the `test-hooks` feature reads `KAFKA_TTS_TEST_TIMINGS`
//! (`poll=0.2,restart_again=0.5,...`, seconds).

use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Timings {
    /// How often the worker's /health is read (also how soon a ready worker takes lines).
    pub poll: Duration,
    /// A worker that is alive but has not answered /health for this long is stuck: it is ended.
    pub unanswered: Duration,
    /// A worker that stops within this time of starting, never ready, died at once: it is started again after
    /// `restart_first`, doubling up to `restart_max`. One that ran longer, after `restart_again`.
    pub died_at_once: Duration,
    pub restart_first: Duration,
    pub restart_max: Duration,
    pub restart_again: Duration,
    /// Without audio from the worker by this time Piper says the line (the bridge gives up at 6 s).
    pub first_audio: Duration,
    /// Once audio flows, a gap this long ends the line (the bridge waits 10 s).
    pub stall: Duration,
    /// After this many slow lines in a row the worker is stuck: it is ended.
    pub slow_lines_to_restart: u32,
    /// How often a line waiting on the worker looks whether the bridge hung up.
    pub look: Duration,
    /// An idle worker is not parked within this long of a line: that line has set it loading again.
    pub line_wakes: Duration,
    /// The voice worker's own, from here on. How long after a failed load it ends, so that /health says why for a moment.
    pub exit_after_failure: Duration,
    /// How often it looks whether the server that started it is still there (on Windows it is told).
    pub parent_look: Duration,
    /// How long it waits before a load after one that did not end well, doubling up to `retry_max`.
    pub retry_first: Duration,
    pub retry_max: Duration,
    /// How often its watch looks at the two limits below and at the time to rest.
    pub watch: Duration,
    /// A load that takes longer has hung (`LOAD_DEADLINE_S`).
    pub load_limit: Duration,
    /// A voice that still says a line this long after nobody wants it has hung: it should stop at its next token.
    pub unwanted_limit: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        let s = Duration::from_secs_f64;
        Timings {
            poll: s(1.0),
            unanswered: s(90.0),
            died_at_once: s(60.0),
            restart_first: s(10.0),
            restart_max: s(600.0),
            restart_again: s(2.0),
            first_audio: s(4.8),
            stall: s(10.0),
            slow_lines_to_restart: 3,
            look: s(0.25),
            line_wakes: s(30.0),
            exit_after_failure: s(15.0),
            parent_look: s(2.0),
            retry_first: s(120.0),
            retry_max: s(1800.0),
            watch: s(15.0),
            load_limit: s(1200.0),
            unwanted_limit: s(30.0),
        }
    }
}

pub const TEST_TIMINGS_ENV: &str = "KAFKA_TTS_TEST_TIMINGS";

impl Timings {
    /// The defaults, with a test's changes when this build reads them.
    pub fn from_env() -> Timings {
        let t = Timings::default();
        #[cfg(feature = "test-hooks")]
        if let Ok(spec) = std::env::var(TEST_TIMINGS_ENV) {
            return t.with(&spec);
        }
        t
    }

    /// `name=seconds` pairs, comma separated; unknown names and bad numbers are ignored.
    pub fn with(mut self, spec: &str) -> Timings {
        for pair in spec.split(',') {
            let Some((name, value)) = pair.split_once('=') else {
                continue;
            };
            let Ok(secs) = value.trim().parse::<f64>() else {
                continue;
            };
            if !(secs.is_finite() && secs >= 0.0) {
                continue;
            }
            let d = Duration::from_secs_f64(secs);
            match name.trim() {
                "poll" => self.poll = d,
                "unanswered" => self.unanswered = d,
                "died_at_once" => self.died_at_once = d,
                "restart_first" => self.restart_first = d,
                "restart_max" => self.restart_max = d,
                "restart_again" => self.restart_again = d,
                "first_audio" => self.first_audio = d,
                "stall" => self.stall = d,
                "slow_lines_to_restart" => self.slow_lines_to_restart = secs as u32,
                "look" => self.look = d,
                "line_wakes" => self.line_wakes = d,
                "exit_after_failure" => self.exit_after_failure = d,
                "parent_look" => self.parent_look = d,
                "retry_first" => self.retry_first = d,
                "retry_max" => self.retry_max = d,
                "watch" => self.watch = d,
                "load_limit" => self.load_limit = d,
                "unwanted_limit" => self.unwanted_limit = d,
                _ => {}
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_can_shorten_them() {
        let t = Timings::default().with("poll=0.2, restart_again=0.5,restart_first=x,bogus=1,stall=-1");
        assert_eq!(t.poll, Duration::from_millis(200));
        assert_eq!(t.restart_again, Duration::from_millis(500));
        assert_eq!(t.restart_first, Duration::from_secs(10));
        assert_eq!(t.stall, Duration::from_secs(10));
    }
}

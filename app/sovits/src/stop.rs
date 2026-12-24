//! Ending a line early: the game hung up, the backup voice took the line over, or its time is up.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::{Error, Result};

/// Told once, from any thread, it ends the line that was given it within one token: [`Error::Stopped`]. The engine is
/// ready for the next line at once. A copy is the same stop.
#[derive(Debug, Clone, Default)]
pub struct Stop {
    told: Arc<AtomicBool>,
    at: Option<Instant>,
}

impl Stop {
    /// One that nobody has told yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// One that also stops by itself at `at`.
    pub fn at(at: Instant) -> Self {
        Stop {
            at: Some(at),
            ..Self::default()
        }
    }

    /// One that is told through `flag`, which somebody else holds.
    pub fn watching(flag: Arc<AtomicBool>) -> Self {
        Stop { told: flag, at: None }
    }

    /// Stops the line.
    pub fn stop(&self) {
        self.told.store(true, Ordering::Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.told.load(Ordering::Relaxed) || self.at.is_some_and(|at| Instant::now() >= at)
    }

    /// [`Error::Stopped`] once told, for the places where a line can end.
    pub(crate) fn check(&self) -> Result<()> {
        if self.is_stopped() { Err(Error::Stopped) } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn it_is_told_from_anywhere_or_by_the_clock() {
        let stop = Stop::new();
        assert!(!stop.is_stopped() && stop.check().is_ok());
        let copy = stop.clone();
        std::thread::spawn(move || copy.stop()).join().unwrap();
        assert!(stop.is_stopped() && matches!(stop.check(), Err(Error::Stopped)));
        assert!(Stop::at(Instant::now()).is_stopped());
        let flag = Arc::new(AtomicBool::new(false));
        let stop = Stop::watching(flag.clone());
        assert!(!stop.is_stopped());
        flag.store(true, Ordering::SeqCst);
        assert!(stop.is_stopped());
        assert!(!Stop::at(Instant::now() + Duration::from_secs(60)).is_stopped());
    }
}

//! Something the host keeps for the page until the page is up: the tray's Check for updates after a
//! `--minimized` start, which makes the window, and so the page, only then. Asked for before the page is up,
//! it waits and is delivered when the page says it is up (`ui_ready`); asked for after, it is delivered at
//! once. Each ask is delivered exactly once, whichever side comes first.

use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Default)]
pub struct Mailbox {
    page_up: AtomicBool,
    waiting: AtomicBool,
}

impl Mailbox {
    pub const fn new() -> Self {
        Mailbox {
            page_up: AtomicBool::new(false),
            waiting: AtomicBool::new(false),
        }
    }

    /// It is asked for. True when the caller delivers it now (the page is up); otherwise it waits.
    pub fn ask(&self) -> bool {
        self.waiting.store(true, Ordering::SeqCst);
        self.page_up.load(Ordering::SeqCst) && self.take()
    }

    /// The page is up. True when one was waiting: the caller delivers it now.
    pub fn page_up(&self) -> bool {
        self.page_up.store(true, Ordering::SeqCst);
        self.take()
    }

    /// The page is gone (its window was closed): what is asked for from now on waits for the next page.
    pub fn page_gone(&self) {
        self.page_up.store(false, Ordering::SeqCst);
    }

    fn take(&self) -> bool {
        self.waiting.swap(false, Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn asked_before_the_page_is_up_it_waits() {
        let m = Mailbox::new();
        assert!(!m.ask(), "no page yet: it waits");
        assert!(m.page_up(), "the page is up: delivered now");
        assert!(!m.page_up(), "and only once");
    }

    #[test]
    fn asked_after_the_page_is_up_it_goes_at_once() {
        let m = Mailbox::new();
        assert!(!m.page_up(), "nothing waiting");
        assert!(m.ask());
        assert!(m.ask(), "every ask after is delivered too");
        assert!(!m.page_up());
    }

    #[test]
    fn a_closed_page_makes_asks_wait_again() {
        let m = Mailbox::new();
        m.page_up();
        m.page_gone();
        assert!(!m.ask());
        assert!(m.page_up());
    }

    #[test]
    fn racing_sides_deliver_exactly_once() {
        for _ in 0..2000 {
            let m = Arc::new(Mailbox::new());
            let (a, b) = (Arc::clone(&m), Arc::clone(&m));
            let asker = std::thread::spawn(move || a.ask());
            let page = std::thread::spawn(move || b.page_up());
            let delivered = u32::from(asker.join().unwrap()) + u32::from(page.join().unwrap());
            assert_eq!(
                delivered, 1,
                "one ask, one delivery, whichever side came first"
            );
        }
    }
}

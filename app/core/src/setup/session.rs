//! What the installer's window shows from the moment Install is pressed: Windows' question, the wait for World of
//! Warcraft, the steps, and how it ended.
//!
//! The words are here, plain and short, and never an exit code. The page (`app/ui/js/installer.js`) puts them on the
//! screen as text.

use std::path::Path;

use serde::Serialize;

use super::progress::{Follower, Reading, State, Step};
use crate::install::options::{EXIT_BUSY, EXIT_CANCELLED, EXIT_FAILED, EXIT_FULL_KIT, EXIT_NO_FOLDER, EXIT_OK};

/// An installer that somebody else started has this long to say something.
const FIRST_WORD_MS: u64 = 60_000;

const UNCHANGED: &str = "Nothing was changed.";
/// In its place when an earlier try in this window stopped half way.
const UNFINISHED: &str = "The earlier try stopped half way: press Try again to finish it.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    /// Windows asks whether the installer may run.
    Permission,
    /// The player said No.
    Declined,
    /// World of Warcraft runs.
    Game,
    Installing,
    Stopped,
    Cancelled,
    Done,
}

/// The bar and its markers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Bar {
    pub percent: f64,
    /// 1 to 7: the marker that is lit.
    pub step: u8,
    pub doing: &'static str,
    /// The seconds in a step that takes long, so that it does not look stuck.
    pub seconds: Option<u64>,
}

/// One moment, as the page shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct View {
    pub screen: Screen,
    pub title: &'static str,
    /// What to do, or why it stopped.
    pub line: String,
    /// A second, quieter line.
    pub more: &'static str,
    pub bar: Option<Bar>,
    /// Amber lines of an install that worked.
    pub notes: Vec<&'static str>,
    pub can_cancel: bool,
    pub can_retry: bool,
    /// The installer has written its log.
    pub has_log: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    Asking,
    Declined,
    /// Windows could not start it: why.
    NotStarted(String),
    Runs,
    /// It has ended, with this exit code when that is known.
    Gone(Option<i32>),
}

/// One install, as the window follows it. Times are milliseconds since 1970.
#[derive(Debug, Clone)]
pub struct Session {
    phase: Phase,
    follower: Follower,
    began_ms: u64,
    cancelling: bool,
    /// Its cancel event is not this window's to set.
    deaf: bool,
    /// An earlier try changed this PC and did not finish.
    unfinished: bool,
    /// An earlier try closed the app and left it to this window to open again.
    owes_app: bool,
}

impl Session {
    /// The window starts the installer: Windows asks first.
    pub fn asking(run: &str, now_ms: u64) -> Session {
        Session {
            phase: Phase::Asking,
            follower: Follower::new(run),
            began_ms: now_ms,
            cancelling: false,
            deaf: false,
            unfinished: false,
            owes_app: false,
        }
    }

    /// Try again, after `earlier`.
    pub fn again(run: &str, now_ms: u64, earlier: &Session) -> Session {
        let changed = earlier.follower.last().is_some_and(|r| r.changed);
        Session {
            unfinished: earlier.unfinished || changed,
            owes_app: earlier.reopens(),
            ..Session::asking(run, now_ms)
        }
    }

    /// The updater has started it, or does so now.
    pub fn watching(run: &str, now_ms: u64) -> Session {
        Session {
            phase: Phase::Runs,
            ..Session::asking(run, now_ms)
        }
    }

    pub fn run(&self) -> &str {
        self.follower.run()
    }

    /// What came of Windows' question: Yes, No, or why it could not be asked.
    pub fn answered(&mut self, yes: Result<bool, String>) {
        if self.phase == Phase::Asking {
            self.phase = match yes {
                Ok(true) => Phase::Runs,
                Ok(false) => Phase::Declined,
                Err(why) => Phase::NotStarted(why),
            };
        }
    }

    /// Reads where the installer is.
    pub fn read(&mut self, file: &Path) {
        if matches!(self.phase, Phase::Runs | Phase::Gone(_)) {
            self.follower.read(file);
        }
    }

    /// The installer's process has ended (after its last word was read).
    pub fn gone(&mut self, code: Option<i32>) {
        if self.phase == Phase::Runs {
            self.phase = Phase::Gone(code);
        }
    }

    /// An installer the window did not start is not there: it has ended, or, before its first word, may still come.
    pub fn not_there(&mut self, now_ms: u64) {
        if self.follower.last().is_some() || now_ms.saturating_sub(self.began_ms) >= FIRST_WORD_MS {
            self.gone(None);
        }
    }

    /// The player pressed Cancel.
    pub fn cancel(&mut self) {
        self.cancelling = true;
    }

    /// The installer cannot be told: Windows does not let this window.
    pub fn cannot_cancel(&mut self) {
        self.deaf = true;
    }

    /// The installer is still to be told (its event is there once it has said its first word).
    pub fn wants_cancel(&self) -> bool {
        self.cancelling && !self.deaf && !self.is_over()
    }

    /// The app was open when an install of this window closed it, and the installer left it to the window to open again
    /// (`Report::reopen`). A try after that one finds the app closed, so what the earlier one owed still counts.
    pub fn reopens(&self) -> bool {
        self.owes_app || self.follower.last().is_some_and(|r| r.reopen)
    }

    /// Nothing more comes of it.
    pub fn is_over(&self) -> bool {
        self.ended().is_some() || matches!(self.phase, Phase::Declined | Phase::NotStarted(_) | Phase::Gone(_))
    }

    fn ended(&self) -> Option<&Reading> {
        self.follower.last().filter(|r| r.state.is_end())
    }

    /// How it ended, for whoever started the window (get-kafka.ps1 reads the same codes from the installer).
    pub fn exit_code(&self) -> i32 {
        let code = match (self.ended(), &self.phase) {
            (Some(end), _) => match end.state {
                State::Done => EXIT_OK,
                State::Cancelled => EXIT_CANCELLED,
                _ if end.full_kit => EXIT_FULL_KIT,
                _ => EXIT_FAILED,
            },
            (None, Phase::Declined) => EXIT_CANCELLED,
            (None, Phase::Gone(Some(code))) => *code,
            _ => EXIT_FAILED,
        };
        // (cancelled is for a PC that is as it was)
        if code == EXIT_CANCELLED && self.unfinished {
            EXIT_FAILED
        } else {
            code
        }
    }

    pub fn view(&mut self, now_ms: u64) -> View {
        self.view_for(now_ms, false)
    }

    /// Both installers report the same numbered steps and exit codes. Only the words and timing differ.
    pub fn view_for(&mut self, now_ms: u64, native: bool) -> View {
        let mut view = self.this_try(now_ms, native);
        if self.unfinished {
            if view.more == UNCHANGED {
                view.more = UNFINISHED;
            }
            if view.line == UNCHANGED {
                view.line = UNFINISHED.into();
            }
            if view.screen == Screen::Declined {
                view.line = format!("Windows did not give permission. {UNFINISHED}");
            }
        }
        view
    }

    /// The view, as if there had been no earlier try.
    fn this_try(&mut self, now_ms: u64, native: bool) -> View {
        let cancelling = self.cancelling;
        // (`heard`: the installer would hear it)
        let cancel_words = |heard: bool| match (cancelling, heard) {
            (true, true) => "Cancelling...",
            (true, false) => "Setup cannot cancel this install. It goes on.",
            (false, _) => "",
        };
        let bar = if native {
            self.follower.last().map(|r| native_bar(r, now_ms))
        } else {
            let percent = self.follower.percent(now_ms);
            self.follower.last().map(|r| bar(r, percent, now_ms))
        };
        let last = self.follower.last();
        let plain = |screen, title, line: &str| View {
            screen,
            title,
            line: line.to_string(),
            more: "",
            bar: None,
            notes: Vec::new(),
            can_cancel: false,
            can_retry: false,
            has_log: false,
        };
        if let Some(r) = last
            && (r.state.is_end() || self.phase == Phase::Runs)
        {
            return View {
                bar: (!matches!(r.state, State::Game | State::Done | State::Cancelled))
                    .then_some(bar)
                    .flatten(),
                has_log: true,
                ..match r.state {
                    State::Game => View {
                        more: "The install goes on by itself when the game has closed.",
                        can_cancel: r.can_cancel() && !self.deaf && !self.cancelling,
                        ..plain(
                            Screen::Game,
                            "World of Warcraft is running",
                            "Close World of Warcraft to carry on.",
                        )
                    },
                    State::Working => View {
                        can_cancel: r.can_cancel() && !self.deaf && !self.cancelling,
                        more: if !r.changed && self.cancelling {
                            cancel_words(r.can_cancel() && !self.deaf)
                        } else if native && r.step == Step::Test {
                            "If no speakers are available, Windows can check speech silently."
                        } else if r.step == Step::Test {
                            "This takes 1 to 8 minutes the first time. Then she speaks: turn your speakers up."
                        } else {
                            ""
                        },
                        ..plain(Screen::Installing, "Installing Koaxia TTS", "")
                    },
                    State::Cancelled => cancelled(&plain),
                    State::Stopped if r.full_kit => full_kit(&plain, native),
                    State::Stopped => View {
                        more: if r.changed {
                            "Try again carries on with the same choices."
                        } else {
                            UNCHANGED
                        },
                        can_retry: true,
                        ..plain(
                            Screen::Stopped,
                            if native {
                                r.step.native_failed()
                            } else {
                                r.step.failed()
                            },
                            r.why
                                .as_deref()
                                .unwrap_or("The installer did not say why. Its log may."),
                        )
                    },
                    State::Done => View {
                        notes: r.notes.iter().map(|n| n.text()).collect(),
                        ..done(&plain, native)
                    },
                }
            };
        }
        match &self.phase {
            Phase::Asking => plain(
                Screen::Permission,
                "Windows is asking for permission",
                "Click Yes to install.",
            ),
            Phase::Declined => View {
                can_retry: true,
                ..plain(
                    Screen::Declined,
                    "Koaxia TTS was not installed",
                    "Windows did not give permission, so nothing was changed.",
                )
            },
            Phase::NotStarted(why) => View {
                more: UNCHANGED,
                can_retry: true,
                ..plain(Screen::Stopped, "The installer could not start", why)
            },
            // It has not said its first word yet
            Phase::Runs => View {
                bar: Some(Bar {
                    percent: 0.0,
                    step: Step::Check.number(),
                    doing: if native {
                        Step::Check.native_doing()
                    } else {
                        Step::Check.doing(false)
                    },
                    seconds: None,
                }),
                can_cancel: !self.cancelling,
                more: cancel_words(!self.deaf),
                ..plain(Screen::Installing, "Installing Koaxia TTS", "")
            },
            Phase::Gone(Some(EXIT_OK)) => done(&plain, native),
            Phase::Gone(Some(EXIT_CANCELLED)) => cancelled(&plain),
            Phase::Gone(Some(EXIT_FULL_KIT)) => full_kit(&plain, native),
            // Another installer holds the PC: this one did not begin
            Phase::Gone(Some(EXIT_BUSY)) => View {
                more: UNCHANGED,
                can_retry: true,
                ..plain(
                    Screen::Stopped,
                    "Another install is running",
                    "Let that one finish, then press Try again.",
                )
            },
            // Before its first word, which had nowhere to go
            Phase::Gone(Some(EXIT_NO_FOLDER)) => View {
                more: UNCHANGED,
                can_retry: true,
                ..plain(
                    Screen::Stopped,
                    "The installer has no safe folder",
                    r"Restart the PC, delete the folder KafkaTTS in C:\ProgramData, then press Try again.",
                )
            },
            // Nobody told how it ended: an installer this window did not start, whose last word never came
            Phase::Gone(None) => View {
                bar,
                can_retry: true,
                has_log: last.is_some(),
                ..plain(
                    Screen::Stopped,
                    "The install has ended",
                    "Setup could not see how it went. If Koaxia TTS opens, it worked. If not, press Try again.",
                )
            },
            Phase::Gone(_) => View {
                bar,
                can_retry: true,
                has_log: last.is_some(),
                ..plain(
                    Screen::Stopped,
                    "The install stopped",
                    "The installer ended without saying why. Press Try again.",
                )
            },
        }
    }
}

fn bar(r: &Reading, percent: f64, now_ms: u64) -> Bar {
    let long = matches!(r.step, Step::Test) || (r.step == Step::Python && !r.fast);
    Bar {
        percent: (percent * 10.0).round() / 10.0,
        step: r.step.number(),
        doing: r.step.doing(r.fast),
        seconds: long.then(|| r.seconds(now_ms) as u64),
    }
}

/// Count completed stages and show elapsed time. Alpha's download and model timings do not apply.
fn native_bar(r: &Reading, now_ms: u64) -> Bar {
    Bar {
        percent: 100.0 * f64::from(r.step.number() - 1) / Step::ALL.len() as f64,
        step: r.step.number(),
        doing: r.step.native_doing(),
        seconds: Some(r.seconds(now_ms) as u64),
    }
}

type Plain<'a> = &'a dyn Fn(Screen, &'static str, &str) -> View;

fn done(plain: Plain<'_>, native: bool) -> View {
    plain(
        Screen::Done,
        "Koaxia TTS is installed",
        if native {
            "Open Test Kafka Voice on the desktop. In World of Warcraft, type /sp and pick Spoken Players Kafka."
        } else {
            "Start World of Warcraft, type /sp and pick Spoken Players Kafka."
        },
    )
}

fn cancelled(plain: Plain<'_>) -> View {
    View {
        can_retry: true,
        ..plain(Screen::Cancelled, "Install cancelled", UNCHANGED)
    }
}

/// Trying again would end the same way: whoever got this kit gets the full one.
fn full_kit(plain: Plain<'_>, native: bool) -> View {
    View {
        more: UNCHANGED,
        ..plain(
            Screen::Stopped,
            "This PC needs the full download",
            if native {
                "Download and extract the full Beta kit, then run Install.cmd."
            } else {
                "This small update can't keep the Python that is on this PC. Open Koaxia TTS and press Download update."
            },
        )
    }
}

/// Whether an install that worked needs no reading: the window makes way for the app.
pub fn nothing_to_read(view: &View) -> bool {
    view.screen == Screen::Done && view.notes.is_empty()
}

/// What the window does when the install is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// It goes. `open_app`: the app first, in front, where this window was.
    Leave { open_app: bool },
    /// The player had closed it, and there is something to read: it shows again.
    ComeBack,
    /// It stays as it is, until the player closes it.
    Stay,
}

/// The end of an install, so that one window is in front and not two: the app's when there is nothing to read, else
/// this one. `code`: how it ended ([`Session::exit_code`]). `update`: the app started this window for its own update.
/// `closed`: the player closed the window while it installed. `reopen`: the app is this window's to open again
/// ([`Session::reopens`]).
pub fn at_the_end(view: &View, code: i32, update: bool, closed: bool, reopen: bool) -> End {
    // get-kafka.ps1 downloads the full kit next, and opens that one's window (nothing was changed, the app still runs)
    if code == EXIT_FULL_KIT && !update {
        return End::Leave { open_app: false };
    }
    let to_read = view.screen == Screen::Stopped || !view.notes.is_empty();
    if nothing_to_read(view) && (update || reopen) {
        End::Leave { open_app: reopen }
    } else if closed && to_read {
        End::ComeBack
    } else if closed {
        End::Leave { open_app: reopen }
    } else {
        End::Stay
    }
}

#[cfg(test)]
mod tests {
    use super::super::progress::{Note, Report, write};
    use super::*;

    const RUN: &str = "abc12345";
    const T0: u64 = 1_700_000_000_000;

    /// A session that has read `report` from a real file.
    fn after(report: &Report, name: &str) -> Session {
        let dir = std::env::temp_dir().join(format!("koaxia-session-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("p.json");
        write(&file, report, T0).unwrap();
        let mut s = Session::watching(RUN, T0);
        s.read(&file);
        let _ = std::fs::remove_dir_all(&dir);
        s
    }

    #[test]
    fn native_steps_use_the_same_progress_and_recovery_without_alpha_timings() {
        for fast in [false, true] {
            let mut report = Report::new(RUN, fast, T0);
            for (step, words) in Step::ALL.into_iter().zip([
                "disk space",
                "Copying",
                "runtime",
                "Scheduling",
                "Registering",
                "Checking",
                "speech",
            ]) {
                report.step(step, T0);
                let mut s = after(&report, "native-work");
                let v = s.view_for(T0 + 15_000, true);
                let b = v.bar.unwrap();
                assert_eq!(b.step, step.number());
                assert!(b.doing.contains(words), "{b:?}");
                assert_eq!(b.seconds, Some(15));
                assert!(!v.more.contains("minutes"));
                assert_eq!(b.percent, s.view_for(T0 + 600_000, true).bar.unwrap().percent);
                let mut stopped = Report::new(RUN, fast, T0);
                stopped.step(step, T0);
                stopped.stopped("Check the log.", false);
                let mut s = after(&stopped, "native-stop");
                let v = s.view_for(T0, true);
                assert!(!v.title.contains("Python"));
                assert_eq!(v.line, "Check the log.");
                assert!(v.can_retry && v.has_log);
            }
        }
    }

    #[test]
    fn native_full_kit_and_done_keep_the_updater_exit_codes() {
        let mut report = Report::new(RUN, true, T0);
        report.stopped("", true);
        let mut from_file = after(&report, "native-full");
        let mut from_exit = Session::watching(RUN, T0);
        from_exit.gone(Some(EXIT_FULL_KIT));
        for s in [&mut from_file, &mut from_exit] {
            let v = s.view_for(T0, true);
            assert!(v.line.contains("full Beta kit") && !v.can_retry);
            assert_eq!(s.exit_code(), EXIT_FULL_KIT);
        }
        let mut done = Session::watching(RUN, T0);
        done.gone(Some(EXIT_OK));
        let v = done.view_for(T0, true);
        assert!(v.line.contains("Test Kafka Voice") && v.line.contains("/sp"));
        assert!(nothing_to_read(&v));
    }

    #[test]
    fn windows_asks_first() {
        let mut s = Session::asking(RUN, T0);
        assert_eq!(s.view(T0).screen, Screen::Permission);
        assert!(!s.is_over());
        s.answered(Ok(false));
        let v = s.view(T0);
        assert_eq!((v.screen, v.can_retry), (Screen::Declined, true));
        assert_eq!(v.line, "Windows did not give permission, so nothing was changed.");
        assert!(s.is_over());
        assert_eq!(s.exit_code(), EXIT_CANCELLED);
        // An answer that comes late changes nothing
        s.answered(Ok(true));
        assert_eq!(s.view(T0).screen, Screen::Declined);

        let mut s = Session::asking(RUN, T0);
        s.answered(Err("Windows says why".into()));
        let v = s.view(T0);
        assert_eq!((v.screen, v.line.as_str()), (Screen::Stopped, "Windows says why"));
    }

    #[test]
    fn it_installs_and_can_be_cancelled_until_something_changes() {
        let mut s = Session::asking(RUN, T0);
        s.answered(Ok(true));
        let v = s.view(T0);
        assert_eq!((v.screen, v.can_cancel, v.has_log), (Screen::Installing, true, false));
        assert_eq!(v.bar.unwrap().step, 1);

        let mut r = Report::new(RUN, false, T0);
        let mut s = after(&r, "early");
        assert!(s.view(T0).can_cancel);
        s.cancel();
        let v = s.view(T0);
        assert_eq!((v.can_cancel, v.more), (false, "Cancelling..."));
        // Cancel came too late: it carries on, and says nothing of cancelling
        r.changes();
        r.step(Step::Python, T0);
        let mut s = after(&r, "late");
        s.cancel();
        let v = s.view(T0 + 65_000);
        assert_eq!((v.screen, v.can_cancel, v.more), (Screen::Installing, false, ""));
        let bar = v.bar.unwrap();
        assert_eq!(
            (bar.step, bar.doing, bar.seconds),
            (3, "Python: installing packages", Some(65))
        );
        // A fast update keeps the environment that is there
        let mut r = Report::new(RUN, true, T0);
        r.step(Step::Python, T0);
        let bar = after(&r, "fast").view(T0 + 65_000).bar.unwrap();
        assert_eq!((bar.doing, bar.seconds), ("Python: already installed", None));
    }

    #[test]
    fn an_installer_that_cannot_hear_a_cancel_offers_none() {
        let mut r = Report::new(RUN, false, T0);
        r.cannot_cancel();
        let mut s = after(&r, "deaf");
        assert!(!s.view(T0).can_cancel);
        // Pressed before its first word: the window does not promise what will not happen
        s.cancel();
        assert_eq!(s.view(T0).more, "Setup cannot cancel this install. It goes on.");
        r.game(true, T0);
        assert!(!after(&r, "deaf-game").view(T0).can_cancel);
    }

    #[test]
    fn a_window_that_may_not_cancel_says_so_and_stops_asking() {
        let mut s = after(&Report::new(RUN, false, T0), "denied");
        s.cancel();
        assert!(s.wants_cancel());
        s.cannot_cancel();
        assert!(!s.wants_cancel());
        let v = s.view(T0);
        assert_eq!(
            (v.can_cancel, v.more),
            (false, "Setup cannot cancel this install. It goes on.")
        );
    }

    #[test]
    fn a_try_after_one_that_stopped_half_way_never_says_that_nothing_was_changed() {
        let mut r = Report::new(RUN, false, T0);
        r.changes();
        r.step(Step::Python, T0);
        r.stopped("no internet", false);
        let half = after(&r, "half");
        let nothing = |v: &View| format!("{} {}", v.line, v.more).to_lowercase().contains("nothing was");
        // No at Windows' question, twice
        let mut no = Session::again("def67890", T0, &half);
        no.answered(Ok(false));
        let mut no = Session::again("ghi67890", T0, &no);
        no.answered(Ok(false));
        let v = no.view(T0);
        assert!(
            v.screen == Screen::Declined && v.line.contains("half way") && !nothing(&v),
            "{v:?}"
        );
        assert_eq!(no.exit_code(), EXIT_FAILED);
        // Cancelled, another installer, Windows cannot start it
        for code in [EXIT_CANCELLED, EXIT_BUSY, EXIT_NO_FOLDER] {
            let mut s = Session::again(RUN, T0, &half);
            s.answered(Ok(true));
            s.gone(Some(code));
            let v = s.view(T0);
            assert!(v.can_retry && !nothing(&v), "{v:?}");
            assert_ne!(s.exit_code(), EXIT_CANCELLED);
        }
        let mut s = Session::again(RUN, T0, &half);
        s.answered(Err("Windows says why".into()));
        assert!(!nothing(&s.view(T0)));
        // One that stopped before it changed anything leaves nothing to finish
        let mut r = Report::new(RUN, false, T0);
        r.stopped("the disk is full", false);
        let mut s = Session::again(RUN, T0, &after(&r, "early-stop"));
        s.answered(Ok(false));
        assert!(nothing(&s.view(T0)) && s.exit_code() == EXIT_CANCELLED);
    }

    #[test]
    fn it_waits_for_the_game() {
        let mut r = Report::new(RUN, false, T0);
        r.game(true, T0);
        let mut s = after(&r, "game");
        let v = s.view(T0);
        assert_eq!((v.screen, v.can_cancel), (Screen::Game, true));
        assert!(v.bar.is_none());
        r.cancelled();
        let mut s = after(&r, "game-cancelled");
        let v = s.view(T0);
        assert_eq!((v.screen, v.can_retry), (Screen::Cancelled, true));
        assert_eq!(s.exit_code(), EXIT_CANCELLED);
    }

    #[test]
    fn a_stop_says_what_failed_and_what_to_do() {
        let mut r = Report::new(RUN, false, T0);
        r.stopped("C: is full. Empty the Recycle Bin.", false);
        let mut s = after(&r, "stop-early");
        let v = s.view(T0);
        assert_eq!((v.screen, v.can_retry), (Screen::Stopped, true));
        assert_eq!(
            (v.line.as_str(), v.more),
            ("C: is full. Empty the Recycle Bin.", "Nothing was changed.")
        );
        assert_eq!(s.exit_code(), EXIT_FAILED);

        let mut r = Report::new(RUN, false, T0);
        r.changes();
        r.step(Step::Python, T0);
        r.stopped("no internet", false);
        let v = after(&r, "stop-late").view(T0 + 600_000);
        assert_eq!(v.title, "Python could not be set up");
        assert!(v.more.contains("Try again"));
        let held = v.bar.unwrap();
        assert!(
            (held.percent - Step::Python.begins(false)).abs() < 1e-9,
            "it holds where it stopped"
        );

        // Trying again would end the same way
        let mut r = Report::new(RUN, true, T0);
        r.stopped("kept", true);
        let mut s = after(&r, "full");
        assert!(!s.view(T0).can_retry);
        assert_eq!(s.exit_code(), EXIT_FULL_KIT);
    }

    #[test]
    fn done_with_and_without_something_to_read() {
        let mut r = Report::new(RUN, true, T0);
        r.done(&[]);
        let mut s = after(&r, "done");
        s.gone(Some(EXIT_OK));
        assert!(nothing_to_read(&s.view(T0)));
        assert_eq!(s.exit_code(), EXIT_OK);
        r.done(&[Note::NotReady, Note::Restart]);
        let v = after(&r, "notes").view(T0);
        assert_eq!((v.screen, v.notes.len()), (Screen::Done, 2));
        assert!(!nothing_to_read(&v));
    }

    #[test]
    fn at_the_end_one_window_is_in_front() {
        let mut r = Report::new(RUN, true, T0);
        r.done(&[]);
        let done = after(&r, "end-done").view(T0);
        r.done(&[Note::Restart]);
        let notes = after(&r, "end-notes").view(T0);
        let mut r = Report::new(RUN, true, T0);
        r.stopped("no room", false);
        let stopped = after(&r, "end-stopped").view(T0);
        let mut r = Report::new(RUN, true, T0);
        r.cancelled();
        let cancelled = after(&r, "end-cancelled").view(T0);
        let (update, own, shown, closed) = (true, false, false, true);
        // An update from the app makes way: for the app when that was open, else for nothing
        assert_eq!(
            at_the_end(&done, EXIT_OK, update, shown, true),
            End::Leave { open_app: true }
        );
        assert_eq!(
            at_the_end(&done, EXIT_OK, update, shown, false),
            End::Leave { open_app: false }
        );
        // From the pasted line over an app that was open: the same. A first install keeps its Done screen
        assert_eq!(
            at_the_end(&done, EXIT_OK, own, shown, true),
            End::Leave { open_app: true }
        );
        assert_eq!(at_the_end(&done, EXIT_OK, own, shown, false), End::Stay);
        // Something to read stays in front, alone: the app opens when the player closes it (`Session::reopens`)
        for view in [&notes, &stopped] {
            for by in [update, own] {
                assert_eq!(at_the_end(view, EXIT_FAILED, by, shown, true), End::Stay);
                assert_eq!(at_the_end(view, EXIT_FAILED, by, closed, true), End::ComeBack);
            }
        }
        // Closed while it installed, and nothing to read: it goes for good
        assert_eq!(
            at_the_end(&done, EXIT_OK, own, closed, false),
            End::Leave { open_app: false }
        );
        assert_eq!(
            at_the_end(&cancelled, EXIT_CANCELLED, own, closed, false),
            End::Leave { open_app: false }
        );
        assert_eq!(at_the_end(&cancelled, EXIT_CANCELLED, own, shown, false), End::Stay);
        // The full kit comes next, in a window of its own
        assert_eq!(
            at_the_end(&stopped, EXIT_FULL_KIT, own, shown, false),
            End::Leave { open_app: false }
        );
        assert_eq!(at_the_end(&stopped, EXIT_FULL_KIT, update, shown, false), End::Stay);
    }

    #[test]
    fn the_app_an_install_closed_is_the_windows_to_open_again() {
        let mut r = Report::new(RUN, false, T0);
        assert!(!after(&r, "reopen-no").reopens());
        r.changes();
        r.reopen();
        r.stopped("no internet", false);
        let stopped = after(&r, "reopen-stopped");
        assert!(stopped.reopens());
        // Try again finds the app closed: what the first try owed still counts, however the next one ends
        let mut again = Session::again("def67890", T0, &stopped);
        assert!(again.reopens());
        again.answered(Ok(false));
        assert!(Session::again("ghi67890", T0, &again).reopens());
        // Another install's file says nothing
        let mut other = Session::watching("zzz99999", T0);
        other.follower.take(&r.json_text(T0));
        assert!(!other.reopens());
    }

    #[test]
    fn an_installer_that_ends_without_a_word_is_a_stop() {
        for (code, screen) in [
            (Some(1), Screen::Stopped),
            (Some(-1_073_741_819), Screen::Stopped),
            (None, Screen::Stopped),
            (Some(EXIT_OK), Screen::Done),
            (Some(EXIT_CANCELLED), Screen::Cancelled),
            (Some(EXIT_FULL_KIT), Screen::Stopped),
        ] {
            let mut s = Session::watching(RUN, T0);
            s.gone(code);
            let v = s.view(T0);
            assert_eq!(v.screen, screen, "{code:?}");
            assert!(
                !format!("{} {} {}", v.title, v.line, v.more)
                    .chars()
                    .any(|c| c.is_ascii_digit())
            );
            assert!(s.is_over());
        }
        // Nobody knows how that one ended, so the window does not say that it failed
        let mut s = Session::watching(RUN, T0);
        s.gone(None);
        let v = s.view(T0);
        assert!(v.title == "The install has ended" && v.can_retry);
        // Another installer had the PC first
        let mut s = Session::watching(RUN, T0);
        s.gone(Some(EXIT_BUSY));
        let v = s.view(T0);
        assert_eq!((v.screen, v.title), (Screen::Stopped, "Another install is running"));
        assert!(v.can_retry && s.exit_code() == EXIT_BUSY);
        // Half way: what was seen last stays, and is no longer going on
        let mut r = Report::new(RUN, false, T0);
        r.changes();
        r.step(Step::Voice, T0);
        let mut s = after(&r, "killed");
        s.gone(Some(1));
        let v = s.view(T0);
        assert_eq!((v.screen, v.bar.unwrap().step), (Screen::Stopped, 5));
        // Its last word, read after it ended, is what counts
        r.done(&[]);
        let mut s = after(&r, "late-word");
        s.gone(Some(1));
        assert_eq!(s.view(T0).screen, Screen::Done);
    }

    #[test]
    fn an_installer_somebody_else_starts_may_take_a_moment() {
        let mut s = Session::watching(RUN, T0);
        s.not_there(T0 + 10_000);
        assert_eq!(s.view(T0 + 10_000).screen, Screen::Installing);
        s.not_there(T0 + FIRST_WORD_MS);
        assert_eq!(s.view(T0).screen, Screen::Stopped);
        // Once it has spoken, gone is gone
        let mut s = after(&Report::new(RUN, false, T0), "gone");
        s.not_there(T0 + 1);
        assert_eq!(s.view(T0).screen, Screen::Stopped);
    }
}

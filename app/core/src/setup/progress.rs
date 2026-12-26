//! Where the installer is, for its window: the file the installer writes ([`Report`]) and what the window makes of it
//! ([`Reading`]).
//!
//! The file is `%ProgramData%\KafkaTTS\install-progress.json`: the installer, an administrator, writes it in a folder only
//! administrators can change, a whole new one each time and swapped in ([`write`]), so nobody reads half of one. The
//! window reads it as the player. It takes nothing on trust all the same: a file that is too long, is not whole, or is of
//! another install says nothing; text from it is one short line without control characters, and only ever shown.
//!
//! The bar never goes back, whichever side slips: [`Report`] does not write a lower number, and [`Follower`] does not
//! believe one.

use std::io;
use std::path::Path;

use serde_json::{Value, json};

/// The file, beside the installer's log.
pub const FILE: &str = "install-progress.json";
/// The largest one read: it is a few hundred bytes.
const MAX_FILE_BYTES: u64 = 64 * 1024;
/// The longest reason shown.
const MAX_WHY_CHARS: usize = 600;

/// The seven steps, in order: the round markers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Check,
    Files,
    Python,
    Server,
    Voice,
    App,
    Test,
}

/// A step's share of the bar, and about how many seconds it takes.
#[derive(Clone, Copy)]
struct Weight {
    share: f64,
    seconds: f64,
}

const fn w(share: f64, seconds: f64) -> Weight {
    Weight { share, seconds }
}

/// The whole kit. The short steps are as Windows CI measures them (`update_checks.ps1`: `install-live.log` has every
/// line's time); Python is about 3 GB of packages and a 4.5 GB model written to the disk, Test the model's first load.
const WHOLE: [Weight; 7] = [
    w(3.0, 5.0),
    w(5.0, 8.0),
    w(52.0, 300.0),
    w(2.0, 2.0),
    w(3.0, 3.0),
    w(5.0, 8.0),
    w(30.0, 150.0),
];
/// A fast update, which keeps the Python environment and the models that are there.
const FAST: [Weight; 7] = [
    w(6.0, 5.0),
    w(12.0, 6.0),
    w(4.0, 2.0),
    w(4.0, 2.0),
    w(5.0, 3.0),
    w(14.0, 8.0),
    w(55.0, 90.0),
];

impl Step {
    pub const ALL: [Step; 7] = [
        Step::Check,
        Step::Files,
        Step::Python,
        Step::Server,
        Step::Voice,
        Step::App,
        Step::Test,
    ];

    /// 1 to 7.
    pub fn number(self) -> u8 {
        self as u8 + 1
    }

    pub fn from_number(n: u64) -> Option<Step> {
        Step::ALL.get(usize::try_from(n.checked_sub(1)?).ok()?).copied()
    }

    /// The words on the bar. `fast`: a fast update keeps the Python environment that is there.
    pub fn doing(self, fast: bool) -> &'static str {
        match self {
            Step::Check => "Checking this PC",
            Step::Files => "Copying and signing",
            Step::Python if fast => "Python: already installed",
            Step::Python => "Python: installing packages",
            Step::Server => "Registering the TTS server",
            Step::Voice => "Registering the Windows voice",
            Step::App => "Checking the voice, starting Koaxia TTS",
            Step::Test => "Loading Kafka's model",
        }
    }

    /// Native installers reuse the seven progress numbers, with different work in the same slots.
    pub fn native_doing(self) -> &'static str {
        match self {
            Step::Check => "Checking the kit and free disk space",
            Step::Files => "Copying files",
            Step::Python => "Setting up the runtime and signing the voice",
            Step::Server => "Scheduling the voice server",
            Step::Voice => "Registering the Windows voice",
            Step::App => "Checking the Windows voice",
            Step::Test => "Testing speech through Windows",
        }
    }

    pub fn native_failed(self) -> &'static str {
        match self {
            Step::Python => "The runtime or signature check failed",
            Step::Server => "The voice server could not be scheduled",
            Step::App => "Windows voice checks failed",
            _ => self.failed(),
        }
    }

    /// What failed, when the install stopped in this step.
    pub fn failed(self) -> &'static str {
        match self {
            Step::Check => "Koaxia TTS can't be installed yet",
            Step::Files => "The files could not be copied",
            Step::Python => "Python could not be set up",
            Step::Server => "The TTS server could not be registered",
            Step::Voice => "The Windows voice could not be registered",
            Step::App => "WoW can't use the voice yet",
            Step::Test => "The voice test did not finish",
        }
    }

    fn weight(self, fast: bool) -> Weight {
        (if fast { &FAST } else { &WHOLE })[self as usize]
    }

    /// Where the step begins on the bar, 0 to 100.
    pub fn begins(self, fast: bool) -> f64 {
        Step::ALL[..self as usize].iter().map(|s| s.weight(fast).share).sum()
    }

    /// How far the bar is `seconds` into the step. Most of a step says nothing while it runs, so the bar goes by the time the step takes on other PCs: slower and slower, and never to
    /// the step's end, which only the next step reaches.
    fn percent(self, fast: bool, seconds: f64) -> f64 {
        let weight = self.weight(fast);
        let by_time = 0.95 * (1.0 - (-1.6 * seconds.max(0.0) / weight.seconds).exp());
        self.begins(fast) + weight.share * by_time
    }
}

/// What the installer is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Working,
    /// World of Warcraft runs: it goes on by itself when that has closed.
    Game,
    /// It failed, and says why.
    Stopped,
    /// The player cancelled it before anything changed.
    Cancelled,
    Done,
}

impl State {
    const ALL: [(State, &'static str); 5] = [
        (State::Working, "working"),
        (State::Game, "game"),
        (State::Stopped, "stopped"),
        (State::Cancelled, "cancelled"),
        (State::Done, "done"),
    ];

    fn word(self) -> &'static str {
        State::ALL.iter().find(|(s, _)| *s == self).map_or("", |(_, word)| word)
    }

    fn parse(word: &str) -> Option<State> {
        State::ALL.iter().find(|(_, w)| *w == word).map(|(s, _)| *s)
    }

    /// Nothing comes after it.
    pub fn is_end(self) -> bool {
        matches!(self, State::Stopped | State::Cancelled | State::Done)
    }
}

/// What the player has to read after an install that worked. The window has the words, so no text of a server's or a
/// program's gets there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Note {
    /// Her voice was not ready in time.
    NotReady,
    /// The test line was not spoken, or not by her.
    NotHeard,
    /// The app did not start in the tray.
    AppNotStarted,
    /// The Visual C++ runtime needs a restart.
    Restart,
    /// Files that are not the kit's are still where they were, or in a folder of their own.
    FilesKept,
}

impl Note {
    const ALL: [(Note, &'static str); 5] = [
        (Note::NotReady, "not-ready"),
        (Note::NotHeard, "not-heard"),
        (Note::AppNotStarted, "app-not-started"),
        (Note::Restart, "restart"),
        (Note::FilesKept, "files-kept"),
    ];

    fn word(self) -> &'static str {
        Note::ALL.iter().find(|(n, _)| *n == self).map_or("", |(_, word)| word)
    }

    fn parse(word: &str) -> Option<Note> {
        Note::ALL.iter().find(|(_, w)| *w == word).map(|(n, _)| *n)
    }

    pub fn text(self) -> &'static str {
        match self {
            Note::NotReady => "Kafka's voice was not ready in time. She speaks once her model has loaded.",
            Note::NotHeard => {
                "Kafka did not speak the test line. Try one in Koaxia TTS, or run Kafka Doctor on the desktop."
            }
            Note::AppNotStarted => "Koaxia TTS did not start in the tray. Open it here or from the Start menu.",
            Note::Restart => "Restart the PC once to finish the install.",
            Note::FilesKept => "Files that are not Koaxia TTS's own were kept. The log says where they are.",
        }
    }
}

/// Whether `run` can be the name of one install: what the window and the installer call it, so that each knows the file
/// and the event are of the install they mean. It goes into the event's name and onto a command line: 8 to 32 letters and
/// digits.
pub fn is_run(run: &str) -> bool {
    (8..=32).contains(&run.len()) && run.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The event the installer makes and the window sets to cancel.
pub fn cancel_event(run: &str) -> String {
    format!(r"Local\KafkaTTS-Setup-Cancel-{run}")
}

// ---- The installer's side --------------------------------------------------------------------------------

/// Where the install is, as the installer keeps it. Times are milliseconds since 1970.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    run: String,
    fast: bool,
    state: State,
    step: Step,
    /// When the step began.
    since_ms: u64,
    /// Something on the PC has changed: cancel comes too late.
    changed: bool,
    /// The installer has no event that a window could cancel it with.
    no_cancel: bool,
    why: Option<String>,
    /// A fast update cannot keep this PC's Python: only the full kit installs.
    full_kit: bool,
    notes: Vec<Note>,
    /// The app was open when the install began, and the installer leaves opening it again to the window.
    reopen: bool,
}

impl Report {
    pub fn new(run: &str, fast: bool, now_ms: u64) -> Report {
        Report {
            run: run.to_string(),
            fast,
            state: State::Working,
            step: Step::Check,
            since_ms: now_ms,
            changed: false,
            no_cancel: false,
            why: None,
            full_kit: false,
            notes: Vec::new(),
            reopen: false,
        }
    }

    /// The next step begins (an earlier one, or the same again, is no news).
    pub fn step(&mut self, step: Step, now_ms: u64) {
        if step > self.step && !self.state.is_end() {
            self.step = step;
            self.since_ms = now_ms;
        }
    }

    /// World of Warcraft runs, or has closed. The step's time starts again after a wait, which is no work.
    pub fn game(&mut self, runs: bool, now_ms: u64) {
        match (self.state, runs) {
            (State::Working, true) => self.state = State::Game,
            (State::Game, false) => {
                self.state = State::Working;
                self.since_ms = now_ms;
            }
            _ => {}
        }
    }

    /// From here on the PC is being changed: it cannot be cancelled any more.
    pub fn changes(&mut self) {
        self.changed = true;
    }

    /// It cannot hear a Cancel, so the window must not offer one.
    pub fn cannot_cancel(&mut self) {
        self.no_cancel = true;
    }

    pub fn stopped(&mut self, why: &str, full_kit: bool) {
        self.state = State::Stopped;
        self.why = one_line(why);
        self.full_kit = full_kit;
    }

    pub fn cancelled(&mut self) {
        self.state = State::Cancelled;
    }

    pub fn done(&mut self, notes: &[Note]) {
        self.state = State::Done;
        self.notes = notes.to_vec();
    }

    /// The app was open when the install began: the window opens it again when the install is over, in front, and
    /// makes way for it. The installer, which cannot give a window the foreground, then does not.
    pub fn reopen(&mut self) {
        self.reopen = true;
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// The file's text (tests).
    #[cfg(test)]
    pub(crate) fn json_text(&self, now_ms: u64) -> String {
        self.json(now_ms).to_string()
    }

    fn json(&self, now_ms: u64) -> Value {
        json!({
            "run": self.run,
            "state": self.state.word(),
            "step": self.step.number(),
            "since_ms": self.since_ms,
            "written_ms": now_ms,
            "fast": self.fast,
            "changed": self.changed,
            "no_cancel": self.no_cancel,
            "why": self.why,
            "full_kit": self.full_kit,
            "notes": self.notes.iter().map(|n| n.word()).collect::<Vec<_>>(),
            "reopen": self.reopen,
        })
    }
}

/// Writes `report` as a whole new file and swaps it in for the one at `path`. Its folder is one only administrators can
/// change (the caller made it so).
pub fn write(path: &Path, report: &Report, now_ms: u64) -> io::Result<()> {
    let new = path.with_extension("new");
    match std::fs::remove_file(&new) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&new)?;
    io::Write::write_all(&mut file, report.json(now_ms).to_string().as_bytes())?;
    drop(file);
    std::fs::rename(&new, path)
}

// ---- The window's side ----------------------------------------------------------------------------------

/// What one file says, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub state: State,
    pub step: Step,
    pub fast: bool,
    pub changed: bool,
    pub no_cancel: bool,
    pub why: Option<String>,
    pub full_kit: bool,
    pub notes: Vec<Note>,
    /// The app is this window's to open again.
    pub reopen: bool,
    since_ms: u64,
    written_ms: u64,
}

impl Reading {
    /// Whether the installer would still hear a Cancel.
    pub fn can_cancel(&self) -> bool {
        !self.changed && !self.no_cancel
    }

    /// The file's text as a reading of the install called `run`. `None`: half a file, something else, another install's.
    pub fn parse(text: &str, run: &str) -> Option<Reading> {
        let value: Value = serde_json::from_str(text).ok()?;
        let get = |key: &str| value.get(key);
        let flag = |key: &str| get(key).and_then(Value::as_bool).unwrap_or(false);
        if get("run")?.as_str()? != run {
            return None;
        }
        let since_ms = get("since_ms")?.as_u64()?;
        Some(Reading {
            state: State::parse(get("state")?.as_str()?)?,
            step: Step::from_number(get("step")?.as_u64()?)?,
            fast: flag("fast"),
            changed: flag("changed"),
            no_cancel: flag("no_cancel"),
            why: get("why").and_then(Value::as_str).and_then(one_line),
            full_kit: flag("full_kit"),
            notes: get("notes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|n| Note::parse(n.as_str()?))
                .fold(Vec::new(), |mut notes, n| {
                    if !notes.contains(&n) {
                        notes.push(n);
                    }
                    notes
                }),
            reopen: flag("reopen"),
            since_ms,
            written_ms: get("written_ms").and_then(Value::as_u64).unwrap_or(since_ms),
        })
    }

    /// Seconds in this step so far. One that has ended stands still, whatever the clock says.
    pub fn seconds(&self, now_ms: u64) -> f64 {
        let now = if self.state.is_end() { self.written_ms } else { now_ms };
        now.saturating_sub(self.since_ms) as f64 / 1000.0
    }

    fn percent(&self, now_ms: u64) -> f64 {
        match self.state {
            State::Done => 100.0,
            // (while the game runs nothing is done, however long it is)
            State::Game => self.step.percent(self.fast, 0.0),
            _ => self.step.percent(self.fast, self.seconds(now_ms)),
        }
    }
}

/// The window's memory of one install: the newest reading that made sense, and how far the bar has been.
#[derive(Debug, Clone)]
pub struct Follower {
    run: String,
    last: Option<Reading>,
    percent: f64,
}

impl Follower {
    pub fn new(run: &str) -> Follower {
        Follower {
            run: run.to_string(),
            last: None,
            percent: 0.0,
        }
    }

    pub fn run(&self) -> &str {
        &self.run
    }

    pub fn last(&self) -> Option<&Reading> {
        self.last.as_ref()
    }

    /// Reads the file again. One that says nothing (not there yet, half of one, another install's) leaves what is known.
    pub fn read(&mut self, path: &Path) {
        if let Some(text) = read_small(path) {
            self.take(&text);
        }
    }

    /// The file's text: an earlier step than the one that was seen, or anything after the end, is not believed.
    pub fn take(&mut self, text: &str) {
        let Some(new) = Reading::parse(text, &self.run) else {
            return;
        };
        if self
            .last
            .as_ref()
            .is_none_or(|last| !last.state.is_end() && new.step >= last.step)
        {
            self.last = Some(new);
        }
    }

    /// The bar, 0 to 100: it never goes back.
    pub fn percent(&mut self, now_ms: u64) -> f64 {
        let now = self.last.as_ref().map_or(0.0, |r| r.percent(now_ms));
        self.percent = self.percent.max(now).min(100.0);
        self.percent
    }
}

/// A small text file, or `None`: not there, not a plain file, too long, not text.
fn read_small(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_FILE_BYTES + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= MAX_FILE_BYTES).then_some(text)
}

/// The most lines of the log the window shows.
const LOG_LINES: usize = 200;

/// The end of a log as its lines, each as short as [`one_line`] keeps it. `cut`: it starts part way into a line.
pub fn log_lines(text: &str, cut: bool) -> Vec<String> {
    let lines: Vec<String> = text.lines().skip(usize::from(cut)).filter_map(one_line).collect();
    lines[lines.len().saturating_sub(LOG_LINES)..].to_vec()
}

/// Text from a file as one short line: runs of spaces and line ends as one space, and nothing that is not seen (control
/// characters, and the ones that turn the reading direction round).
pub fn one_line(text: &str) -> Option<String> {
    let seen = |c: &char| {
        !c.is_control()
            && !matches!(*c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let mut line = String::new();
    let mut chars = 0;
    for word in text.split_whitespace() {
        let word: String = word.chars().filter(seen).collect();
        if word.is_empty() {
            continue;
        }
        if chars > 0 {
            line.push(' ');
            chars += 1;
        }
        for c in word.chars() {
            if chars >= MAX_WHY_CHARS {
                line.push('…');
                return Some(line);
            }
            line.push(c);
            chars += 1;
        }
    }
    (!line.is_empty()).then_some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: &str = "abc12345";
    const T0: u64 = 1_700_000_000_000;

    fn at(report: &Report, now_ms: u64) -> String {
        report.json(now_ms).to_string()
    }

    fn follow(report: &Report, now_ms: u64) -> Follower {
        let mut f = Follower::new(RUN);
        f.take(&at(report, now_ms));
        f
    }

    #[test]
    fn the_shares_make_a_whole_bar_in_order() {
        for fast in [false, true] {
            let mut before = -1.0;
            for step in Step::ALL {
                assert!(step.begins(fast) > before);
                before = step.begins(fast);
            }
            let last = Step::Test.begins(fast) + Step::Test.weight(fast).share;
            assert!((last - 100.0).abs() < 1e-9, "{last}");
        }
        assert_eq!(Step::Check.number(), 1);
        assert_eq!(Step::Test.number(), 7);
        for step in Step::ALL {
            assert_eq!(Step::from_number(u64::from(step.number())), Some(step));
        }
        assert_eq!((Step::from_number(0), Step::from_number(8)), (None, None));
    }

    #[test]
    fn the_bar_goes_on_with_time_and_never_reaches_the_next_step_by_itself() {
        let mut r = Report::new(RUN, false, T0);
        r.step(Step::Python, T0);
        let mut f = follow(&r, T0);
        let mut before = f.percent(T0);
        assert!((before - Step::Python.begins(false)).abs() < 1e-9);
        for minutes in [1u64, 5, 20, 600] {
            let now = f.percent(T0 + minutes * 60_000);
            assert!(
                now >= before && now < Step::Server.begins(false),
                "{minutes} min: {now}"
            );
            before = now;
        }
    }

    #[test]
    fn the_bar_never_goes_back() {
        let mut r = Report::new(RUN, false, T0);
        r.step(Step::Server, T0);
        let mut f = follow(&r, T0);
        let far = f.percent(T0 + 60_000);
        // A clock set back, an earlier step in the file, a file that says nothing
        assert!(f.percent(T0 - 3_600_000) >= far);
        let mut early = Report::new(RUN, false, T0);
        early.step(Step::Files, T0);
        f.take(&at(&early, T0 + 61_000));
        assert_eq!(f.last().unwrap().step, Step::Server);
        f.take("{}");
        assert!(f.percent(T0 + 60_000) >= far);
        // The installer's own report does not go back either
        r.step(Step::Check, T0 + 1);
        assert_eq!(r.step, Step::Server);
    }

    #[test]
    fn after_the_end_nothing_changes() {
        let mut r = Report::new(RUN, false, T0);
        r.step(Step::Voice, T0);
        r.stopped("no", false);
        let mut f = follow(&r, T0 + 2_000);
        let held = f.percent(T0 + 2_000);
        assert_eq!(f.percent(T0 + 999_000), held, "the bar holds where it stopped");
        assert_eq!(f.last().unwrap().seconds(T0 + 999_000), 2.0);
        let mut more = Report::new(RUN, false, T0);
        more.step(Step::Test, T0);
        f.take(&at(&more, T0 + 3_000));
        assert_eq!(f.last().unwrap().state, State::Stopped);
        // An install that is done is all of the bar
        let mut done = Report::new(RUN, true, T0);
        done.done(&[Note::Restart]);
        assert_eq!(follow(&done, T0).percent(T0), 100.0);
    }

    #[test]
    fn waiting_for_the_game_is_no_work() {
        let mut r = Report::new(RUN, false, T0);
        r.game(true, T0 + 1_000);
        let mut f = follow(&r, T0 + 1_000);
        assert_eq!(f.last().unwrap().state, State::Game);
        assert_eq!(f.percent(T0 + 3_600_000), 0.0);
        r.game(false, T0 + 3_600_000);
        assert_eq!(r.state(), State::Working);
        f.take(&at(&r, T0 + 3_600_000));
        assert!(f.percent(T0 + 3_601_000) < Step::Files.begins(false));
        assert_eq!(f.last().unwrap().seconds(T0 + 3_601_000), 1.0);
        // It says nothing of a game after the end
        r.cancelled();
        r.game(true, T0);
        assert_eq!(r.state(), State::Cancelled);
    }

    #[test]
    fn half_a_file_says_nothing_and_what_was_known_stays() {
        let mut r = Report::new(RUN, false, T0);
        r.step(Step::Files, T0);
        let whole = at(&r, T0);
        let mut f = follow(&r, T0);
        for cut in 0..whole.len() {
            assert_eq!(Reading::parse(&whole[..cut], RUN), None, "{cut}");
            f.take(&whole[..cut]);
        }
        assert_eq!(f.last().unwrap().step, Step::Files);
    }

    #[test]
    fn another_installs_file_says_nothing() {
        let mut other = Report::new("zzz98765", false, T0);
        other.done(&[]);
        let mut f = Follower::new(RUN);
        f.take(&at(&other, T0));
        assert!(f.last().is_none());
        for odd in [
            "",
            "null",
            "[]",
            "7",
            "\"abc12345\"",
            r#"{"run":"abc12345"}"#,
            r#"{"run":"abc12345","state":"working","step":0,"since_ms":1}"#,
            r#"{"run":"abc12345","state":"working","step":8,"since_ms":1}"#,
            r#"{"run":"abc12345","state":"working","step":2.5,"since_ms":1}"#,
            r#"{"run":"abc12345","state":"dancing","step":2,"since_ms":1}"#,
            r#"{"run":["abc12345"],"state":"working","step":2,"since_ms":1}"#,
            r#"{"run":"abc12345","state":"working","step":2,"since_ms":-1}"#,
        ] {
            assert_eq!(Reading::parse(odd, RUN), None, "{odd}");
        }
        // What is not known in a file that is right otherwise is left out
        let r = Reading::parse(
            r#"{"run":"abc12345","state":"done","step":7,"since_ms":1,"notes":["restart","restart",3,"rm -rf"],"why":7,"more":{}}"#,
            RUN,
        )
        .unwrap();
        assert_eq!((r.notes, r.why), (vec![Note::Restart], None));
    }

    #[test]
    fn text_from_the_file_is_one_short_line() {
        let mut r = Report::new(RUN, false, T0);
        r.stopped(
            &format!(
                "  first\r\n\tsecond \u{1b}[31m\u{202e}red\u{200b} {}",
                "x".repeat(100_000)
            ),
            false,
        );
        let why = Reading::parse(&at(&r, T0), RUN).unwrap().why.unwrap();
        assert!(why.starts_with("first second [31mred xxx"), "{why}");
        assert_eq!(why.chars().count(), MAX_WHY_CHARS + 1);
        assert!(why.ends_with('…'));
        assert_eq!(one_line(" \r\n \u{7} \u{200b} "), None);
        assert_eq!(one_line("plain").as_deref(), Some("plain"));
        // Markup is text like any other: the page never puts it in as HTML
        assert_eq!(one_line("<b>a</b>").as_deref(), Some("<b>a</b>"));
    }

    #[test]
    fn a_file_is_swapped_in_whole_and_a_huge_one_is_not_read() {
        let dir = std::env::temp_dir().join(format!("koaxia-progress-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        let mut f = Follower::new(RUN);
        f.read(&path);
        assert!(f.last().is_none(), "no file yet");
        let mut r = Report::new(RUN, false, T0);
        write(&path, &r, T0).unwrap();
        // One that a stop left beside it does not stand in the way
        std::fs::write(path.with_extension("new"), "half").unwrap();
        r.step(Step::Files, T0);
        write(&path, &r, T0).unwrap();
        assert!(!path.with_extension("new").exists());
        f.read(&path);
        assert_eq!(f.last().unwrap().step, Step::Files);
        std::fs::write(&path, " ".repeat(MAX_FILE_BYTES as usize) + &at(&r, T0)).unwrap();
        assert_eq!(read_small(&path), None);
        std::fs::write(&path, [0xff, 0xfe, b'{']).unwrap();
        assert_eq!(read_small(&path), None);
        assert_eq!(read_small(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// While the installer writes as fast as it can, a reader sees whole files only.
    #[test]
    fn a_reader_never_sees_half_a_file() {
        let dir = std::env::temp_dir().join(format!("koaxia-progress-race-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        let r = Report::new(RUN, false, T0);
        write(&path, &r, T0).unwrap();
        let there = path.clone();
        let writer = std::thread::spawn(move || {
            // (Windows may hold a file for a moment longer: the installer writes the next one)
            (0..300).filter(|i| write(&there, &r, T0 + i).is_ok()).count()
        });
        while !writer.is_finished() {
            if let Some(text) = read_small(&path) {
                assert!(Reading::parse(&text, RUN).is_some(), "{text}");
            }
        }
        assert!(writer.join().unwrap() > 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_word_in_the_file_is_known_to_the_window() {
        for (state, word) in State::ALL {
            assert_eq!((State::parse(word), state.word()), (Some(state), word));
        }
        for (note, word) in Note::ALL {
            assert_eq!((Note::parse(word), note.word()), (Some(note), word));
            assert!(!note.text().is_empty());
        }
    }

    #[test]
    fn the_app_is_the_windows_to_open_only_when_the_installer_says_so() {
        let mut r = Report::new(RUN, true, T0);
        assert!(!follow(&r, T0).last().unwrap().reopen);
        r.reopen();
        r.done(&[]);
        let read = follow(&r, T0);
        let last = read.last().unwrap();
        assert!(last.reopen && last.state == State::Done);
        // A kit before this one writes no such word: its installer opens the app itself
        let old = at(&r, T0).replace(r#","reopen":true"#, "");
        assert!(!old.contains("reopen"), "{old}");
        assert!(!Reading::parse(&old, RUN).unwrap().reopen);
        // Only `true` is a yes
        let odd = at(&r, T0).replace(r#""reopen":true"#, r#""reopen":"yes""#);
        assert!(!Reading::parse(&odd, RUN).unwrap().reopen);
    }

    #[test]
    fn a_runs_name_fits_an_events() {
        assert!(is_run(RUN) && is_run(&"a".repeat(32)));
        for bad in ["", "short", r"abc\1234", "abc 12345", "äbcdefgh", &"a".repeat(33)] {
            assert!(!is_run(bad), "{bad}");
        }
        assert_eq!(cancel_event(RUN), r"Local\KafkaTTS-Setup-Cancel-abc12345");
    }

    #[test]
    fn the_end_of_the_log() {
        assert_eq!(
            log_lines("ne 1\r\n\r\n  line   2\r\nline 3", true),
            ["line 2", "line 3"]
        );
        assert_eq!(log_lines("line 1\nline 2", false), ["line 1", "line 2"]);
        let long: String = (0..500).map(|i| format!("line {i}\n")).collect();
        let end = log_lines(&long, false);
        assert_eq!((end.len(), end[0].as_str()), (LOG_LINES, "line 300"));
        assert!(log_lines("", true).is_empty());
    }
}

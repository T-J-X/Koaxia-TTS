//! `GET /health` -> what the app shows: the state colour, the status line, the line counts, the greeting
//! and the tray tip. A port of `Update-LiveStatus`, `Format-EtaText`, `Format-GreetingLine` and
//! `Get-TrayTip` in `install/helper-ui.ps1`, word for word. With them, what the Voice tab and the footer
//! need: which voice answers a test line ([`speaker`], from `Invoke-SpeakLine`), the player's name as the
//! greeting says it ([`clean_player_name`], `Get-CleanPlayerName`) and what WoW last did
//! ([`BridgeLog`], `Read-BridgeSummary`).
//!
//! PowerShell compares strings without regard to case (`-eq`, `-match`) and rounds half to even
//! (`[Math]::Round`); both are kept here.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Map, Value};

/// The state colours. The WPF app calls the ready colour green (its accent is blue-violet); the tray rings
/// are `kafka_ring_<colour>.png`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StateColour {
    /// Qwen (or the active model) is ready.
    Green,
    /// Piper speaks: the model is loading or resting, or Qwen failed and Piper is up.
    Amber,
    /// No server, or a server with a problem and no voice.
    Red,
    /// Not known yet (before the first answer).
    Grey,
}

impl StateColour {
    /// The theme brush the WPF app gives the status words and dot.
    pub fn theme_key(self) -> &'static str {
        match self {
            StateColour::Green => "ThemeAccent",
            StateColour::Amber => "ThemeWarn",
            StateColour::Red => "ThemeBad",
            StateColour::Grey => "ThemeInkMuted",
        }
    }
}

/// Everything the window, the tray and the tray menu show from one `/health` answer.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LiveStatus {
    pub colour: StateColour,
    /// The server's own state word (`ready`, `loading`, `idle`, `error`), `offline` with no server, and
    /// `checking` before the first answer.
    pub state: String,
    pub state_line: String,
    /// "Qwen 37  ·  Piper 4", with "  ·  Cache 5" when there were cache hits; "Kafka 37" with SoVITS.
    pub stats_line: String,
    pub qwen_lines: String,
    pub piper_lines: String,
    pub cache_hits: i64,
    pub greeting: String,
    pub tray_tip: String,
    /// "Restart" with a server, "Start" without one.
    pub server_button: String,
    pub online: bool,
    /// The model picked is SoVITS ([`speaks_with_sovits`]): it may run on the processor, so its words name no VRAM.
    pub sovits: bool,
    /// The voice a test line is spoken with now.
    pub speaker: Speaker,
}

/// Which voice answers a test line, as the chat bubble and the feedback line name it, with that voice's
/// state colour (`Invoke-SpeakLine`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Speaker {
    /// "Qwen3-TTS 1.7B" (or the loaded model's name), "Piper CPU", "Backup voice", or empty when it is not known.
    pub engine: String,
    pub colour: StateColour,
}

const DOT: char = '\u{00B7}';

/// The model's name when `/health` does not give one.
pub const DEFAULT_MODEL_NAME: &str = "Qwen3-TTS 1.7B";

/// Where the main voice runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Runs {
    Card,
    Processor,
    /// It is not loaded, or an older server does not say.
    Unknown,
}

/// The one place that reads the device from `/health`. SoVITS names it in brackets in `backend` ("(DirectML)", "(CPU)").
/// Every other model counts as on the card, which is what its texts have always said.
pub fn runs(health: Option<&Value>) -> Runs {
    let Some(h) = health.filter(|h| speaks_with_sovits(h)) else {
        return Runs::Card;
    };
    let backend = text(h.get("backend"));
    let device = backend.rsplit_once('(').map_or("", |(_, d)| d.trim_end_matches(')'));
    match device {
        _ if !text(h.get("state")).eq_ignore_ascii_case("ready") => Runs::Unknown,
        "CPU" => Runs::Processor,
        "DirectML" | "CUDA" => Runs::Card,
        _ => Runs::Unknown,
    }
}

/// Whether the model `/health` names is SoVITS, loaded or not.
pub fn speaks_with_sovits(h: &Value) -> bool {
    // Only the model's id is there while nothing is loaded.
    ["model_id", "backend"]
        .iter()
        .any(|key| text(h.get(key)).starts_with(crate::server::cli::SOVITS))
}

/// Why a voice on the processor is not on the card, in a few plain words, from `worker.status`. The server's own words
/// are a driver's, and may hold a path, so they are for the log. `None`: nobody says why.
fn why_not_the_card(health: Option<&Value>) -> Option<&'static str> {
    let said = text(health?.get("worker")?.get("status")).to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| said.contains(w));
    if said.is_empty() {
        None
    } else if has(&["card was lost"]) {
        Some("the card stopped answering")
    } else if has(&["too slow"]) {
        Some("the card is too slow for it")
    } else if has(&["slower than the processor"]) {
        Some("the processor is faster")
    } else if has(&["test line", "not numbers", "invalid samples"]) {
        Some("the card spoke it wrong")
    } else if has(&["out of memory", "not enough memory", "8007000e"]) {
        Some("the card has too little free memory")
    } else {
        Some("the card could not be used")
    }
}

/// "It runs on the processor, not on the graphics card: the card is too slow for it."
pub fn on_the_processor(health: Option<&Value>) -> String {
    match why_not_the_card(health) {
        Some(why) => format!("It runs on the processor, not on the graphics card: {why}."),
        None => "It runs on the processor.".into(),
    }
}

/// Kafka's own card on the Health tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VoiceCard {
    pub title: String,
    pub text: String,
}

/// `card`: the name of the graphics card the voice takes.
pub fn voice_card(health: Option<&Value>, card: Option<&str>) -> VoiceCard {
    let name = match text(health.and_then(|h| h.get("model_name"))).trim() {
        "" => "Kafka's neural voice".to_string(),
        name => name.to_string(),
    };
    let (title, text) = match runs(health) {
        Runs::Card => {
            let card = card.map(str::trim).filter(|c| !c.is_empty()).unwrap_or("the GPU");
            ("Kafka (GPU)", format!("{name} on {card}"))
        }
        // (short: the card holds three lines)
        Runs::Processor => (
            "Kafka (CPU)",
            match why_not_the_card(health) {
                Some(why) => format!("{name} on the processor: {why}"),
                None => format!("{name} on the processor"),
            },
        ),
        Runs::Unknown => ("Kafka", name),
    };
    VoiceCard {
        title: title.into(),
        text,
    }
}

/// The status before the first `/health` answer.
pub fn checking(who: &str) -> LiveStatus {
    LiveStatus {
        colour: StateColour::Grey,
        state: "checking".into(),
        state_line: "Checking TTS server...".into(),
        stats_line: format!("Qwen 0  {DOT}  Piper 0"),
        qwen_lines: "0".into(),
        piper_lines: "0".into(),
        cache_hits: 0,
        greeting: greeting(None, who),
        tray_tip: tray_tip(StateColour::Grey, None),
        server_button: "Restart".into(),
        online: false,
        sovits: false,
        speaker: Speaker {
            engine: String::new(),
            colour: StateColour::Grey,
        },
    }
}

/// `Update-LiveStatus`: `health` is the parsed answer (`None`: nothing answered on `port`), `who` the
/// player's name as the greeting says it.
pub fn live_status(health: Option<&Value>, port: u16, who: &str) -> LiveStatus {
    let empty = Map::new();
    let h: Option<&Map<String, Value>> = health.map(|v| v.as_object().unwrap_or(&empty));

    let mut colour = StateColour::Red;
    let mut state = "offline".to_string();
    let mut state_line = format!("TTS server offline (port {port})");
    let mut qwen_lines = "0".to_string();
    let mut piper_lines = "0".to_string();

    if let Some(h) = h {
        let st = text(h.get("state"));
        state = st.to_ascii_lowercase();
        match h.get("lines_by_voice") {
            Some(Value::Null) | None => {
                if let Some(lines) = h.get("lines").filter(|v| !v.is_null()) {
                    qwen_lines = text(Some(lines));
                }
            }
            Some(by_voice) => {
                if let Some(q) = by_voice.get("qwen") {
                    qwen_lines = text(Some(q));
                }
                if let Some(p) = by_voice.get("piper") {
                    piper_lines = text(Some(p));
                }
            }
        }
        let speed_text = match h.get("speed").filter(|v| truthy(v)).and_then(number) {
            Some(speed) => format!("  {DOT}  {}x realtime", ps_number(round_half_even(speed, 1))),
            None => String::new(),
        };
        let model = match h.get("model_name").filter(|v| truthy(v)) {
            Some(name) => text(Some(name)),
            None => DEFAULT_MODEL_NAME.to_string(),
        };

        if st.eq_ignore_ascii_case("ready") {
            colour = StateColour::Green;
            state_line = format!("{model} Ready{speed_text}");
            if let Some(dl) = h.get("downloading_model").filter(|v| !v.is_null()) {
                state_line += &format!("  {DOT}  Downloading {} {}%", text(dl.get("name")), text(dl.get("pct")));
            }
        } else if st.eq_ignore_ascii_case("loading") {
            colour = StateColour::Amber;
            let loading = format!("Loading {model} ({})", eta_text(health));
            state_line = if is_piper(h.get("voice")) {
                format!("Piper Backup Active  {DOT}  {loading}")
            } else {
                loading
            };
        } else if st.eq_ignore_ascii_case("idle") {
            colour = StateColour::Amber;
            // (whether it held the card's memory, nobody says any more)
            let freed = if runs(health) == Runs::Card { "VRAM free, " } else { "" };
            state_line = format!("{model} Resting  {DOT}  {freed}the next line wakes it");
        } else if is_piper(h.get("voice")) {
            colour = StateColour::Amber;
            state_line = "Kafka Piper CPU Backup Active".into();
        } else {
            let err = match h.get("error").filter(|v| truthy(v)) {
                Some(e) => text(Some(e)),
                None => "warming up".into(),
            };
            state_line = format!("TTS server issue: {err}");
        }
    }

    let cache_hits = h
        .and_then(|h| h.get("cache_hits"))
        .and_then(number)
        .map(|n| n.round_ties_even() as i64)
        .unwrap_or(0);
    let sovits = health.is_some_and(speaks_with_sovits);
    let main = if sovits { "Kafka" } else { "Qwen" };
    let mut stats_line = format!("{main} {qwen_lines}  {DOT}  Piper {piper_lines}");
    if cache_hits > 0 {
        stats_line += &format!("  {DOT}  Cache {cache_hits}");
    }

    LiveStatus {
        colour,
        state,
        state_line,
        stats_line,
        qwen_lines,
        piper_lines,
        cache_hits,
        greeting: greeting(health, who),
        tray_tip: tray_tip(colour, health),
        server_button: if health.is_some() { "Restart" } else { "Start" }.into(),
        online: health.is_some(),
        sovits,
        speaker: speaker(health),
    }
}

/// `Invoke-SpeakLine`: the voice that will say a test line. With no server the bridge's backup voice speaks
/// (red); a ready server speaks with its model (the WPF app always said "Qwen 1.7B"; here the loaded model
/// is named when `/health` names it); Piper speaks while the model loads, rests or failed (amber). A server
/// with no voice names none (grey; the WPF app showed its accent colour).
pub fn speaker(health: Option<&Value>) -> Speaker {
    let Some(h) = health else {
        return Speaker {
            engine: "Backup voice".into(),
            colour: StateColour::Red,
        };
    };
    if text(h.get("state")).eq_ignore_ascii_case("ready") {
        let engine = match h.get("model_name").filter(|v| truthy(v)) {
            Some(name) => text(Some(name)),
            None => DEFAULT_MODEL_NAME.into(),
        };
        return Speaker {
            engine,
            colour: StateColour::Green,
        };
    }
    if text(h.get("voice")).eq_ignore_ascii_case("piper") {
        return Speaker {
            engine: "Piper CPU".into(),
            colour: StateColour::Amber,
        };
    }
    // A server with a problem and no voice: the line still goes to the bridge, which names nothing yet.
    Speaker {
        engine: String::new(),
        colour: StateColour::Grey,
    }
}

/// The longest name the greeting says (`Get-CleanPlayerName`).
pub const PLAYER_NAME_MAX: usize = 24;

/// `Get-CleanPlayerName`: the name as Kafka will say it, one line of at most [`PLAYER_NAME_MAX`]
/// characters. Curly quotes become a plain apostrophe; the marks that mean something in a spoken line go:
/// `{skull}` raid icons, `[item]` links, `<tags>`, double quotes and control characters. Spaces collapse to
/// one. Unlike the WPF app, an empty name stays empty (the greeting then says "Hi there") rather than
/// falling back to a fixed name, and the cut never splits a character.
pub fn clean_player_name(raw: &str) -> String {
    let quoted: String = raw
        .chars()
        .map(|c| match c {
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{00B4}' | '`' => '\'',
            c => c,
        })
        .collect();
    // `\{[^}]*\}|\[[^\]]*\]|<[^>]*>` -> a space: an opener up to its first closer.
    let chars: Vec<char> = quoted.chars().collect();
    let mut spans = String::with_capacity(quoted.len());
    let mut i = 0;
    while i < chars.len() {
        let closer = match chars[i] {
            '{' => Some('}'),
            '[' => Some(']'),
            '<' => Some('>'),
            _ => None,
        };
        if let Some(end) = closer.and_then(|c| chars[i + 1..].iter().position(|&x| x == c)) {
            spans.push(' ');
            i += end + 2;
        } else {
            spans.push(chars[i]);
            i += 1;
        }
    }
    // `[\x00-\x1F\x7F{}\[\]<>"]` goes, then runs of white space are one space.
    let kept: String = spans
        .chars()
        .filter(|&c| !(c <= '\u{1F}' || c == '\u{7F}' || "{}[]<>\"".contains(c)))
        .collect();
    let out = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(&out, PLAYER_NAME_MAX).trim_end().to_string()
}

/// What the footer says about WoW and the last line the bridge spoke (`Read-BridgeSummary`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BridgeSummary {
    /// "WoW: voice loaded" while a WoW that is running has the bridge loaded, "WoW: waiting" otherwise.
    pub wow: String,
    /// "Last: none yet", or "Last: Kafka (12:34)" / "Last: Backup (12:34)" by the player's own clock.
    pub last: String,
}

/// What the bridge's log (`%LOCALAPPDATA%\KafkaTTS\bridge.log`) holds for the footer. Its lines are
/// `HH:MM:SSZ [process id] words`, in UTC: one as a program loads the voice, naming the program, then one for every
/// line said.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BridgeLog {
    /// The newest line said: who said it, and when, in minutes of the UTC day.
    last: Option<(&'static str, i32)>,
    /// The processes that may be WoW's: all that wrote here, but those that named another program.
    wow: Vec<u32>,
}

/// The bridge cuts its log back once it is past 1 MB: this much from its end is all of it.
const BRIDGE_LOG_MAX: u64 = 2 * 1024 * 1024;
const DAY_MINUTES: i32 = 24 * 60;

impl BridgeLog {
    /// Reads the log. No log (WoW never spoke) holds nothing.
    pub fn read(log: &std::path::Path) -> BridgeLog {
        use std::io::{Read, Seek, SeekFrom};
        let mut bytes = Vec::new();
        if let Ok(mut file) = std::fs::File::open(log) {
            let len = file.metadata().map(|m| m.len()).unwrap_or(0);
            let from = len.saturating_sub(BRIDGE_LOG_MAX);
            if file.seek(SeekFrom::Start(from)).is_ok() {
                let _ = file.take(BRIDGE_LOG_MAX).read_to_end(&mut bytes);
            }
        }
        BridgeLog::parse(&String::from_utf8_lossy(&bytes))
    }

    /// What the log's text holds, oldest line first. A line cut short at the start says nothing.
    pub fn parse(text: &str) -> BridgeLog {
        let mut last = None;
        // Each process that wrote, and whether it is WoW by the newest program it named (Windows gives a number again)
        let mut wrote: BTreeMap<u32, Option<bool>> = BTreeMap::new();
        for line in text.lines().rev() {
            let Some((minute, words)) = stamped(line) else { continue };
            if let Some(process) = process_of(words) {
                let named = wrote.entry(process).or_default();
                if named.is_none() {
                    *named = loaded_into(words).map(crate::wow::is_wow_exe);
                }
            }
            if last.is_none() && says_a_line(words) {
                // (told after the line itself, which stands in quotes and may hold these words too)
                let how = words.rsplit('"').next().unwrap_or_default();
                let backup = how.to_ascii_lowercase().contains("fallback voice");
                last = Some((if backup { "Backup" } else { "Kafka" }, minute));
            }
        }
        // One that named nothing has spoken since before the log was last cut: hours of lines, which is a game's
        let wow = wrote
            .into_iter()
            .filter_map(|(process, wow)| wow.unwrap_or(true).then_some(process))
            .collect();
        BridgeLog { last, wow }
    }

    /// The footer's words. `utc_offset`: how many minutes the player's clock is ahead of UTC. `running`: the process
    /// ids of the WoWs that run now (asked for only when the log has one that may be).
    pub fn summary(&self, utc_offset: i32, running: impl FnOnce() -> Vec<u32>) -> BridgeSummary {
        let loaded = !self.wow.is_empty() && running().iter().any(|process| self.wow.contains(process));
        BridgeSummary {
            wow: if loaded { "WoW: voice loaded" } else { "WoW: waiting" }.into(),
            last: self.last.map_or_else(
                || "Last: none yet".into(),
                |(who, minute)| {
                    let local = (minute + utc_offset).rem_euclid(DAY_MINUTES);
                    format!("Last: {who} ({:02}:{:02})", local / 60, local % 60)
                },
            ),
        }
    }
}

/// A log line's time, in minutes of its UTC day, and its words after that: `^\d\d:\d\d:\d\dZ`.
fn stamped(line: &str) -> Option<(i32, &str)> {
    let b = line.as_bytes().first_chunk::<9>()?;
    let two = |at: usize| {
        let (tens, ones) = (b[at], b[at + 1]);
        (tens.is_ascii_digit() && ones.is_ascii_digit()).then(|| i32::from(tens - b'0') * 10 + i32::from(ones - b'0'))
    };
    let (hours, minutes, _) = (two(0)?, two(3)?, two(6)?);
    (b[2] == b':' && b[5] == b':' && b[8].eq_ignore_ascii_case(&b'Z')).then(|| (hours * 60 + minutes, &line[9..]))
}

/// The process that wrote a line: ` [1234] ...`.
fn process_of(words: &str) -> Option<u32> {
    words.trim_start().strip_prefix('[')?.split_once(']')?.0.parse().ok()
}

/// The program a line says the voice was loaded into, by its file name (`... loaded into C:\...\Wow.exe`). By the file
/// name: the app's own speak mode loads the voice too, and its path may hold "wow" (a `D:\WoW\` install). Not the
/// words of a line that was said, which stand in quotes.
fn loaded_into(words: &str) -> Option<&str> {
    let (before, path) = words.split_once("loaded into ")?;
    if before.contains('"') {
        return None;
    }
    path.trim_end().rsplit(['\\', '/']).next()
}

/// `said\s+"([^"]*)"` (any case): whether a line says that a line was said.
fn says_a_line(words: &str) -> bool {
    let lower = words.to_ascii_lowercase();
    lower.match_indices("said").any(|(at, said)| {
        let rest = &lower[at + said.len()..];
        let quoted = rest.trim_start();
        quoted.len() < rest.len() && quoted.starts_with('"') && quoted[1..].contains('"')
    })
}

/// `Format-EtaText`: how long until the model is loaded, in words.
pub fn eta_text(health: Option<&Value>) -> String {
    let Some(h) = health else { return "a few minutes".into() };
    let loading_s = h.get("loading_s").and_then(number);
    let last_load_s = h.get("last_load_s").and_then(number);
    if let (Some(loading), Some(last)) = (loading_s, last_load_s) {
        let left = (last - loading).max(0.0);
        if left < 45.0 {
            return "less than a minute".into();
        }
        let mins = ((left / 60.0).round_ties_even() as i64).max(1);
        if mins == 1 {
            return "about 1 minute".into();
        }
        return format!("about {mins} minutes");
    }
    if loading_s.is_some_and(|s| s >= 120.0) {
        return "just a few more minutes".into();
    }
    "a few minutes".into()
}

/// `Format-GreetingLine`: the greeting card's line for `who`.
pub fn greeting(health: Option<&Value>, who: &str) -> String {
    let Some(h) = health else {
        return format!(
            "Hi {who}, the TTS server is not running yet. Click Start server at the top, or wait a moment for it to warm up."
        );
    };
    let st = text(h.get("state"));
    if st.eq_ignore_ascii_case("ready") {
        return format!(
            "Hi {who}, I've been waiting for you. This is the real Kafka using a bridge and not Piper, ready to use with World of Warcraft."
        );
    }
    if st.eq_ignore_ascii_case("loading") {
        return format!(
            "Hi {who}, take your time, relax, and the TTS server will be on in {}.",
            eta_text(health)
        );
    }
    if st.eq_ignore_ascii_case("idle") {
        // (SoVITS says it herself when she is back in time.)
        let says = if is_piper(h.get("voice")) && !speaks_with_sovits(h) {
            "; Piper says that one"
        } else {
            ""
        };
        let freed = if runs(health) == Runs::Card {
            " so your graphics card has its memory back"
        } else {
            ""
        };
        return format!("Hi {who}, my voice model is resting{freed}. The next line wakes it{says}.");
    }
    // An error: the TTS server answered, so it runs, and its Piper voice covers unless that failed too. The error's
    // own words are for the logs and the state line; this line is also read aloud.
    let Some(err) = h.get("error").filter(|v| truthy(v)) else {
        return format!("Hi {who}, take your time, relax, and the TTS server will be on in a few minutes.");
    };
    let piper = is_piper(h.get("voice"));
    if let Some(secs) = restart_seconds(&text(Some(err))) {
        let mins = secs.div_ceil(60).max(1);
        let unit = if mins == 1 { "minute" } else { "minutes" };
        let what = if piper {
            "my real voice stopped, so my Piper voice is covering"
        } else {
            "my voice stopped"
        };
        return format!("Hi {who}, {what}. It tries again in about {mins} {unit}.");
    }
    let what = if piper {
        "my real voice could not load, so my Piper voice is covering"
    } else {
        "my voice could not load"
    };
    format!(
        "Hi {who}, {what}. Click Restart at the bottom left of this window to try again, or run Kafka Doctor on the Health tab."
    )
}

/// `Get-TrayTip`: the tray icon's tip (Windows takes at most 63 characters). It names the TTS server's state, not
/// the app (owner, 2026-12-15: "the tray says TTS server"); the window and taskbar keep the app's name.
pub fn tray_tip(colour: StateColour, health: Option<&Value>) -> String {
    let state_is = |want: &str| health.is_some_and(|h| text(h.get("state")).eq_ignore_ascii_case(want));
    let tip = match colour {
        StateColour::Green => "TTS server ready",
        StateColour::Amber if state_is("idle") && runs(health) != Runs::Card => "TTS server resting",
        StateColour::Amber if state_is("idle") => "TTS server resting, VRAM free",
        StateColour::Amber if state_is("loading") && health.is_some_and(|h| is_piper(h.get("voice"))) => {
            "TTS server loading, Piper speaks"
        }
        StateColour::Amber if state_is("loading") => "TTS server loading",
        StateColour::Amber => "TTS server on the Piper backup",
        StateColour::Red if health.is_none() => "TTS server offline",
        StateColour::Red => "TTS server has a problem",
        StateColour::Grey => "Checking the TTS server",
    };
    truncate_chars(tip, crate::tray::MAX_TIP_CHARS)
}

/// Whether her Piper voice is the one that answers now, by `/health`'s `voice`. It is ready a second or two after the
/// server, and never when its files are gone.
fn is_piper(voice: Option<&Value>) -> bool {
    text(voice).eq_ignore_ascii_case("piper")
}

/// The seconds in "... starting it again in 40 s" (`-match 'starting it again in (\d+)\s*s'`, any case).
fn restart_seconds(err: &str) -> Option<u64> {
    let lower = err.to_ascii_lowercase();
    let needle = "starting it again in ";
    let mut from = 0;
    while let Some(at) = lower[from..].find(needle) {
        let start = from + at + needle.len();
        let digits: String = lower[start..].chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            let after = lower[start + digits.len()..].trim_start();
            if after.starts_with('s') {
                return Some(digits.parse::<u64>().unwrap_or(u64::MAX));
            }
        }
        from = start;
    }
    None
}

/// A JSON value as PowerShell's `"$value"` writes it: strings as they are, numbers in their shortest
/// form, `true`/`false` as `True`/`False`, null as nothing.
pub(crate) fn text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => if *b { "True" } else { "False" }.into(),
        Some(Value::Number(n)) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) => i.to_string(),
            (None, Some(f)) => ps_number(f),
            _ => n.to_string(),
        },
        Some(other) => other.to_string(),
    }
}

/// PowerShell's truthiness for a JSON value: null, false, 0, "" and an empty list are false.
pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(_) => true,
    }
}

/// A number, or a string that reads as one (`[double]"2.5"`).
pub(crate) fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

/// `[Math]::Round(x, digits)`: half to even.
pub(crate) fn round_half_even(x: f64, digits: i32) -> f64 {
    let scale = 10f64.powi(digits);
    (x * scale).round_ties_even() / scale
}

/// A double as PowerShell writes it in a string: `2.4`, `2`, `12.5`.
pub(crate) fn ps_number(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const WHO: &str = "Player";

    fn status(h: Value) -> LiveStatus {
        live_status(Some(&h), 41729, WHO)
    }

    #[test]
    fn offline() {
        let s = live_status(None, 41729, WHO);
        assert_eq!(s.colour, StateColour::Red);
        assert_eq!(s.state, "offline");
        assert_eq!(s.state_line, "TTS server offline (port 41729)");
        assert_eq!(s.stats_line, "Qwen 0  \u{b7}  Piper 0");
        assert_eq!(s.server_button, "Start");
        assert!(!s.online);
        assert_eq!(s.tray_tip, "TTS server offline");
        assert_eq!(
            s.greeting,
            "Hi Player, the TTS server is not running yet. Click Start server at the top, or wait a moment for it to warm up."
        );
    }

    #[test]
    fn ready_with_speed_cache_and_counts() {
        // The WPF app's own preview answer for green ($PreviewState 'green').
        let s = status(
            json!({"state": "ready", "backend": "faster-qwen3-tts", "speed": 1.7, "voice": "qwen",
            "lines": 18, "cache_hits": 5, "lines_by_voice": {"qwen": 18, "piper": 1}}),
        );
        assert_eq!(s.colour, StateColour::Green);
        assert_eq!(s.colour.theme_key(), "ThemeAccent");
        assert_eq!(s.state_line, "Qwen3-TTS 1.7B Ready  \u{b7}  1.7x realtime");
        assert_eq!(s.stats_line, "Qwen 18  \u{b7}  Piper 1  \u{b7}  Cache 5");
        assert_eq!(s.server_button, "Restart");
        assert_eq!(s.tray_tip, "TTS server ready");
        assert!(s.greeting.starts_with("Hi Player, I've been waiting for you."));
    }

    #[test]
    fn ready_rounds_half_to_even_and_names_the_model_and_download() {
        let s = status(json!({"state": "READY", "speed": 2.25, "model_name": "LuxTTS Turbo",
            "downloading_model": {"id": "qwen-0.6b", "name": "Qwen3-TTS 0.6B", "pct": 42}}));
        assert_eq!(
            s.state_line,
            "LuxTTS Turbo Ready  \u{b7}  2.2x realtime  \u{b7}  Downloading Qwen3-TTS 0.6B 42%"
        );
        assert_eq!(
            status(json!({"state": "ready", "speed": 2.0})).state_line,
            "Qwen3-TTS 1.7B Ready  \u{b7}  2x realtime"
        );
        assert_eq!(
            status(json!({"state": "ready", "speed": 2.41})).state_line,
            "Qwen3-TTS 1.7B Ready  \u{b7}  2.4x realtime"
        );
        // speed 0 (nothing spoken yet) shows no speed
        assert_eq!(
            status(json!({"state": "ready", "speed": 0})).state_line,
            "Qwen3-TTS 1.7B Ready"
        );
    }

    #[test]
    fn loading_is_amber_with_an_eta() {
        // The WPF app's preview answer for amber.
        let s = status(
            json!({"state": "loading", "voice": "piper", "loading_s": 12, "last_load_s": 28, "lines": 2,
            "lines_by_voice": {"qwen": 0, "piper": 2}}),
        );
        assert_eq!(s.colour, StateColour::Amber);
        assert_eq!(
            s.state_line,
            "Piper Backup Active  \u{b7}  Loading Qwen3-TTS 1.7B (less than a minute)"
        );
        assert_eq!(s.stats_line, "Qwen 0  \u{b7}  Piper 2");
        assert_eq!(s.tray_tip, "TTS server loading, Piper speaks");
        assert_eq!(
            s.greeting,
            "Hi Player, take your time, relax, and the TTS server will be on in less than a minute."
        );
    }

    #[test]
    fn eta_words() {
        let eta = |v: Value| eta_text(Some(&v));
        assert_eq!(eta_text(None), "a few minutes");
        assert_eq!(eta(json!({})), "a few minutes");
        assert_eq!(eta(json!({"loading_s": 31, "last_load_s": 96})), "about 1 minute");
        assert_eq!(eta(json!({"loading_s": 0, "last_load_s": 44.9})), "less than a minute");
        assert_eq!(eta(json!({"loading_s": 0, "last_load_s": 90})), "about 2 minutes"); // 1.5 -> 2 (half to even)
        assert_eq!(eta(json!({"loading_s": 0, "last_load_s": 150})), "about 2 minutes"); // 2.5 -> 2
        assert_eq!(eta(json!({"loading_s": 0, "last_load_s": 210})), "about 4 minutes"); // 3.5 -> 4
        assert_eq!(eta(json!({"loading_s": 300, "last_load_s": 96})), "less than a minute");
        assert_eq!(
            eta(json!({"loading_s": 120, "last_load_s": null})),
            "just a few more minutes"
        );
        assert_eq!(eta(json!({"loading_s": 119})), "a few minutes");
    }

    fn sovits(state: &str, device: &str, status: Value) -> Value {
        json!({"state": state, "model_id": "sovits-v2pro:0a1b2c3d4e5f", "model_name": "GPT-SoVITS v2 Pro",
            "backend": format!("sovits-v2pro{device}"), "voice": "qwen", "worker": {"pid": 1, "starts": 1, "status": status}})
    }

    #[test]
    fn the_voice_card_says_where_she_runs_and_why() {
        let card = |h: &Value| {
            let c = voice_card(Some(h), Some("NVIDIA GeForce RTX 3070 Ti"));
            (c.title, c.text)
        };
        let on_card = sovits("ready", " (DirectML)", Value::Null);
        assert_eq!(runs(Some(&on_card)), Runs::Card);
        assert_eq!(card(&on_card).1, "GPT-SoVITS v2 Pro on NVIDIA GeForce RTX 3070 Ti");

        let slow = "DirectML: ONNX Runtime: too slow: 1.40 s of work for a second of speech";
        let on_processor = sovits("ready", " (CPU)", json!(slow));
        assert_eq!(
            card(&on_processor),
            (
                "Kafka (CPU)".into(),
                "GPT-SoVITS v2 Pro on the processor: the card is too slow for it".into()
            )
        );
        // Not an error: blue and ready.
        assert_eq!(
            live_status(Some(&on_processor), 41729, "there").colour,
            StateColour::Green
        );
        let words = live_status(Some(&on_processor), 41729, "there");
        assert!(
            words.sovits && words.stats_line.starts_with("Kafka 0"),
            "{}",
            words.stats_line
        );
        let stats = crate::sysstats::system_stats(
            None,
            Some(&crate::sysstats::GpuReading {
                name: "NVIDIA GeForce RTX 3070 Ti".into(),
                busy_pct: None,
                used_bytes: None,
                total_bytes: None,
            }),
            Some(&on_processor),
        );
        assert!(stats.model.on_processor);
        assert!(!serde_json::to_string(&stats).unwrap().contains("RTX"), "{stats:?}");
        // A driver's own words may hold a path, and stay in the log.
        let path = json!("DirectML: ONNX Runtime: Load model from D:\\Koaxia voices\\hers\\vits.onnx failed");
        assert!(
            card(&sovits("ready", " (CPU)", path))
                .1
                .ends_with("the card could not be used")
        );

        // The engine's own words (app/sovits: pick.rs, gpt.rs, engine.rs) for a card that loaded the voice and spoke.
        for (said, why) in [
            (
                "slower than the processor: 0.60 s of work for a second of speech, not 0.45",
                "the processor is faster",
            ),
            ("the GPT gave values that are not numbers", "the card spoke it wrong"),
            ("it said the test line without a sound", "the card spoke it wrong"),
            ("the sound graph gave invalid samples", "the card spoke it wrong"),
        ] {
            let h = sovits("ready", " (CPU)", json!(format!("DirectML: ONNX Runtime: {said}")));
            assert!(card(&h).1.ends_with(why), "{said}");
        }

        // A server that does not say: no card is named.
        let silent = sovits("ready", "", Value::Null);
        assert_eq!(card(&silent), ("Kafka".into(), "GPT-SoVITS v2 Pro".into()));
        assert_eq!(on_the_processor(Some(&silent)), "It runs on the processor.");
        // Every other model reads as before, and so does no server.
        let qwen = json!({"state": "ready", "backend": "qwen3-tts", "model_name": "Qwen3-TTS 1.7B"});
        assert_eq!(card(&qwen).1, "Qwen3-TTS 1.7B on NVIDIA GeForce RTX 3070 Ti");
        let none = voice_card(None, None);
        assert_eq!(
            (none.title.as_str(), none.text.as_str()),
            ("Kafka (GPU)", "Kafka's neural voice on the GPU")
        );
    }

    #[test]
    fn a_resting_sovits_says_nothing_of_vram() {
        let resting = json!({"state": "idle", "parked": true, "model_id": "sovits-v2pro:0a1b2c3d4e5f",
            "model_name": "GPT-SoVITS v2 Pro", "voice": "piper"});
        let s = live_status(Some(&resting), 41729, "there");
        assert_eq!(
            s.state_line,
            "GPT-SoVITS v2 Pro Resting  \u{b7}  the next line wakes it"
        );
        assert_eq!(s.tray_tip, "TTS server resting");
        assert!(!s.greeting.contains("graphics card"), "{}", s.greeting);
        assert_eq!(voice_card(Some(&resting), Some("RTX")).title, "Kafka");
    }

    #[test]
    fn idle_is_resting() {
        let s = status(json!({"state": "idle", "voice": "piper", "model_name": "Qwen3-TTS 1.7B"}));
        assert_eq!(s.colour, StateColour::Amber);
        assert_eq!(
            s.state_line,
            "Qwen3-TTS 1.7B Resting  \u{b7}  VRAM free, the next line wakes it"
        );
        assert_eq!(s.tray_tip, "TTS server resting, VRAM free");
        assert_eq!(
            s.greeting,
            "Hi Player, my voice model is resting so your graphics card has its memory back. The next line wakes it; Piper says that one."
        );
        // Without her Piper voice the backup voice says it.
        let s = status(json!({"state": "idle", "voice": "none"}));
        assert_eq!(
            s.greeting,
            "Hi Player, my voice model is resting so your graphics card has its memory back. The next line wakes it."
        );
    }

    #[test]
    fn error_with_piper_up_is_amber() {
        let s = status(
            json!({"state": "error", "error": "CUDA out of memory while loading Qwen3-TTS; starting it again in 40 s",
            "voice": "piper", "lines_by_voice": {"qwen": 0, "piper": 9}}),
        );
        assert_eq!(s.colour, StateColour::Amber);
        assert_eq!(s.state_line, "Kafka Piper CPU Backup Active");
        assert_eq!(s.tray_tip, "TTS server on the Piper backup");
        assert_eq!(s.stats_line, "Qwen 0  \u{b7}  Piper 9");
        assert_eq!(
            s.greeting,
            "Hi Player, my real voice stopped, so my Piper voice is covering. It tries again in about 1 minute."
        );
    }

    #[test]
    fn error_with_no_voice_is_red() {
        let s = status(json!({"state": "error", "error": "no GPU", "voice": "none"}));
        assert_eq!(s.colour, StateColour::Red);
        assert_eq!(s.state_line, "TTS server issue: no GPU");
        assert_eq!(s.server_button, "Restart");
        assert_eq!(s.tray_tip, "TTS server has a problem");
        assert_eq!(
            s.greeting,
            "Hi Player, my voice could not load. Click Restart at the bottom left of this window to try again, or run Kafka Doctor on the Health tab."
        );

        let s = status(json!({"state": "starting", "voice": "none"}));
        assert_eq!(s.state_line, "TTS server issue: warming up");
        assert_eq!(
            s.greeting,
            "Hi Player, take your time, relax, and the TTS server will be on in a few minutes."
        );

        let s = status(json!({"error": "Starting It Again In 125s"}));
        assert_eq!(
            s.greeting,
            "Hi Player, my voice stopped. It tries again in about 3 minutes."
        );
    }

    #[test]
    fn line_counts() {
        // lines_by_voice wins; without it, lines are Qwen's.
        assert_eq!(
            status(json!({"state": "ready", "lines": 7})).stats_line,
            "Qwen 7  \u{b7}  Piper 0"
        );
        assert_eq!(
            status(json!({"state": "ready", "lines": 7, "lines_by_voice": {"piper": 3}})).stats_line,
            "Qwen 0  \u{b7}  Piper 3"
        );
        assert_eq!(
            status(json!({"state": "ready", "lines": 7, "lines_by_voice": null})).stats_line,
            "Qwen 7  \u{b7}  Piper 0"
        );
        assert_eq!(
            status(json!({"state": "ready", "cache_hits": 0})).stats_line,
            "Qwen 0  \u{b7}  Piper 0"
        );
    }

    #[test]
    fn checking_is_grey() {
        let s = checking(WHO);
        assert_eq!(s.colour, StateColour::Grey);
        assert_eq!(s.state_line, "Checking TTS server...");
        assert_eq!(s.tray_tip, "Checking the TTS server");
    }

    #[test]
    fn a_loading_voice_names_piper_only_when_piper_speaks() {
        let s = status(json!({"state": "loading", "voice": "none", "loading_s": 1, "last_load_s": 28}));
        assert_eq!(s.state_line, "Loading Qwen3-TTS 1.7B (less than a minute)");
        assert_eq!(s.tray_tip, "TTS server loading");
        let s = status(json!({"state": "loading", "voice": "piper", "loading_s": 3, "last_load_s": 28}));
        assert_eq!(
            s.state_line,
            "Piper Backup Active  \u{b7}  Loading Qwen3-TTS 1.7B (less than a minute)"
        );
        assert_eq!(s.tray_tip, "TTS server loading, Piper speaks");
    }

    #[test]
    fn tray_tip_fits_windows() {
        for colour in [
            StateColour::Green,
            StateColour::Amber,
            StateColour::Red,
            StateColour::Grey,
        ] {
            assert!(tray_tip(colour, Some(&json!({"state": "idle"}))).chars().count() <= 63);
        }
        assert_eq!(truncate_chars(&"x".repeat(80), 63).len(), 63);
    }

    #[test]
    fn speaker_names_the_voice_that_answers() {
        let sp = |v: Value| speaker(Some(&v));
        assert_eq!(
            speaker(None),
            Speaker {
                engine: "Backup voice".into(),
                colour: StateColour::Red
            }
        );
        assert_eq!(
            sp(json!({"state": "ready", "voice": "qwen"})),
            Speaker {
                engine: "Qwen3-TTS 1.7B".into(),
                colour: StateColour::Green
            }
        );
        assert_eq!(
            sp(json!({"state": "Ready", "model_name": "LuxTTS Turbo"})).engine,
            "LuxTTS Turbo"
        );
        assert_eq!(sp(json!({"state": "ready", "model_name": ""})).engine, "Qwen3-TTS 1.7B");
        for st in ["loading", "idle", "error"] {
            assert_eq!(
                sp(json!({"state": st, "voice": "PIPER"})),
                Speaker {
                    engine: "Piper CPU".into(),
                    colour: StateColour::Amber
                }
            );
        }
        // A server with no voice: the line still goes to the bridge, which names nothing yet.
        assert_eq!(
            sp(json!({"state": "error", "voice": "none"})),
            Speaker {
                engine: String::new(),
                colour: StateColour::Grey
            }
        );
        assert_eq!(live_status(None, 1, WHO).speaker.engine, "Backup voice");
        assert_eq!(checking(WHO).speaker.colour, StateColour::Grey);
        assert_eq!(
            serde_json::to_value(speaker(None)).unwrap(),
            json!({"engine": "Backup voice", "colour": "red"})
        );
    }

    #[test]
    fn player_names_are_cleaned_as_the_wpf_app_does() {
        assert_eq!(clean_player_name("Arthas"), "Arthas");
        assert_eq!(clean_player_name("  Jaina   Proudmoore \t"), "Jaina Proudmoore");
        // Curly quotes and backticks are apostrophes; double quotes go.
        assert_eq!(clean_player_name("Ma\u{2019}ev"), "Ma'ev");
        assert_eq!(clean_player_name("`Zul\u{00B4}jin\u{2018}"), "'Zul'jin'");
        assert_eq!(clean_player_name("\"Thrall\""), "Thrall");
        // Raid icons, item links and tags are spoken marks: they go with what is inside them.
        assert_eq!(clean_player_name("{skull}Varian"), "Varian");
        assert_eq!(clean_player_name("Anduin[Ashbringer]Wrynn"), "Anduin Wrynn");
        assert_eq!(clean_player_name("<b>Sylvanas</b>"), "Sylvanas");
        assert_eq!(clean_player_name("a[b{c]d}e"), "a de");
        // A lone opener or closer is only a mark.
        assert_eq!(clean_player_name("Tyr{ande"), "Tyrande");
        assert_eq!(clean_player_name("Il]lidan>"), "Illidan");
        // Control characters and new lines go; the name is one line.
        assert_eq!(clean_player_name("Uth\u{7}er\r\nthe\u{7F}Light"), "UthertheLight");
        assert_eq!(clean_player_name("Kel\nThuzad"), "KelThuzad");
        // At most 24 characters, cut without a trailing space or a split character.
        assert_eq!(
            clean_player_name("Bolvar Fordragon the Lich King"),
            "Bolvar Fordragon the Lic"
        );
        assert_eq!(
            clean_player_name("aaaaaaaaaaaaaaaaaaaaaaa bcd"),
            "aaaaaaaaaaaaaaaaaaaaaaa"
        );
        assert_eq!(clean_player_name(&"\u{00E9}".repeat(30)).chars().count(), 24);
        assert_eq!(clean_player_name(&"\u{1F600}".repeat(30)).chars().count(), 24);
        // Nothing left: empty (the greeting then says "there").
        assert_eq!(clean_player_name(""), "");
        assert_eq!(clean_player_name(" {star} [x] <y> \"\" "), "");
    }

    const WOW: &str =
        "Kafka voice engine (source 3cba43be95cca441) loaded into C:\\Games\\World of Warcraft\\_retail_\\Wow.exe";

    /// The footer for a log, with the WoWs that run (by process id) and a clock on UTC.
    fn footer(lines: &[&str], running: &[u32]) -> BridgeSummary {
        BridgeLog::parse(&lines.join("\r\n")).summary(0, || running.to_vec())
    }

    #[test]
    fn the_footer_says_who_spoke_last() {
        let none = footer(&[], &[100]);
        assert_eq!(
            (none.wow.as_str(), none.last.as_str()),
            ("WoW: waiting", "Last: none yet")
        );

        let load = format!("09:00:01Z [100] {WOW}");
        let log = [
            load.as_str(),
            "09:00:05Z [100] said \"Hello there\" in 1.2s (first audio after 300ms, 1.1 s of speech)",
            "09:14:59Z [100] server unavailable (refused): said \"Pull in 3\" with the fallback voice",
            "09:15:00Z [100] something else",
        ];
        assert_eq!(footer(&log, &[100]).last, "Last: Backup (09:14)");
        assert_eq!(footer(&log[..2], &[100]).last, "Last: Kafka (09:00)");
        for line in [
            "09:00:05Z [1] SAID   \"x\" ok",
            "09:00:05Z [1] said \"she said pull\" in 1s",
            "09:00:05Z [1] no server (he said so): said \"x\" in 1s",
            "09:00:05Z [1] said \"that was the fallback voice\" in 1s",
        ] {
            assert_eq!(footer(&[line], &[]).last, "Last: Kafka (09:00)", "{line}");
        }
        // Not a said line: no stamp, no space after "said", no closing quote, or "not said" with no quote.
        for line in [
            "said \"x\"",
            "9:00:05Z said \"x\"",
            "09:00:05Z said\"x\"",
            "09:00:05Z said \"x",
            "09:00:05Z no fallback voice set: \"x\" not said",
        ] {
            assert_eq!(footer(&[line], &[]).last, "Last: none yet", "{line}");
        }
    }

    #[test]
    fn the_last_line_is_timed_by_the_players_clock() {
        let at = |line: &str, utc_offset: i32| BridgeLog::parse(line).summary(utc_offset, Vec::new).last;
        let line = "21:47:09Z [1] said \"Hi\" in 1s";
        assert_eq!(at(line, 0), "Last: Kafka (21:47)");
        assert_eq!(at(line, 60), "Last: Kafka (22:47)", "British Summer Time");
        assert_eq!(at(line, -8 * 60), "Last: Kafka (13:47)", "Los Angeles");
        assert_eq!(at(line, 5 * 60 + 30), "Last: Kafka (03:17)", "India, past midnight");
        assert_eq!(
            at("00:10:00Z [1] said \"Hi\" in 1s", -5 * 60),
            "Last: Kafka (19:10)",
            "the evening before"
        );
        assert_eq!(
            at("99:99:99Z [1] said \"Hi\" in 1s", 0),
            "Last: Kafka (04:39)",
            "nonsense breaks nothing"
        );
    }

    #[test]
    fn wow_has_the_voice_while_the_wow_that_loaded_it_runs() {
        let load = format!("09:00:01Z [100] {WOW}");
        let loaded = |lines: &[&str], running: &[u32]| footer(lines, running).wow == "WoW: voice loaded";
        assert!(loaded(&[&load], &[100]));
        assert!(!loaded(&[&load], &[]), "WoW was closed");
        assert!(
            !loaded(&[&load], &[101]),
            "WoW was started again and has not asked for the voice yet"
        );
        assert!(loaded(&[&load], &[7, 100]), "one of two WoWs");
        assert!(loaded(&["09:00:01Z [7] loaded into D:\\Games\\WoWClassic.EXE"], &[7]));

        // However many lines were said since: WoW names itself once, when it loads the voice
        let mut raid = vec![load.as_str()];
        raid.extend(std::iter::repeat_n("09:00:02Z [100] said \"Pull in 3\" in 1s", 5000));
        assert!(loaded(&raid, &[100]));
        // and even when that line went with the older half of the log
        assert!(loaded(&raid[1..], &[100]));

        // What someone says in the chat is not the bridge's word
        let chat = [
            "09:00:03Z [100] said \"all loaded into my car\" in 1s",
            "09:00:04Z [100] \"loaded into x\" broke off: y",
        ];
        assert!(loaded(&[load.as_str(), chat[0], chat[1]], &[100]));

        // Another program's: the app's own speak mode (even from a folder named WoW), or a number Windows gave again
        let app = "09:00:01Z [100] Kafka voice engine loaded into D:\\WoW\\KafkaTTS\\Koaxia TTS.exe";
        assert!(!loaded(&[app], &[100]));
        assert!(!loaded(
            &["09:00:01Z [100] loaded into D:\\WoW\\WowLauncher.exe"],
            &[100]
        ));
        assert!(!loaded(&[&load, app], &[100]), "the newest program with that number");
        assert!(loaded(&[app, &load], &[100]));
        // A line without a process, or not the bridge's
        assert!(!loaded(
            &["09:00:01Z loaded into Wow.exe", "[100] loaded into Wow.exe", "x"],
            &[100]
        ));
    }

    #[test]
    fn running_wows_are_only_asked_for_when_the_log_has_one() {
        let app = "09:00:01Z [100] Kafka voice engine loaded into C:\\Program Files\\Koaxia TTS\\Koaxia TTS.exe";
        for log in ["", app] {
            let s = BridgeLog::parse(log).summary(0, || panic!("asked for the running programs: {log}"));
            assert_eq!(s.wow, "WoW: waiting");
        }
    }

    #[test]
    fn the_bridge_log_is_read_from_its_file() {
        let dir = std::env::temp_dir().join(format!("kafka-bridge-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("bridge.log");
        assert_eq!(BridgeLog::read(&log), BridgeLog::default(), "no log");
        // As long as the bridge lets it get, with WoW's own line at its start
        let mut text = format!("09:00:01Z [100] {WOW}\r\n");
        text.push_str(&"09:00:02Z [100] said \"Alles klar, los geht's\" in 1.2s\r\n".repeat(21_000));
        text.push_str("21:47:09Z [100] said \"Hi\" in 1s\r\n");
        assert!(text.len() > 1024 * 1024);
        std::fs::write(&log, &text).unwrap();
        let s = BridgeLog::read(&log).summary(0, || vec![100]);
        assert_eq!(
            (s.wow.as_str(), s.last.as_str()),
            ("WoW: voice loaded", "Last: Kafka (21:47)")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn colours_serialise_as_ring_names() {
        assert_eq!(serde_json::to_value(StateColour::Amber).unwrap(), json!("amber"));
        let s = serde_json::to_value(live_status(None, 1, WHO)).unwrap();
        assert_eq!(s["colour"], "red");
    }
}

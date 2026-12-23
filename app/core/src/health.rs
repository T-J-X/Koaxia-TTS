//! `GET /health` -> what the app shows: the state colour, the status line, the line counts, the greeting
//! and the tray tip. A port of `Update-LiveStatus`, `Format-EtaText`, `Format-GreetingLine` and
//! `Get-TrayTip` in `install/helper-ui.ps1`, word for word. With them, what the Voice tab and the footer
//! need: which voice answers a test line ([`speaker`], from `Invoke-SpeakLine`), the player's name as the
//! greeting says it ([`clean_player_name`], `Get-CleanPlayerName`) and what WoW last did
//! ([`bridge_summary`], `Read-BridgeSummary`).
//!
//! PowerShell compares strings without regard to case (`-eq`, `-match`) and rounds half to even
//! (`[Math]::Round`); both are kept here.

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
    /// "Qwen 37  ·  Piper 4", with "  ·  Cache 5" when there were cache hits.
    pub stats_line: String,
    pub qwen_lines: String,
    pub piper_lines: String,
    pub cache_hits: i64,
    pub greeting: String,
    pub tray_tip: String,
    /// "Restart" with a server, "Start" without one.
    pub server_button: String,
    pub online: bool,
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
            state_line = format!("{model} Resting  {DOT}  VRAM free, the next line wakes it");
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
    let mut stats_line = format!("Qwen {qwen_lines}  {DOT}  Piper {piper_lines}");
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
    /// "WoW: waiting", or "WoW: voice loaded" once the bridge was loaded into WoW.
    pub wow: String,
    /// "Last: none yet", or "Last: Kafka (12:34)" / "Last: Backup (12:34)" (the log's UTC time).
    pub last: String,
}

/// How many of the log's last lines are read (`Get-Content -Tail 80`).
pub const BRIDGE_LOG_TAIL: usize = 80;

/// `Read-BridgeSummary` over the bridge log's lines (oldest first; only the last [`BRIDGE_LOG_TAIL`] count).
pub fn bridge_summary(lines: &[&str]) -> BridgeSummary {
    let mut last: Option<String> = None;
    let mut wow = false;
    for line in lines[lines.len().saturating_sub(BRIDGE_LOG_TAIL)..].iter().rev() {
        let lower = line.to_ascii_lowercase();
        if last.is_none()
            && let Some(time) = said_at(line, &lower)
        {
            let who = if lower.contains("fallback voice") {
                "Backup"
            } else {
                "Kafka"
            };
            last = Some(format!("Last: {who} ({time})"));
        }
        wow = wow || loaded_into_wow(&lower);
        if last.is_some() && wow {
            break;
        }
    }
    BridgeSummary {
        wow: if wow { "WoW: voice loaded" } else { "WoW: waiting" }.into(),
        last: last.unwrap_or_else(|| "Last: none yet".into()),
    }
}

/// Reads the bridge's log (`%LOCALAPPDATA%\KafkaTTS\bridge.log`): its last 64 KB are more than 80 lines.
/// No log (WoW never spoke) reads as waiting.
pub fn read_bridge_summary(log: &std::path::Path) -> BridgeSummary {
    use std::io::{Read, Seek, SeekFrom};
    const TAIL_BYTES: u64 = 64 * 1024;
    let mut bytes = Vec::new();
    if let Ok(mut file) = std::fs::File::open(log) {
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let from = len.saturating_sub(TAIL_BYTES);
        if file.seek(SeekFrom::Start(from)).is_ok() {
            let _ = file.take(TAIL_BYTES).read_to_end(&mut bytes);
        }
        if from > 0 {
            // The first line is cut: drop it.
            let start = bytes.iter().position(|&b| b == b'\n').map_or(bytes.len(), |i| i + 1);
            bytes.drain(..start);
        }
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    bridge_summary(&lines)
}

/// `^(\d\d:\d\d):\d\dZ.*said\s+"([^"]*)"` (any case): the line's "HH:MM" when it says a line was said.
/// `lower` is the line in lower case.
fn said_at<'a>(line: &'a str, lower: &str) -> Option<&'a str> {
    let b = line.as_bytes();
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let stamp = digit(0)
        && digit(1)
        && b.get(2) == Some(&b':')
        && digit(3)
        && digit(4)
        && b.get(5) == Some(&b':')
        && digit(6)
        && digit(7)
        && matches!(b.get(8), Some(b'Z' | b'z'));
    if !stamp {
        return None;
    }
    let mut from = 9;
    while let Some(at) = lower[from..].find("said") {
        let rest = &lower[from + at + 4..];
        let quoted = rest.trim_start_matches(|c: char| c.is_whitespace());
        if quoted.len() < rest.len() && quoted.starts_with('"') && quoted[1..].contains('"') {
            return Some(&line[..5]);
        }
        from += at + 4;
    }
    None
}

/// `loaded into .*Wow.*\.exe` (any case), tightened: the exe the bridge was loaded into is one of WoW's by its
/// file name. The app's own speak mode loads the bridge too, and its path may hold "wow" (a `D:\WoW\` install).
/// `lower` is the line in lower case.
fn loaded_into_wow(lower: &str) -> bool {
    lower.find("loaded into ").is_some_and(|at| {
        let path = lower[at + "loaded into ".len()..].trim_end();
        crate::wow::is_wow_exe(path.rsplit(['\\', '/']).next().unwrap_or(path))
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
            "Hi {who}, the TTS server is not running yet. Click Start at the bottom left, or wait a moment for it to warm up."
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
        return format!(
            "Hi {who}, my voice model is resting so your graphics card has its memory back. The next line wakes it; Piper says that one."
        );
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
    format!("Hi {who}, {what}. Click Restart at the bottom left to try again, or run Kafka Doctor on the Health tab.")
}

/// `Get-TrayTip`: the tray icon's tip (Windows takes at most 63 characters). It names the TTS server's state, not
/// the app (owner, 2026-12-15: "the tray says TTS server"); the window and taskbar keep the app's name.
pub fn tray_tip(colour: StateColour, health: Option<&Value>) -> String {
    let state_is = |want: &str| health.is_some_and(|h| text(h.get("state")).eq_ignore_ascii_case(want));
    let tip = match colour {
        StateColour::Green => "TTS server ready",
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
            "Hi Player, the TTS server is not running yet. Click Start at the bottom left, or wait a moment for it to warm up."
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

    #[test]
    fn idle_is_resting() {
        let s = status(json!({"state": "idle", "voice": "piper", "model_name": "Qwen3-TTS 1.7B"}));
        assert_eq!(s.colour, StateColour::Amber);
        assert_eq!(
            s.state_line,
            "Qwen3-TTS 1.7B Resting  \u{b7}  VRAM free, the next line wakes it"
        );
        assert_eq!(s.tray_tip, "TTS server resting, VRAM free");
        assert!(s.greeting.contains("my voice model is resting"));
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
            "Hi Player, my voice could not load. Click Restart at the bottom left to try again, or run Kafka Doctor on the Health tab."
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

    #[test]
    fn bridge_summary_reads_the_newest_lines() {
        let none = bridge_summary(&[]);
        assert_eq!(
            none,
            BridgeSummary {
                wow: "WoW: waiting".into(),
                last: "Last: none yet".into()
            }
        );

        let log = [
            "09:00:01Z [100] Kafka voice 0.12.2 loaded into C:\\Program Files\\World of Warcraft\\_retail_\\Wow.exe",
            "09:00:05Z [100] said \"Hello there\" in 1.2s (first audio after 300ms, 1.1 s of speech)",
            "09:14:59Z [100] server unavailable (refused): said \"Pull in 3\" with the fallback voice",
            "09:15:00Z [100] something else",
        ];
        let s = bridge_summary(&log);
        assert_eq!(s.wow, "WoW: voice loaded");
        assert_eq!(s.last, "Last: Backup (09:14)");

        let s = bridge_summary(&log[..2]);
        assert_eq!(s.last, "Last: Kafka (09:00)");

        // Not a said line: no stamp, no space after "said", no closing quote, or "not said" with no quote.
        for line in [
            "said \"x\"",
            "9:00:05Z said \"x\"",
            "09:00:05Z said\"x\"",
            "09:00:05Z said \"x",
            "09:00:05Z no fallback voice set: \"x\" not said",
        ] {
            assert_eq!(bridge_summary(&[line]).last, "Last: none yet", "{line}");
        }
        assert_eq!(
            bridge_summary(&["09:00:05Z [1] SAID   \"x\" ok"]).last,
            "Last: Kafka (09:00)"
        );
        // The app's own speak mode loading the voice is not WoW, even from a folder named WoW.
        let app = "09:00:01Z [7] Kafka voice 0.12.2 loaded into D:\\WoW\\KafkaTTS\\True Kafka TTS.exe";
        assert_eq!(bridge_summary(&[app]).wow, "WoW: waiting");
        assert_eq!(
            bridge_summary(&["09:00:01Z [7] loaded into D:\\Games\\WoWClassic.EXE"]).wow,
            "WoW: voice loaded"
        );
        assert_eq!(
            bridge_summary(&["09:00:01Z [7] loaded into D:\\WoW\\WowLauncher.exe"]).wow,
            "WoW: waiting"
        );

        // Only the last 80 lines count.
        let mut many = vec!["09:00:01Z [1] loaded into C:\\Games\\Wow.exe"];
        many.extend(std::iter::repeat_n("09:00:02Z [1] filler", BRIDGE_LOG_TAIL));
        assert_eq!(bridge_summary(&many).wow, "WoW: waiting");
        many.pop();
        assert_eq!(bridge_summary(&many).wow, "WoW: voice loaded");
    }

    #[test]
    fn bridge_summary_from_the_log_file() {
        let dir = std::env::temp_dir().join(format!("kafka-bridge-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("bridge.log");
        assert_eq!(read_bridge_summary(&log).last, "Last: none yet");
        // A long log: only its tail is read, and the cut first line is dropped.
        let mut text = String::from("09:00:01Z [1] loaded into Wow.exe\r\n");
        text.push_str(&"09:00:02Z [1] filler line that pads the log out\r\n".repeat(3000));
        text.push_str("21:47:09Z [1] said \"Hi\" in 1s\r\n");
        std::fs::write(&log, text).unwrap();
        let s = read_bridge_summary(&log);
        assert_eq!(
            s,
            BridgeSummary {
                wow: "WoW: waiting".into(),
                last: "Last: Kafka (21:47)".into()
            }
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

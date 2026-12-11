//! `GET /health` -> what the app shows: the state colour, the status line, the line counts, the greeting
//! and the tray tip. A port of `Update-LiveStatus`, `Format-EtaText`, `Format-GreetingLine` and
//! `Get-TrayTip` in `install/helper-ui.ps1`, word for word.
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
}

const DOT: char = '\u{00B7}';

/// The model's name when `/health` does not give one.
pub const DEFAULT_MODEL_NAME: &str = "Qwen 1.7B Neural";

/// The status before the first `/health` answer.
pub fn checking(who: &str) -> LiveStatus {
    LiveStatus {
        colour: StateColour::Grey,
        state: "checking".into(),
        state_line: "Checking Kafka server...".into(),
        stats_line: format!("Qwen 0  {DOT}  Piper 0"),
        qwen_lines: "0".into(),
        piper_lines: "0".into(),
        cache_hits: 0,
        greeting: greeting(None, who),
        tray_tip: tray_tip(StateColour::Grey, None),
        server_button: "Restart".into(),
        online: false,
    }
}

/// `Update-LiveStatus`: `health` is the parsed answer (`None`: nothing answered on `port`), `who` the
/// player's name as the greeting says it.
pub fn live_status(health: Option<&Value>, port: u16, who: &str) -> LiveStatus {
    let empty = Map::new();
    let h: Option<&Map<String, Value>> = health.map(|v| v.as_object().unwrap_or(&empty));

    let mut colour = StateColour::Red;
    let mut state = "offline".to_string();
    let mut state_line = format!("Server offline (port {port})");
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
                state_line +=
                    &format!("  {DOT}  DL {} {}%", text(dl.get("name")), text(dl.get("pct")));
            }
        } else if st.eq_ignore_ascii_case("loading") {
            colour = StateColour::Amber;
            state_line = format!("Piper Backup Active  {DOT}  Loading {model} ({})", eta_text(health));
        } else if st.eq_ignore_ascii_case("idle") {
            colour = StateColour::Amber;
            state_line = format!("{model} Resting  {DOT}  VRAM free, the next line wakes it");
        } else if text(h.get("voice")).eq_ignore_ascii_case("piper") {
            colour = StateColour::Amber;
            state_line = "Kafka Piper CPU Backup Active".into();
        } else {
            let err = match h.get("error").filter(|v| truthy(v)) {
                Some(e) => text(Some(e)),
                None => "Server error".into(),
            };
            state_line = format!("Server issue: {err}");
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
    }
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
            "Hi {who}, the TTS server is not running yet. Click Start above or wait a moment for it to warm up."
        );
    };
    let st = text(h.get("state"));
    if st.eq_ignore_ascii_case("ready") {
        return format!(
            "Hi {who}, I've been waiting for you. This is the real Kafka using a bridge and not Piper, ready to use with World of Warcraft."
        );
    }
    if st.eq_ignore_ascii_case("loading") {
        return format!("Hi {who}, take your time, relax, and the TTS server will be on in {}.", eta_text(health));
    }
    if st.eq_ignore_ascii_case("idle") {
        return format!(
            "Hi {who}, my voice model is resting so your graphics card has its memory back. The next line wakes it; Piper says that one."
        );
    }
    let err = match h.get("error").filter(|v| truthy(v)) {
        Some(e) => text(Some(e)),
        None => "warming up".into(),
    };
    if let Some(secs) = restart_seconds(&err) {
        let mins = secs.div_ceil(60).max(1);
        let unit = if mins == 1 { "minute" } else { "minutes" };
        return format!("Hi {who}, take your time, relax, and the TTS server will be on in about {mins} {unit}.");
    }
    format!("Hi {who}, the TTS server is not running yet. It needs attention ({err}).")
}

/// `Get-TrayTip`: the tray icon's tip (Windows takes at most 63 characters).
pub fn tray_tip(colour: StateColour, health: Option<&Value>) -> String {
    let state = match colour {
        StateColour::Green => "Kafka is ready",
        StateColour::Amber => {
            if health.is_some_and(|h| text(h.get("state")).eq_ignore_ascii_case("idle")) {
                "Kafka is resting, VRAM free"
            } else {
                "Kafka's Piper backup speaks"
            }
        }
        StateColour::Red => {
            if health.is_none() {
                "the voice server is off"
            } else {
                "the voice has a problem"
            }
        }
        StateColour::Grey => "checking",
    };
    truncate_chars(&format!("True Kafka TTS: {state}"), 63)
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
fn text(value: Option<&Value>) -> String {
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
fn truthy(value: &Value) -> bool {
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
fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

/// `[Math]::Round(x, digits)`: half to even.
fn round_half_even(x: f64, digits: i32) -> f64 {
    let scale = 10f64.powi(digits);
    (x * scale).round_ties_even() / scale
}

/// A double as PowerShell writes it in a string: `2.4`, `2`, `12.5`.
fn ps_number(x: f64) -> String {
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
        assert_eq!(s.state_line, "Server offline (port 41729)");
        assert_eq!(s.stats_line, "Qwen 0  \u{b7}  Piper 0");
        assert_eq!(s.server_button, "Start");
        assert!(!s.online);
        assert_eq!(s.tray_tip, "True Kafka TTS: the voice server is off");
        assert_eq!(
            s.greeting,
            "Hi Player, the TTS server is not running yet. Click Start above or wait a moment for it to warm up."
        );
    }

    #[test]
    fn ready_with_speed_cache_and_counts() {
        // The WPF app's own preview answer for green ($PreviewState 'green').
        let s = status(json!({"state": "ready", "backend": "faster-qwen3-tts", "speed": 1.7, "voice": "qwen",
            "lines": 18, "cache_hits": 5, "lines_by_voice": {"qwen": 18, "piper": 1}}));
        assert_eq!(s.colour, StateColour::Green);
        assert_eq!(s.colour.theme_key(), "ThemeAccent");
        assert_eq!(s.state_line, "Qwen 1.7B Neural Ready  \u{b7}  1.7x realtime");
        assert_eq!(s.stats_line, "Qwen 18  \u{b7}  Piper 1  \u{b7}  Cache 5");
        assert_eq!(s.server_button, "Restart");
        assert_eq!(s.tray_tip, "True Kafka TTS: Kafka is ready");
        assert!(s.greeting.starts_with("Hi Player, I've been waiting for you."));
    }

    #[test]
    fn ready_rounds_half_to_even_and_names_the_model_and_download() {
        let s = status(json!({"state": "READY", "speed": 2.25, "model_name": "LuxTTS Turbo",
            "downloading_model": {"id": "qwen-0.6b", "name": "Qwen3-TTS 0.6B", "pct": 42}}));
        assert_eq!(s.state_line, "LuxTTS Turbo Ready  \u{b7}  2.2x realtime  \u{b7}  DL Qwen3-TTS 0.6B 42%");
        assert_eq!(status(json!({"state": "ready", "speed": 2.0})).state_line, "Qwen 1.7B Neural Ready  \u{b7}  2x realtime");
        assert_eq!(status(json!({"state": "ready", "speed": 2.41})).state_line, "Qwen 1.7B Neural Ready  \u{b7}  2.4x realtime");
        // speed 0 (nothing spoken yet) shows no speed
        assert_eq!(status(json!({"state": "ready", "speed": 0})).state_line, "Qwen 1.7B Neural Ready");
    }

    #[test]
    fn loading_is_amber_with_an_eta() {
        // The WPF app's preview answer for amber.
        let s = status(json!({"state": "loading", "voice": "piper", "loading_s": 12, "last_load_s": 28, "lines": 2,
            "lines_by_voice": {"qwen": 0, "piper": 2}}));
        assert_eq!(s.colour, StateColour::Amber);
        assert_eq!(s.state_line, "Piper Backup Active  \u{b7}  Loading Qwen 1.7B Neural (less than a minute)");
        assert_eq!(s.stats_line, "Qwen 0  \u{b7}  Piper 2");
        assert_eq!(s.tray_tip, "True Kafka TTS: Kafka's Piper backup speaks");
        assert_eq!(s.greeting, "Hi Player, take your time, relax, and the TTS server will be on in less than a minute.");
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
        assert_eq!(eta(json!({"loading_s": 120, "last_load_s": null})), "just a few more minutes");
        assert_eq!(eta(json!({"loading_s": 119})), "a few minutes");
    }

    #[test]
    fn idle_is_resting() {
        let s = status(json!({"state": "idle", "voice": "piper", "model_name": "Qwen3-TTS 1.7B"}));
        assert_eq!(s.colour, StateColour::Amber);
        assert_eq!(s.state_line, "Qwen3-TTS 1.7B Resting  \u{b7}  VRAM free, the next line wakes it");
        assert_eq!(s.tray_tip, "True Kafka TTS: Kafka is resting, VRAM free");
        assert!(s.greeting.contains("my voice model is resting"));
    }

    #[test]
    fn error_with_piper_up_is_amber() {
        let s = status(json!({"state": "error", "error": "CUDA out of memory while loading Qwen3-TTS; starting it again in 40 s",
            "voice": "piper", "lines_by_voice": {"qwen": 0, "piper": 9}}));
        assert_eq!(s.colour, StateColour::Amber);
        assert_eq!(s.state_line, "Kafka Piper CPU Backup Active");
        assert_eq!(s.stats_line, "Qwen 0  \u{b7}  Piper 9");
        assert_eq!(s.greeting, "Hi Player, take your time, relax, and the TTS server will be on in about 1 minute.");
    }

    #[test]
    fn error_with_no_voice_is_red() {
        let s = status(json!({"state": "error", "error": "no GPU", "voice": "none"}));
        assert_eq!(s.colour, StateColour::Red);
        assert_eq!(s.state_line, "Server issue: no GPU");
        assert_eq!(s.server_button, "Restart");
        assert_eq!(s.tray_tip, "True Kafka TTS: the voice has a problem");
        assert_eq!(s.greeting, "Hi Player, the TTS server is not running yet. It needs attention (no GPU).");

        let s = status(json!({"state": "starting", "voice": "none"}));
        assert_eq!(s.state_line, "Server issue: Server error");
        assert_eq!(s.greeting, "Hi Player, the TTS server is not running yet. It needs attention (warming up).");

        let s = status(json!({"error": "Starting It Again In 125s"}));
        assert_eq!(s.greeting, "Hi Player, take your time, relax, and the TTS server will be on in about 3 minutes.");
    }

    #[test]
    fn line_counts() {
        // lines_by_voice wins; without it, lines are Qwen's.
        assert_eq!(status(json!({"state": "ready", "lines": 7})).stats_line, "Qwen 7  \u{b7}  Piper 0");
        assert_eq!(status(json!({"state": "ready", "lines": 7, "lines_by_voice": {"piper": 3}})).stats_line, "Qwen 0  \u{b7}  Piper 3");
        assert_eq!(status(json!({"state": "ready", "lines": 7, "lines_by_voice": null})).stats_line, "Qwen 7  \u{b7}  Piper 0");
        assert_eq!(status(json!({"state": "ready", "cache_hits": 0})).stats_line, "Qwen 0  \u{b7}  Piper 0");
    }

    #[test]
    fn checking_is_grey() {
        let s = checking(WHO);
        assert_eq!(s.colour, StateColour::Grey);
        assert_eq!(s.state_line, "Checking Kafka server...");
        assert_eq!(s.tray_tip, "True Kafka TTS: checking");
    }

    #[test]
    fn tray_tip_fits_windows() {
        for colour in [StateColour::Green, StateColour::Amber, StateColour::Red, StateColour::Grey] {
            assert!(tray_tip(colour, Some(&json!({"state": "idle"}))).chars().count() <= 63);
        }
        assert_eq!(truncate_chars(&"x".repeat(80), 63).len(), 63);
    }

    #[test]
    fn colours_serialise_as_ring_names() {
        assert_eq!(serde_json::to_value(StateColour::Amber).unwrap(), json!("amber"));
        let s = serde_json::to_value(live_status(None, 1, WHO)).unwrap();
        assert_eq!(s["colour"], "red");
    }
}

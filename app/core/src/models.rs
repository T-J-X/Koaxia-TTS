//! The Models tab (C5): the three model cards, voice stability and memory, this PC's line, and Find more
//! voices (a Hugging Face search, one download at a time, and Use). Ported from `install/helper-ui.ps1`:
//! `Update-ModelsPanel`, `Format-HardwareLine`, `Get-StabilityName`, `Format-IdleNote`, `Show-VoiceSettings`,
//! `Set-VoiceStability`, `Set-IdleUnload`, `Invoke-FreeVram`, `Test-HfUsable`, `Get-HfFit`, `Get-HfAction`,
//! `Format-HfMeta`, `Format-HfNote`, `Show-HfResults`, `Start-HfSearch`, `Start-HfDownload`,
//! `Request-HfStatus`, `Update-HfResultFlags` and `Invoke-HfUse`, with the same words.
//!
//! Each function takes the server's own answer (`GET /models`, `/voice-settings`, `/hardware`, `/hf/search`,
//! `/hf/status`, and the POST answers) and returns what the tab shows: texts with their tone, and which
//! buttons are on. The page only draws it. Calls go through [`call`], on `crate::server_api`.

use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::health::{number, ps_number, round_half_even, text, truthy};
use crate::server_api::{Client, Method};

const DOT: &str = "\u{00B7}";

/// A text's colour, as the WPF app names it (`ThemeAccent`, `ThemeOk`, `ThemeWarn`, `ThemeBad`,
/// `ThemeInkMuted`, `ThemeInkHi`). The page draws it as `tone-<name>`, always with words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    Accent,
    Ok,
    Warn,
    Bad,
    Muted,
    Hi,
}

/// A line of text and its tone.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Line {
    pub text: String,
    pub tone: Tone,
}

impl Line {
    pub fn new(text: impl Into<String>, tone: Tone) -> Line {
        Line {
            text: text.into(),
            tone,
        }
    }
}

// ---- Calls -------------------------------------------------------------------------------------------------

/// What a call to the server came back with (`Start-StudioCall`'s reply, code and error): `code` 0 means no
/// answer (the server is off, or it timed out). A refusal (`403` gated, `409` busy, `502` Hugging Face down)
/// still carries the server's JSON body.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub code: u16,
    pub body: Value,
    pub err: String,
}

impl Answer {
    pub fn no_answer(err: impl Into<String>) -> Answer {
        Answer {
            code: 0,
            body: Value::Null,
            err: err.into(),
        }
    }

    pub fn reply(code: u16, body: Value) -> Answer {
        Answer {
            code,
            body,
            err: String::new(),
        }
    }

    pub fn answered(&self) -> bool {
        self.code != 0
    }

    pub fn is_2xx(&self) -> bool {
        (200..300).contains(&self.code)
    }

    /// A 2xx with `"ok": true`.
    pub fn ok(&self) -> bool {
        self.is_2xx() && self.body.get("ok").is_some_and(truthy)
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.body.get(key)
    }

    /// `Get-CallError`: why it failed in a few words, the server's own error when it gave one.
    pub fn error_text(&self) -> String {
        let e = text(self.body.get("error"));
        if !e.is_empty() {
            e
        } else if self.code > 0 {
            format!("HTTP {}", self.code)
        } else if !self.err.is_empty() {
            self.err.clone()
        } else {
            "no answer".into()
        }
    }
}

/// One call to the server, with its own timeout. Never fails: a call that got nothing back is an [`Answer`]
/// with code 0.
pub fn call(client: &Client, method: Method, path: &str, body: Option<&Value>, timeout: Duration) -> Answer {
    let raw = match body.map(serde_json::to_vec).transpose() {
        Ok(raw) => raw,
        Err(e) => return Answer::no_answer(e.to_string()),
    };
    match client.request(method, path, raw.as_deref(), timeout) {
        Ok(resp) if resp.body.is_empty() => Answer::reply(resp.status, Value::Null),
        Ok(resp) => match resp.json() {
            Ok(body) => Answer::reply(resp.status, body),
            Err(e) => Answer {
                code: resp.status,
                body: Value::Null,
                err: e.to_string(),
            },
        },
        Err(e) => Answer::no_answer(e.to_string()),
    }
}

/// Each call's timeout: `Start-StudioCall`'s last number in the WPF app. Two are longer, as they no longer
/// hold the window: `GET /models` (700 ms in `Get-LiveModels`) and a card's switch or remove (4 s in
/// `Invoke-ModelApi`).
pub mod timeouts {
    use std::time::Duration;
    pub const MODELS: Duration = Duration::from_secs(3);
    pub const MODEL_SWITCH: Duration = Duration::from_secs(20);
    pub const HARDWARE: Duration = Duration::from_secs(15);
    pub const SETTINGS_GET: Duration = Duration::from_secs(5);
    pub const STABILITY_SET: Duration = Duration::from_secs(15);
    pub const IDLE_SET: Duration = Duration::from_secs(10);
    pub const UNLOAD: Duration = Duration::from_secs(15);
    pub const HF_SEARCH: Duration = Duration::from_secs(30);
    pub const HF_DOWNLOAD: Duration = Duration::from_secs(30);
    pub const HF_STATUS: Duration = Duration::from_secs(5);
    pub const HF_CANCEL: Duration = Duration::from_secs(5);
}

/// A model id or Hugging Face repo as the server names it (`qwen-1.7b`, `hf:Qwen/Qwen3-TTS-12Hz-0.6B-Base`):
/// letters, digits and `-_.:/`, at most 200 characters. Anything else is not sent.
pub fn clean_id(raw: &str) -> Option<String> {
    let id = raw.trim();
    let ok =
        !id.is_empty() && id.len() <= 200 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:/".contains(&b));
    ok.then(|| id.to_string())
}

// ---- The model cards (GET /models, POST /model, POST /model/delete) ----------------------------------------

// The server's list is the data (owner, 2026-12-14: engines are data, never a fixed three): one card per model
// it lists, in its order, with its own name, badge, tagline and sizes. A model the server adds shows up with no
// change here.

// ---- Only the voices Koaxia TTS ships, for now (owner, 2026-12-15, Alpha 0.13.1) --------------------------------

/// The voice models the tab lets the player use for now, by id and repo: the ones Koaxia TTS ships (owner:
/// "qwen 1.7b and 0.6 should not be greyed out as these are what we ship"; "Allow LuxTTS too"): Qwen3-TTS 1.7B,
/// which the kit carries (`MODEL_REPO` in `tools/kit.py`), Qwen3-TTS 0.6B and LuxTTS, whose Download, Use and
/// Remove all work. Engines added by hand are allowed as well. Any other model stays in view with its Download or
/// Use greyed out, and nothing is searched on Hugging Face: the search, its downloads, and Use on another model
/// are refused by the app's commands too, so an edited page cannot run them. The server's API is unchanged.
pub const ALLOWED_MODELS: &[(&str, &str)] = &[
    ("qwen-1.7b", "Qwen/Qwen3-TTS-12Hz-1.7B-Base"),
    ("qwen-0.6b", "Qwen/Qwen3-TTS-12Hz-0.6B-Base"),
    ("luxtts", "YatharthS/LuxTTS"),
];
/// Only the allowed voices (the 0.13.1 rule); `false` brings Hugging Face back.
pub const PACK_ONLY: bool = true;
/// What a greyed-out control says.
pub const PACK_ONLY_TIP: &str = "Coming later: only the voices in the kit for now";

/// A native kit's included voice has the plain id. The player's own voices use the same export
/// and have their own ids. Neither kind is downloaded by the tab.
fn included_voice(m: &Value) -> bool {
    m.get("id").and_then(Value::as_str) == Some(crate::server::cli::SOVITS)
        && m.get("repo").and_then(Value::as_str) == Some("kit/sovits-v2pro")
}

fn local_voice(m: &Value) -> bool {
    included_voice(m) || text(m.get("repo")).starts_with("voices/")
}

/// What the tab says under its heading when the player has a voice of their own that the server does not list: only
/// the Rust server can speak with it. `has_own`: there is one in their folder.
pub fn own_voice_hint(models: Option<&Value>, has_own: bool) -> Option<&'static str> {
    let list = models.and_then(Value::as_array)?;
    (has_own && !list.iter().any(local_voice))
        .then_some("Your own voice needs the Rust server. It shows here once ServerEngine is set to rust.")
}

/// Whether a model of the server's list (`id`, `repo`) is one of [`ALLOWED_MODELS`], an engine added by hand or a
/// local voice (included or trained by the player).
pub fn allowed_model(m: &Value) -> bool {
    let (id, repo) = (text(m.get("id")), text(m.get("repo")));
    // An engine added by hand (`server/engines/<id>`, listed with the repo `engines/<id>`) is on this PC already,
    // as the kit's server folder holds it: nothing of it comes from Hugging Face.
    if repo.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("engines/")) || local_voice(m) {
        return true;
    }
    ALLOWED_MODELS
        .iter()
        .any(|(i, r)| i.eq_ignore_ascii_case(&id) || (!repo.is_empty() && r.eq_ignore_ascii_case(&repo)))
}

/// Whether the tab may switch to `id`. A native catalog permits only complete local voices.
/// On the Alpha a missing model can be downloaded first, subject to the kit's allowlist.
pub fn may_use(id: &str, models: Option<&Value>) -> bool {
    // Once the server identifies a native kit, even a stale Alpha button can only select a listed voice.
    if let Some(list) = models.and_then(Value::as_array)
        && list.first().is_some_and(included_voice)
    {
        return list.iter().any(|m| {
            local_voice(m) && text(m.get("id")).eq_ignore_ascii_case(id) && m.get("installed").is_some_and(truthy)
        });
    }
    if !PACK_ONLY || ALLOWED_MODELS.iter().any(|(i, _)| i.eq_ignore_ascii_case(id)) {
        return true;
    }
    models
        .and_then(Value::as_array)
        .and_then(|l| l.iter().find(|m| text(m.get("id")).eq_ignore_ascii_case(id)))
        .is_some_and(allowed_model)
}

/// The badges' colours as the XAML set them for the models it knew; any other model's badge is muted.
const BADGE_TONES: [(&str, Tone); 3] = [
    ("qwen-1.7b", Tone::Accent),
    ("qwen-0.6b", Tone::Muted),
    ("luxtts", Tone::Ok),
];

fn badge_tone(id: &str) -> Tone {
    BADGE_TONES
        .iter()
        .find(|(i, _)| i.eq_ignore_ascii_case(id))
        .map_or(Tone::Muted, |(_, t)| *t)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CardState {
    /// Kafka speaks with it (green edge, ACTIVE).
    Active,
    /// Downloading (accent edge, the percentage, a bar).
    Downloading,
    /// Downloaded, not in use (USE MODEL).
    Installed,
    /// Not downloaded (DOWNLOAD).
    Download,
    /// The server does not answer now: the last list read, with nothing to press.
    Offline,
}

/// A progress bar under a card or the search: 0..100 and the line under it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Progress {
    pub pct: f64,
    pub text: String,
    pub tone: Tone,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Card {
    pub id: String,
    pub name: String,
    pub badge: String,
    pub badge_tone: Tone,
    pub desc: String,
    pub spec: String,
    pub state: CardState,
    pub button: String,
    pub enabled: bool,
    pub button_tone: Tone,
    pub button_tip: String,
    pub progress: Option<Progress>,
    /// Shows Remove (`can_delete`: downloaded by the player, not in use).
    pub can_delete: bool,
    /// Greyed out as not in the kit (the button stays in view, says why in its hint, and does nothing).
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelsPanel {
    pub online: bool,
    /// A model is downloading: the tab reads the server more often (1.2 s, as the WPF app's poll).
    pub downloading: bool,
    /// The note top right ("Active: Qwen3-TTS 1.7B").
    pub note: Line,
    pub cards: Vec<Card>,
    /// The memory card's line on what each model holds in VRAM ("VRAM in use: LuxTTS Turbo about 0.5 GB, ...").
    pub vram_note: String,
    /// Find more voices is greyed out, with this hint (`None`: open).
    pub hf_locked: Option<&'static str>,
    /// Stands under the heading in place of what the tab is for ([`own_voice_hint`]).
    pub hint: Option<&'static str>,
    /// The model picked is SoVITS: Voice stability rests, since the voice keeps the settings it was tuned with, and the
    /// words name no VRAM.
    pub sovits: bool,
}

const TIP_ACTIVE: &str = "Kafka speaks with this model now";
const TIP_SELECTED: &str = "Kafka's model: it is not loaded now, so another voice speaks until it is";
const TIP_USE: &str = "Switch to this model live";
const TIP_DOWNLOAD: &str = "Download from Hugging Face and switch live";
const TIP_DOWNLOADING: &str = "Downloading from Hugging Face";
const TIP_INCOMPLETE: &str = "Kafka cannot speak with this voice yet";
const TIP_OFFLINE: &str = "Start the TTS server to swap models";
const NO_VRAM: &str = "Piper and the bridge use none.";

/// One card from one entry of the server's list.
fn card(m: &Value) -> Card {
    let id = text(m.get("id"));
    let name = text(m.get("name"));
    let flag = |k: &str| m.get(k).is_some_and(truthy);
    let local = local_voice(m);
    // A model that says no size or speed leaves it out, never "0 GB VRAM" (nobody has measured a voice of the player's
    // own); and nothing of that one is downloaded.
    let mut spec = Vec::new();
    if m.get("vram_gb").and_then(number).is_some_and(|gb| gb > 0.0) {
        spec.push(format!("{} GB VRAM", text(m.get("vram_gb"))));
    }
    spec.extend(Some(text(m.get("speed_hint"))).filter(|s| !s.is_empty()));
    if !local && !flag("installed") {
        spec.push(format!("{} GB HF", text(m.get("size_gb"))));
    }
    let mut card = Card {
        badge_tone: badge_tone(&id),
        id,
        badge: text(m.get("badge")),
        desc: text(m.get("tagline")),
        spec: spec.join(&format!("  {DOT}  ")),
        state: CardState::Download,
        button: "DOWNLOAD".into(),
        enabled: true,
        button_tone: Tone::Accent,
        button_tip: TIP_DOWNLOAD.into(),
        progress: None,
        can_delete: flag("can_delete"),
        locked: false,
        name: name.clone(),
    };
    if flag("active") {
        card.state = CardState::Active;
        card.button = "ACTIVE".into();
        card.enabled = false;
        card.button_tone = Tone::Ok;
        card.button_tip = TIP_ACTIVE.into();
    } else if flag("downloading") {
        let pct = m.get("download_pct").and_then(number).unwrap_or(0.0).clamp(0.0, 100.0);
        let status = text(m.get("download_status"));
        card.state = CardState::Downloading;
        card.button = format!("{}%", ps_number(pct));
        card.enabled = false;
        card.button_tip = TIP_DOWNLOADING.into();
        card.progress = Some(Progress {
            pct,
            text: if status.is_empty() {
                format!("Downloading {name}...")
            } else {
                status
            },
            tone: Tone::Accent,
        });
    } else if flag("installed") {
        card.state = CardState::Installed;
        card.button = "USE MODEL".into();
        card.button_tone = Tone::Hi;
        card.button_tip = TIP_USE.into();
    } else if local {
        card.state = CardState::Installed;
        card.button = "INCOMPLETE".into();
        card.enabled = false;
        card.button_tone = Tone::Warn;
        card.button_tip = TIP_INCOMPLETE.into();
    } else {
        let err = text(m.get("download_error"));
        if !err.is_empty() {
            card.progress = Some(Progress {
                pct: 0.0,
                text: download_stopped(&err),
                tone: Tone::Warn,
            });
        }
    }
    // Also on the card in use: its files may have changed since it was picked.
    if local && !flag("installed") {
        card.progress = Some(Progress {
            pct: 0.0,
            text: text(m.get("download_error")),
            tone: Tone::Warn,
        });
    }
    // Not allowed for now: DOWNLOAD and USE MODEL stay in view, greyed out (one already in use keeps saying so).
    if PACK_ONLY && !allowed_model(m) && matches!(card.state, CardState::Download | CardState::Installed) {
        card.enabled = false;
        card.locked = true;
        card.button_tone = Tone::Muted;
        card.button_tip = PACK_ONLY_TIP.into();
    }
    card
}

/// What a card says when its download stopped. The advice first: the card shows two lines, and an error may be longer.
/// Models go to the player's own folder, which is on Windows' drive wherever Koaxia TTS is.
fn download_stopped(err: &str) -> String {
    /// The check before a download: this, and how much it needs.
    const NEED: &str = "insufficient disk space: ";
    // Or the drive filled up during it: Python's words, or Windows' number for it (its words are in the PC's language)
    let full = [NEED, "No space left", "[WinError 112]", "(os error 112)"];
    if full.iter().any(|words| err.contains(words)) {
        let why = err.split_once(NEED).map_or(err, |(_, need)| need);
        format!("Make room on the drive Windows is on (usually C:), then press Download again: {why}.")
    } else {
        format!("The download stopped. Check the connection, then press Download again: {err}.")
    }
}

fn hf_locked() -> Option<&'static str> {
    PACK_ONLY.then_some(PACK_ONLY_TIP)
}

/// "VRAM in use: LuxTTS Turbo about 0.5 GB, Qwen3-TTS 0.6B about 2.2 GB, ... Piper and the bridge use none.",
/// smallest first (the XAML's line, from the list).
fn vram_note(list: &[Value]) -> String {
    let mut sized: Vec<(f64, String)> = list
        .iter()
        .filter_map(|m| Some((m.get("vram_gb").and_then(number)?, text(m.get("name")))))
        .filter(|(gb, n)| *gb > 0.0 && !n.is_empty())
        .collect();
    if sized.is_empty() {
        return format!("VRAM in use: {NO_VRAM}");
    }
    sized.sort_by(|a, b| a.0.total_cmp(&b.0));
    let each: Vec<String> = sized
        .iter()
        .map(|(gb, n)| format!("{n} about {} GB", ps_number(*gb)))
        .collect();
    format!("VRAM in use: {}. {NO_VRAM}", each.join(", "))
}

/// `Update-ModelsPanel`: one card per model in `GET /models`'s `models`. `None` or an empty list: the server did
/// not answer (see [`models_offline`]).
pub fn models_panel(models: Option<&Value>) -> ModelsPanel {
    let list: &[Value] = models.and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    if list.is_empty() {
        return models_offline(None);
    }
    let cards: Vec<Card> = list
        .iter()
        .filter(|m| !text(m.get("id")).is_empty())
        .map(card)
        .collect();
    let downloading = cards.iter().any(|c| c.state == CardState::Downloading);
    let active = list.iter().find(|m| m.get("active").is_some_and(truthy));
    let note = if downloading {
        "Downloading from Hugging Face...".to_string()
    } else if let Some(a) = active {
        format!("Active: {}", text(a.get("name")))
    } else {
        format!("1 active  {DOT}  Piper covers swaps")
    };
    ModelsPanel {
        online: true,
        downloading,
        note: Line::new(note, Tone::Accent),
        cards,
        vram_note: vram_note(list),
        hf_locked: hf_locked(),
        hint: None,
        sovits: sovits_picked(list),
    }
}

/// Whether the model of `list` that is in use is SoVITS.
fn sovits_picked(list: &[Value]) -> bool {
    list.iter()
        .find(|m| m.get("active").is_some_and(truthy))
        .is_some_and(|m| text(m.get("id")).starts_with(crate::server::cli::SOVITS))
}

/// The cards as [`models_panel`], with the server's state word from `/health` (`ready`, `loading`, `idle`,
/// `error`; empty when unknown): while the chosen model is not loaded (loading, unloaded after Free VRAM or
/// the idle time, or failed), its card says SELECTED rather than ACTIVE, as Piper is the one speaking.
pub fn models_panel_in(models: Option<&Value>, server_state: &str) -> ModelsPanel {
    let mut panel = models_panel(models);
    if matches!(server_state, "loading" | "idle" | "error") {
        for card in panel.cards.iter_mut().filter(|c| c.state == CardState::Active) {
            card.button = "SELECTED".into();
            card.button_tone = Tone::Hi;
            card.button_tip = TIP_SELECTED.into();
        }
        if let Some(rest) = panel.note.text.strip_prefix("Active: ") {
            panel.note.text = format!("Selected: {rest}");
        }
    }
    panel
}

/// The server does not answer: the cards of the last list read (`last`), with nothing to press, or none
/// before any was read.
pub fn models_offline(last: Option<&Value>) -> ModelsPanel {
    let list: &[Value] = last.and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let cards = list
        .iter()
        .filter(|m| !text(m.get("id")).is_empty())
        .map(|m| Card {
            state: CardState::Offline,
            button: "OFFLINE".into(),
            enabled: false,
            button_tone: Tone::Muted,
            button_tip: TIP_OFFLINE.into(),
            progress: None,
            can_delete: false,
            locked: false,
            ..card(m)
        })
        .collect();
    ModelsPanel {
        online: false,
        downloading: false,
        note: Line::new("Start the TTS server to swap models", Tone::Accent),
        cards,
        vram_note: vram_note(list),
        hf_locked: hf_locked(),
        hint: None,
        sovits: sovits_picked(list),
    }
}

/// What a card's button did (`POST /model` or `POST /model/delete`): the cards again (from the server's
/// `models` in the answer when it sent them), and a note when it did not work.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelAction {
    pub ok: bool,
    /// The cards from the answer; `None`: read `GET /models` again.
    pub panel: Option<ModelsPanel>,
    /// What went wrong (`None` when it worked: the cards say it).
    pub note: Option<Line>,
}

/// `POST /model {id}` came back.
pub fn model_switched(answer: &Answer) -> ModelAction {
    let panel = answer
        .get("models")
        .filter(|m| m.is_array())
        .map(|m| models_panel(Some(m)));
    if !answer.answered() {
        return ModelAction {
            ok: false,
            panel: None,
            note: Some(Line::new(
                "TTS server offline - click Start server at the top first",
                Tone::Bad,
            )),
        };
    }
    if answer.ok() {
        return ModelAction {
            ok: true,
            panel,
            note: None,
        };
    }
    let why = answer.error_text();
    // 409: something else has to come first, and the server says what. No Restart helps: it would end the download that
    // runs ("wait for ... to finish downloading first", in both servers).
    let note = if answer.code == 409 && why.ends_with("to finish downloading first") {
        Line::new(
            "Only one model downloads at a time. Press the button again once the other one is done.",
            Tone::Warn,
        )
    } else if answer.code == 409 {
        Line::new(format!("Could not switch: {why}."), Tone::Bad)
    } else {
        Line::new(
            format!(
                "Could not switch: {why}. Try again in a moment; if it keeps failing, press Restart at the bottom left of this window."
            ),
            Tone::Bad,
        )
    };
    ModelAction {
        ok: false,
        panel,
        note: Some(note),
    }
}

/// `POST /model/delete {id}` came back (the server says why it would not: in use, downloading, bundled).
pub fn model_removed(answer: &Answer) -> ModelAction {
    let panel = answer
        .get("models")
        .filter(|m| m.is_array())
        .map(|m| models_panel(Some(m)));
    if !answer.answered() {
        return ModelAction {
            ok: false,
            panel: None,
            note: Some(Line::new(
                "TTS server offline - click Start server at the top first",
                Tone::Bad,
            )),
        };
    }
    if answer.ok() {
        return ModelAction {
            ok: true,
            panel,
            note: None,
        };
    }
    // The server's own message already says what to do ("switch away from ... before deleting it"); a bare
    // error gets the next step.
    let note = match text(answer.get("message")) {
        m if !m.is_empty() => format!("Not removed: {m}"),
        _ => format!(
            "Not removed: {}. Try again once the server is ready.",
            answer.error_text()
        ),
    };
    ModelAction {
        ok: false,
        panel,
        note: Some(Line::new(note, Tone::Bad)),
    }
}

// ---- This PC (GET /hardware) --------------------------------------------------------------------------------

/// `Format-HardwareLine`: "This PC: RTX 3070 Ti 8 GB VRAM  ·  CPU 16 threads  ·  32 GB RAM  ·  200 GB free
/// disk" from `GET /hardware` (also in `/hf/search`'s answer). `None`: the server is not there.
pub fn hardware_line(hw: Option<&Value>) -> String {
    let Some(hw) = hw.filter(|v| !v.is_null()) else {
        return "This PC: start the TTS server to check it".into();
    };
    let mut parts: Vec<String> = Vec::new();
    let gpu = hw.get("gpu");
    let raw_name = text(gpu.and_then(|g| g.get("name")));
    let name = strip_prefix_ci(&raw_name, "NVIDIA GeForce ");
    let name = strip_prefix_ci(name, "NVIDIA ");
    let vram = gpu.and_then(|g| g.get("vram_total_gb")).and_then(number).unwrap_or(0.0);
    if !name.is_empty() && !name.eq_ignore_ascii_case("None / Unknown") {
        if gpu.and_then(|g| g.get("cuda_available")).is_some_and(truthy) {
            parts.push(format!("{name} {} GB VRAM", ps_number(round_half_even(vram, 1))));
        } else {
            parts.push(format!("{name} (no CUDA)"));
        }
    } else {
        parts.push("No GPU found".into());
    }
    if let Some(threads) = hw
        .get("cpu")
        .and_then(|c| c.get("logical_threads"))
        .filter(|v| truthy(v))
    {
        parts.push(format!("CPU {} threads", text(Some(threads))));
    }
    if let Some(ram) = hw
        .get("ram")
        .and_then(|r| r.get("total_gb"))
        .filter(|v| truthy(v))
        .and_then(number)
    {
        parts.push(format!("{} GB RAM", ps_number(round_half_even(ram, 1))));
    }
    if let Some(disk) = hw.get("disk_free_gb").filter(|v| truthy(v)).and_then(number) {
        parts.push(format!("{} GB free disk", ps_number(disk.round_ties_even())));
    }
    format!("This PC: {}", parts.join(&format!("  {DOT}  ")))
}

/// `-replace '^NVIDIA ', ''`: case-insensitive, at the start only.
fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> &'a str {
    match s.get(..prefix.len()) {
        Some(head) if head.eq_ignore_ascii_case(prefix) => &s[prefix.len()..],
        _ => s,
    }
}

/// `Request-Hardware` failed before any line was read.
pub const HARDWARE_RETRY: &str = "This PC: could not read it just now. It is tried again in a minute.";

// ---- Voice stability and memory (GET/POST /voice-settings, POST /unload) ------------------------------------

/// The server's consistency presets (`CONSISTENCY_PRESET_ORDER` in `server/kafkatts/backends.py`) under the
/// tab's plain names, with each chip's hint.
pub const STABILITY_PRESETS: [(&str, &str, &str); 3] = [
    (
        "deterministic",
        "Steady",
        "The same line comes out the same way every time",
    ),
    (
        "consistent",
        "Balanced",
        "A little variety, still close to her reference clip (default)",
    ),
    (
        "expressive",
        "Expressive",
        "More feeling and more variety from line to line",
    ),
];

/// The idle chips: minutes (0: never), the chip's word and its hint.
pub const IDLE_CHIPS: [(u32, &str, &str); 4] = [
    (0, "Never", "Keep the voice loaded"),
    (5, "5 min", "Unload after 5 idle minutes"),
    (10, "10 min", "Unload after 10 idle minutes (good for a GPU model)"),
    (30, "30 min", "Unload after 30 idle minutes"),
];

/// `Get-StabilityName`: the plain name of a preset ("" for one the tab does not know).
pub fn stability_name(preset: &str) -> &'static str {
    let key = preset.trim().to_ascii_lowercase();
    STABILITY_PRESETS
        .iter()
        .find(|(p, _, _)| *p == key)
        .map(|(_, name, _)| *name)
        .unwrap_or("")
}

/// `Format-IdleNote`: "Stays loaded" or "Unloads after 10 idle min".
pub fn idle_note(minutes: Option<f64>) -> String {
    match minutes {
        None => String::new(),
        Some(m) if m <= 0.0 => "Stays loaded".into(),
        Some(m) => format!("Unloads after {} idle min", ps_number(round_half_even(m, 1))),
    }
}

/// What the stability and memory rows show (`Show-VoiceSettings`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VoiceSettingsView {
    /// The preset whose chip is on (`None`: none, the server is off or named another).
    pub stability: Option<&'static str>,
    pub stability_now: Line,
    /// The idle chip that is on, in minutes.
    pub idle: Option<u32>,
    pub memory_note: Line,
}

/// `Show-VoiceSettings` from `GET /voice-settings` (or a POST's answer). `None`: nothing read yet, so no chip
/// is on and the notes say "Checking...".
pub fn voice_settings_view(vs: Option<&Value>) -> VoiceSettingsView {
    let Some(vs) = vs.filter(|v| v.is_object()) else {
        return VoiceSettingsView {
            stability: None,
            stability_now: Line::new("Checking...", Tone::Accent),
            idle: None,
            memory_note: Line::new("Checking...", Tone::Accent),
        };
    };
    let cons = text(vs.get("consistency")).trim().to_ascii_lowercase();
    let name = stability_name(&cons);
    let stability = STABILITY_PRESETS
        .iter()
        .find(|(p, _, _)| *p == cons)
        .map(|(p, _, _)| *p);
    let idle_minutes = vs.get("idle_unload_minutes").filter(|v| !v.is_null()).and_then(number);
    let idle = idle_minutes.and_then(|m| {
        IDLE_CHIPS
            .iter()
            .find(|(c, _, _)| f64::from(*c) == m)
            .map(|(c, _, _)| *c)
    });
    VoiceSettingsView {
        stability,
        stability_now: Line::new(
            if name.is_empty() {
                format!("Now: {cons}")
            } else {
                format!("Now: {name}")
            },
            Tone::Accent,
        ),
        idle,
        memory_note: Line::new(idle_note(idle_minutes), Tone::Accent),
    }
}

/// The view when the server is off (`Update-StudioExtras $false`).
pub fn voice_settings_offline() -> VoiceSettingsView {
    VoiceSettingsView {
        stability: None,
        stability_now: Line::new("TTS server offline", Tone::Muted),
        idle: None,
        memory_note: Line::new("TTS server offline", Tone::Muted),
    }
}

/// A stability or idle change came back.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SettingsChange {
    pub ok: bool,
    /// The rows again (the old ones when it failed: the chips go back).
    pub view: VoiceSettingsView,
    /// The stability hint, or the memory note, saying what happened.
    pub line: Line,
}

/// `Set-VoiceStability` came back (`previous`: the last settings read, for the chips when it failed).
pub fn stability_set(answer: &Answer, previous: Option<&Value>) -> SettingsChange {
    if answer.code == 200 && answer.ok() {
        let view = voice_settings_view(Some(&answer.body));
        let now = stability_name(&text(answer.get("consistency")));
        let line = if answer.get("restarting").is_some_and(truthy) {
            Line::new(
                format!("Reloading the voice as {now}. Piper speaks until it is back."),
                Tone::Warn,
            )
        } else if answer.get("resting").is_some_and(truthy) {
            Line::new(
                format!("Voice stability is {now}. The voice is resting; the next line wakes it with this."),
                Tone::Ok,
            )
        } else {
            Line::new(format!("Voice stability is {now}."), Tone::Ok)
        };
        return SettingsChange { ok: true, view, line };
    }
    let line = if !answer.answered() {
        Line::new(
            "The TTS server did not answer. Click Start server at the top first.",
            Tone::Bad,
        )
    } else {
        Line::new(
            format!(
                "Not saved: {}. Try again in a moment; if it keeps failing, press Restart at the bottom left of this window.",
                answer.error_text()
            ),
            Tone::Bad,
        )
    };
    SettingsChange {
        ok: false,
        view: failed_view(answer, previous),
        line,
    }
}

/// The rows after a change that did not work: the last settings read, or the offline rows when the server
/// did not answer (no chip lights from an old reading).
fn failed_view(answer: &Answer, previous: Option<&Value>) -> VoiceSettingsView {
    if answer.answered() {
        voice_settings_view(previous)
    } else {
        voice_settings_offline()
    }
}

/// `Set-IdleUnload` came back.
pub fn idle_set(answer: &Answer, previous: Option<&Value>) -> SettingsChange {
    if answer.code == 200 && answer.ok() {
        let view = voice_settings_view(Some(&answer.body));
        let line = view.memory_note.clone();
        return SettingsChange { ok: true, view, line };
    }
    let mut view = failed_view(answer, previous);
    view.memory_note = Line::new(
        if answer.answered() {
            "Not saved"
        } else {
            "TTS server offline"
        },
        Tone::Bad,
    );
    let line = view.memory_note.clone();
    SettingsChange { ok: false, view, line }
}

/// `Invoke-FreeVram` came back: the memory note. `sovits`: the voice picked may run on the processor.
pub fn vram_freed(answer: &Answer, sovits: bool) -> Line {
    if answer.code == 200 && answer.ok() {
        let done = if sovits { "Voice unloaded" } else { "VRAM freed" };
        Line::new(format!("{done}. The next line loads the voice again."), Tone::Ok)
    } else if !answer.answered() {
        Line::new("TTS server offline", Tone::Bad)
    } else {
        Line::new(
            format!(
                "Could not {}: {}. Try again in a moment; if it keeps failing, press Restart at the bottom left of this window.",
                if sovits { "unload the voice" } else { "free VRAM" },
                answer.error_text()
            ),
            Tone::Bad,
        )
    }
}

/// Whether `minutes` is one the idle chips offer.
pub fn idle_chip(minutes: f64) -> Option<u32> {
    IDLE_CHIPS.iter().map(|(m, _, _)| *m).find(|m| f64::from(*m) == minutes)
}

// ---- Find more voices: one result row --------------------------------------------------------------------------

/// `Test-HfUsable`: Kafka can speak with it (Qwen3-TTS Base and LuxTTS clone her from
/// `refs\kafka_ref_clean.wav`; `classify_runtime_support` in `server/kafkatts/models.py`).
pub fn hf_usable(r: &Value) -> bool {
    text(r.get("runtime_support"))
        .to_ascii_lowercase()
        .starts_with("native_")
}

/// `Get-HfFit`: the fit badge (how well it runs on this PC), in its own case; the row shows it in capitals.
pub fn hf_fit(r: &Value) -> Line {
    if r.get("gated").is_some_and(truthy) {
        return Line::new("Needs login", Tone::Warn);
    }
    match text(r.get("compat_level")).to_ascii_lowercase().as_str() {
        "fits" => Line::new("Runs great", Tone::Ok),
        "tight" | "cpu_only" => Line::new("Runs", Tone::Accent),
        "too_large" => Line::new("Too big", Tone::Bad),
        _ => Line::new("Size unknown", Tone::Muted),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ActionKind {
    /// Nothing happens (ACTIVE, a percentage, DOWNLOADED, TOO BIG, LOGIN NEEDED).
    None,
    Use,
    Download,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HfAction {
    pub text: String,
    pub enabled: bool,
    pub kind: ActionKind,
    pub tone: Tone,
}

/// `Get-HfAction`: the row's button. Use only for a downloaded model Kafka can speak with.
pub fn hf_action(r: &Value, active_id: &str) -> HfAction {
    let off = |text: String, tone| HfAction {
        text,
        enabled: false,
        kind: ActionKind::None,
        tone,
    };
    let usable = hf_usable(r);
    let id = text(r.get("local_id"));
    if r.get("gated").is_some_and(truthy) {
        return off("LOGIN NEEDED".into(), Tone::Warn);
    }
    if usable && !active_id.is_empty() && id.eq_ignore_ascii_case(active_id) {
        return off("ACTIVE".into(), Tone::Ok);
    }
    if r.get("downloading").is_some_and(truthy) {
        let pct = r.get("download_pct").and_then(number).unwrap_or(0.0).round_ties_even();
        return off(format!("{}%", pct as i64), Tone::Accent);
    }
    if r.get("installed").is_some_and(truthy) {
        if usable {
            return HfAction {
                text: "USE MODEL".into(),
                enabled: true,
                kind: ActionKind::Use,
                tone: Tone::Hi,
            };
        }
        return off("DOWNLOADED".into(), Tone::Muted);
    }
    if text(r.get("compat_level")).eq_ignore_ascii_case("too_large") {
        return off("TOO BIG".into(), Tone::Muted);
    }
    HfAction {
        text: "DOWNLOAD".into(),
        enabled: true,
        kind: ActionKind::Download,
        tone: Tone::Accent,
    }
}

/// `Format-HfMeta`: "Qwen  ·  1.8 GB on disk  ·  ~2.6 GB VRAM  ·  apache-2.0".
pub fn hf_meta(r: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    let author = text(r.get("author"));
    if !author.is_empty() {
        parts.push(author);
    }
    parts.push(match r.get("weights_gb").filter(|v| !v.is_null()).and_then(number) {
        Some(w) => format!("{} GB on disk", ps_number(round_half_even(w, 2))),
        None => "size unknown".into(),
    });
    if text(r.get("compat_level")).eq_ignore_ascii_case("cpu_only") {
        parts.push("CPU only".into());
    } else if let Some(v) = r.get("est_vram_gb").filter(|v| !v.is_null()).and_then(number) {
        parts.push(format!("~{} GB VRAM", ps_number(round_half_even(v, 1))));
    }
    let licence = r
        .get("tags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|t| text(Some(t)))
        .find(|t| t.get(..8).is_some_and(|h| h.eq_ignore_ascii_case("license:")));
    parts.push(match licence {
        Some(l) => l[8..].to_string(),
        None => "license not listed".into(),
    });
    parts.join(&format!("  {DOT}  "))
}

/// `Format-HfNote`: whether Kafka can speak with it, and why not.
pub fn hf_note(r: &Value) -> String {
    if r.get("gated").is_some_and(truthy) {
        return "Needs a Hugging Face login, so Koaxia TTS cannot download it.".into();
    }
    match text(r.get("runtime_support")).to_ascii_lowercase().as_str() {
        "native_qwen" => r"Qwen3-TTS Base: clones Kafka from refs\kafka_ref_clean.wav.".into(),
        "native_luxtts" => r"LuxTTS: clones Kafka from refs\kafka_ref_short.wav (4.75 s).".into(),
        // An engine the server gained later (engines are data): Kafka can speak with it all the same.
        other if other.starts_with("native_") => {
            r"Kafka can speak with it: it clones her from refs\kafka_ref_clean.wav.".into()
        }
        _ => "Download only: it cannot clone Kafka from her reference clip.".into(),
    }
}

/// One result row (`New-HfRow`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HfRow {
    pub repo: String,
    pub name: String,
    pub local_id: String,
    pub usable: bool,
    /// The fit badge (in capitals) and, as its hint, the server's reason.
    pub fit: Line,
    pub fit_tip: String,
    pub meta: String,
    pub note: Line,
    pub action: HfAction,
    /// The button's hint.
    pub action_tip: String,
}

pub fn hf_row(r: &Value, active_id: &str) -> HfRow {
    let fit = hf_fit(r);
    let action = hf_action(r, active_id);
    let note = hf_note(r);
    let action_tip = match action.kind {
        ActionKind::Use => "Switch Kafka to this model".into(),
        ActionKind::Download => "Download from Hugging Face".into(),
        ActionKind::None => note.clone(),
    };
    HfRow {
        repo: text(r.get("repo")),
        name: text(r.get("name")),
        local_id: text(r.get("local_id")),
        usable: hf_usable(r),
        fit: Line::new(fit.text.to_uppercase(), fit.tone),
        fit_tip: text(r.get("compat_reason")),
        meta: hf_meta(r),
        note: Line::new(
            note,
            if r.get("gated").is_some_and(truthy) {
                Tone::Warn
            } else {
                Tone::Muted
            },
        ),
        action,
        action_tip,
    }
}

// ---- Find more voices: the search and its one download ----------------------------------------------------------

/// The rows to draw and the line above them (`Show-HfResults`). `rows` holds every result, those Kafka can
/// speak with first; the page shows the rest only with "Also show models Kafka cannot use", and picks the
/// status line that goes with the box.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HfView {
    /// A search has come back (before it, the list is empty and the status says to search).
    pub searched: bool,
    pub rows: Vec<HfRow>,
    /// The status with the box clear, and ticked.
    pub status: String,
    pub status_all: String,
}

/// The status line before any search.
pub const HF_STATUS_START: &str = "Search to see which models run well on this PC.";

/// The search box's results and the download the tab follows (`$script:hfResults`, `$script:hfQuery`,
/// `$script:hfWatching`). The host keeps one; each step returns what changed.
#[derive(Debug, Clone, Default)]
pub struct HfSearch {
    query: Option<String>,
    results: Vec<Value>,
    watching: bool,
    /// The repo the followed download is for (it must be among the downloaded ones for "finished").
    watched_repo: String,
}

/// What a search came back with.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HfSearched {
    pub ok: bool,
    /// The status line (with its hint, the server's error) when the search failed.
    pub failed: Option<Line>,
    pub failed_tip: String,
    /// This PC's line, when the answer had the hardware in it.
    pub hardware: Option<String>,
    pub view: HfView,
}

/// What the progress row under the search shows (`Set-HfProgress`); `None` hides it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HfProgressed {
    pub progress: Option<Progress>,
    /// The status line instead, when a download could not start.
    pub status: Option<Line>,
    /// A download is on (the tab reads `/hf/status` every 1.2 s).
    pub downloading: bool,
    /// The download the tab followed has just ended (read the cards and the status again).
    pub ended: bool,
    pub view: HfView,
}

/// `[Uri]::EscapeDataString`: everything but the unreserved characters is percent-encoded.
pub fn escape_data(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The longest query sent (Hugging Face names are short; the request line stays small).
pub const HF_QUERY_MAX: usize = 120;

/// `Start-HfSearch`'s route: the 20 most downloaded text-to-speech models matching `query`.
pub fn hf_search_path(query: &str) -> String {
    let q: String = query.trim().chars().take(HF_QUERY_MAX).collect();
    format!("/hf/search?limit=20&q={}", escape_data(&q))
}

impl HfSearch {
    /// The rows with `active_id` (the model `/health` names) as the one in use.
    pub fn view(&self, active_id: &str) -> HfView {
        let Some(query) = &self.query else {
            return HfView {
                searched: false,
                rows: Vec::new(),
                status: HF_STATUS_START.into(),
                status_all: HF_STATUS_START.into(),
            };
        };
        let (usable, other): (Vec<&Value>, Vec<&Value>) = self.results.iter().partition(|r| hf_usable(r));
        let rows: Vec<HfRow> = usable
            .iter()
            .chain(other.iter())
            .map(|r| hf_row(r, active_id))
            .collect();
        let (total, u, o) = (self.results.len(), usable.len(), other.len());
        let (status, status_all) = if total == 0 {
            let none = if query.is_empty() {
                "No text-to-speech models found.".to_string()
            } else {
                format!("No text-to-speech models found for '{query}'.")
            };
            (none.clone(), none)
        } else {
            let more = if o > 0 {
                format!(" {o} more cannot clone her voice (tick the box to see them).")
            } else {
                String::new()
            };
            let shown = if u > 0 {
                format!("Kafka can speak with {u} of these models.{more}")
            } else {
                format!("None of these models can clone Kafka's voice.{more}")
            };
            (
                shown,
                format!("{total} models found. Kafka can speak with {u} of them."),
            )
        };
        HfView {
            searched: true,
            rows,
            status,
            status_all,
        }
    }

    /// `Start-HfSearch` came back.
    pub fn searched(&mut self, answer: &Answer, active_id: &str) -> HfSearched {
        let hardware = answer
            .get("hardware")
            .filter(|h| h.is_object())
            .map(|h| hardware_line(Some(h)));
        if answer.code == 200 && answer.ok() {
            self.query = Some(text(answer.get("query")));
            self.results = answer
                .get("results")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            return HfSearched {
                ok: true,
                failed: None,
                failed_tip: String::new(),
                hardware,
                view: self.view(active_id),
            };
        }
        let (failed, failed_tip) = if !answer.answered() {
            (
                Line::new(
                    "The TTS server did not answer. Click Start server at the top first, then search again.",
                    Tone::Bad,
                ),
                String::new(),
            )
        } else {
            (
                Line::new(
                    "Could not reach Hugging Face. Check the internet connection and try again.",
                    Tone::Warn,
                ),
                text(answer.get("error")),
            )
        };
        HfSearched {
            ok: false,
            failed: Some(failed),
            failed_tip,
            hardware,
            view: self.view(active_id),
        }
    }

    /// `Update-HfResultFlags`: marks `repo` as downloading (at `pct`), and every repo in `installed_hf` as
    /// downloaded.
    pub fn mark(&mut self, repo: &str, downloading: bool, pct: f64, installed_hf: Option<&Value>) {
        let installed: Vec<String> = installed_hf
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|i| text(i.get("repo")).to_ascii_lowercase())
            .filter(|r| !r.is_empty())
            .collect();
        for r in &mut self.results {
            let Some(obj) = r.as_object_mut() else { continue };
            let rr = text(obj.get("repo")).to_ascii_lowercase();
            let is_dl = downloading && !repo.is_empty() && rr == repo.to_ascii_lowercase();
            obj.insert("downloading".into(), Value::Bool(is_dl));
            if is_dl {
                obj.insert("download_pct".into(), serde_json::json!(pct));
            }
            if installed.contains(&rr) {
                obj.insert("installed".into(), Value::Bool(true));
            }
        }
    }

    /// `Start-HfDownload` came back.
    pub fn download_started(&mut self, answer: &Answer, active_id: &str) -> HfProgressed {
        if (answer.code == 200 || answer.code == 202) && answer.ok() {
            let repo = text(answer.get("repo"));
            self.watching = true;
            self.watched_repo = repo.clone();
            self.mark(&repo, true, 1.0, None);
            return HfProgressed {
                progress: Some(Progress {
                    pct: 1.0,
                    text: format!("Downloading {repo}..."),
                    tone: Tone::Accent,
                }),
                status: None,
                downloading: true,
                ended: false,
                view: self.view(active_id),
            };
        }
        let status = if answer.get("gated").is_some_and(truthy) {
            Line::new(
                "That model needs a Hugging Face login, so Koaxia TTS cannot download it.",
                Tone::Warn,
            )
        } else if answer.code == 409 {
            Line::new(
                "Another download is running. Wait for it, or cancel it, then try again.",
                Tone::Warn,
            )
        } else if !answer.answered() {
            Line::new(
                "The TTS server did not answer. Click Start server at the top first.",
                Tone::Bad,
            )
        } else {
            Line::new(format!("Download failed: {}", answer.error_text()), Tone::Bad)
        };
        self.watching = false;
        HfProgressed {
            progress: None,
            status: Some(status),
            downloading: false,
            ended: false,
            view: self.view(active_id),
        }
    }

    /// `Request-HfStatus` came back. `None`: nothing to change (no answer, or no download this tab follows).
    pub fn status(&mut self, answer: &Answer, active_id: &str) -> Option<HfProgressed> {
        if answer.code != 200 || !answer.body.is_object() {
            return None;
        }
        let repo = text(answer.get("repo"));
        let pct = answer
            .get("pct")
            .and_then(number)
            .unwrap_or(0.0)
            .clamp(0.0, 100.0)
            .round_ties_even();
        let installed = answer.get("installed_hf");
        if answer.get("downloading").is_some_and(truthy) {
            self.watching = true;
            if !repo.is_empty() {
                self.watched_repo = repo.clone();
            }
            let msg = match text(answer.get("status")) {
                m if m.is_empty() => format!("Downloading {repo}..."),
                m => m,
            };
            self.mark(&repo, true, pct, installed);
            return Some(HfProgressed {
                progress: Some(Progress {
                    pct,
                    text: format!("{}%  {DOT}  {msg}", pct as i64),
                    tone: Tone::Accent,
                }),
                status: None,
                downloading: true,
                ended: false,
                view: self.view(active_id),
            });
        }
        if !self.watching {
            return None;
        }
        // The download this tab was following has ended: say how.
        self.watching = false;
        let err = text(answer.get("error"));
        let progress = if err.to_ascii_lowercase().starts_with("gated") || answer.get("needs_login").is_some_and(truthy)
        {
            Progress {
                pct: 0.0,
                text: "That model needs a Hugging Face login, so Koaxia TTS cannot download it.".into(),
                tone: Tone::Warn,
            }
        } else if err.eq_ignore_ascii_case("cancelled") {
            Progress {
                pct: 0.0,
                text: "Download cancelled.".into(),
                tone: Tone::Muted,
            }
        } else if !err.is_empty() {
            Progress {
                pct: 0.0,
                text: format!("Download failed: {err}"),
                tone: Tone::Bad,
            }
        } else if self.watched_repo.is_empty() || in_list(installed, &self.watched_repo) {
            Progress {
                pct: 100.0,
                text: "Download finished. Press Use model to switch Kafka to it.".into(),
                tone: Tone::Ok,
            }
        } else {
            // No error, yet the model is not there: the server restarted or stopped it.
            Progress {
                pct: 0.0,
                text: "The download stopped before it finished. Try it again.".into(),
                tone: Tone::Warn,
            }
        };
        self.watched_repo.clear();
        self.mark("", false, 0.0, installed);
        Some(HfProgressed {
            progress: Some(progress),
            status: None,
            downloading: false,
            ended: true,
            view: self.view(active_id),
        })
    }

    /// Whether the tab follows a download it started (or saw running).
    pub fn watching(&self) -> bool {
        self.watching
    }
}

/// Whether `repo` is in `/hf/status`'s `installed_hf` list.
fn in_list(installed_hf: Option<&Value>, repo: &str) -> bool {
    installed_hf
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|i| text(i.get("repo")).eq_ignore_ascii_case(repo))
}

/// `Invoke-HfUse` came back.
pub fn hf_used(answer: &Answer) -> Line {
    if answer.is_2xx() && answer.ok() {
        if text(answer.get("action")).eq_ignore_ascii_case("downloading") {
            Line::new("Downloading it first. Kafka switches to it when it is ready.", Tone::Ok)
        } else {
            Line::new("Switching models. Piper speaks while the new one loads.", Tone::Ok)
        }
    } else if !answer.answered() {
        Line::new(
            "The TTS server did not answer. Click Start server at the top first.",
            Tone::Bad,
        )
    } else {
        Line::new(
            format!(
                "Could not switch: {}. Try again in a moment; if it keeps failing, press Restart at the bottom left of this window.",
                answer.error_text()
            ),
            Tone::Bad,
        )
    }
}

/// `Get-HfActiveId`: the model in use, as `/health` names it ("" when it does not).
pub fn active_id(health: Option<&Value>) -> String {
    text(health.and_then(|h| h.get("model_id")))
}

#[cfg(test)]
mod tests;

//! The Models tab and the live readout (C5): one card per model the server lists (`GET /models`, `POST /model`,
//! `POST /model/delete`), voice stability and memory (`/voice-settings`, `POST /unload`), this PC
//! (`GET /hardware`), Find more voices (`/hf/search`, `/hf/download`, `/hf/status`, `/hf/cancel`, Use), and
//! the CPU, GPU and model readout (`system_stats`). SoVITS speed and pause are local file settings.
//!
//! Every server call goes through `kafka_app_core::models::call` on `server_api`, off the main thread, with
//! the WPF app's timeout for it. The words the tab shows come from `kafka_app_core::models` and
//! `kafka_app_core::sysstats`; this file only runs the calls and keeps what the next call needs.

use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use kafka_app_core::models::{
    self, Answer, HfProgressed, HfSearch, HfSearched, HfView, Line, ModelAction, ModelsPanel, SettingsChange,
    VoiceSettingsView, timeouts,
};
use kafka_app_core::server::tuning::{self, Change, PAUSE, SPEED, Tuning};
use kafka_app_core::server::voices::OwnVoices;
use kafka_app_core::server_api::{Client, Method};
use kafka_app_core::sysstats::{self, Monitor, SystemStats};
use kafka_app_core::{health, paths};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::State;

use crate::host::HostState;

super::area_commands![
    models_panel,
    model_use,
    model_remove,
    voice_settings,
    voice_tuning,
    set_stability,
    set_idle_unload,
    free_vram,
    hardware_line,
    hf_search,
    hf_view,
    hf_download,
    hf_status,
    hf_cancel,
    hf_use,
    system_stats,
    system_stats_pause
];

/// What the tab's calls leave for the next one: the search and its download, the last settings and
/// hardware read. Never held across a call to the server.
#[derive(Default)]
struct Tab {
    hf: HfSearch,
    models: Option<Value>,
    settings: Option<Value>,
    hardware: Option<Value>,
}

static TAB: LazyLock<Mutex<Tab>> = LazyLock::new(Mutex::default);
/// The readout's sampler (CPU times, the PDH query). Its own lock: a long search never holds up a reading.
static MONITOR: LazyLock<Mutex<Monitor>> = LazyLock::new(Mutex::default);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `f` on a blocking thread (HTTP, PDH), never on the main thread.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())
}

fn get(client: Client, path: &str, timeout: std::time::Duration) -> Answer {
    models::call(&client, Method::Get, path, None, timeout)
}

fn post(client: Client, path: &str, body: Value, timeout: std::time::Duration) -> Answer {
    models::call(&client, Method::Post, path, Some(&body), timeout)
}

/// Refuses a call that would reach Hugging Face while only the kit's voices are allowed (owner, 2026-12-15): the
/// page greys these out, and an edited page cannot run them either.
fn pack_only() -> Result<(), String> {
    if models::PACK_ONLY {
        Err(models::PACK_ONLY_TIP.into())
    } else {
        Ok(())
    }
}

fn id_arg(raw: &str) -> Result<String, String> {
    models::clean_id(raw).ok_or_else(|| format!("not a model the server knows: {raw:.60}"))
}

// ---- The cards ----

/// One card per model in `GET /models` (the last list read, with nothing to press, while the server is off).
#[tauri::command]
async fn models_panel(host: State<'_, HostState>) -> Result<ModelsPanel, String> {
    let client = host.client();
    // The last /health answer's state word: the chosen model's card says SELECTED while it is not loaded.
    let server_state = host.life.status().state;
    blocking(move || {
        let a = get(client, "/models", timeouts::MODELS);
        let list = a
            .get("models")
            .filter(|l| a.code == 200 && l.as_array().is_some_and(|l| !l.is_empty()));
        let mut tab = lock(&TAB);
        match list {
            Some(list) => {
                tab.models = Some(list.clone());
                ModelsPanel {
                    hint: models::own_voice_hint(Some(list), has_own_voice()),
                    ..models::models_panel_in(Some(list), &server_state)
                }
            }
            None => models::models_offline(tab.models.as_ref()),
        }
    })
    .await
}

/// Whether the player has a voice of their own, whichever server runs.
fn has_own_voice() -> bool {
    !OwnVoices::of_this_user(|_| true).specs().is_empty()
}

/// A card's button: switch to the model (downloading it first when it is not there yet).
#[tauri::command]
async fn model_use(host: State<'_, HostState>, id: String) -> Result<ModelAction, String> {
    let (client, id) = (host.client(), id_arg(&id)?);
    // Only the kit's voices for now: a model outside it would be fetched from Hugging Face.
    if !models::may_use(&id, lock(&TAB).models.as_ref()) {
        return Err(models::PACK_ONLY_TIP.into());
    }
    blocking(move || models::model_switched(&post(client, "/model", json!({ "id": id }), timeouts::MODEL_SWITCH))).await
}

/// A card's Remove (the page has asked first): deletes the downloaded files.
#[tauri::command]
async fn model_remove(host: State<'_, HostState>, id: String) -> Result<ModelAction, String> {
    let (client, id) = (host.client(), id_arg(&id)?);
    blocking(move || {
        models::model_removed(&post(
            client,
            "/model/delete",
            json!({ "id": id }),
            timeouts::MODEL_SWITCH,
        ))
    })
    .await
}

// ---- SoVITS speed and pause ----

#[derive(Serialize)]
pub struct VoiceTuning {
    speed: f32,
    pause: f32,
    speed_range: (f32, f32),
    pause_range: (f32, f32),
    recipe: bool,
}

/// The worker checks this user's own-voice.json before every line, including a phrase-cache hit.
/// No change means a read. No server call or restart is needed, even while the voice is resting.
#[tauri::command]
async fn voice_tuning(change: Option<Change>) -> Result<VoiceTuning, String> {
    blocking(move || {
        let dir = paths::data_dir();
        let result = match change {
            Some(action) => tuning::change(&dir, action),
            None => tuning::read(&dir),
        };
        let value = result.map_err(|e| {
            let action = if change.is_some() { "save" } else { "read" };
            crate::host::log(&format!("Could not {action} SoVITS speed and pause: {e}"));
            format!("Could not {action} speed and pause. Check the logs folder and press F5 to refresh.")
        })?;
        Ok(VoiceTuning {
            speed: value.speed,
            pause: value.pause,
            speed_range: (SPEED.0, SPEED.1),
            pause_range: (PAUSE.0, PAUSE.1),
            recipe: value == Tuning::RECIPE,
        })
    })
    .await?
}

// ---- Voice stability and memory ----

/// `GET /voice-settings`: which chips are on.
#[tauri::command]
async fn voice_settings(host: State<'_, HostState>) -> Result<VoiceSettingsView, String> {
    let client = host.client();
    blocking(move || {
        let a = get(client, "/voice-settings", timeouts::SETTINGS_GET);
        let mut tab = lock(&TAB);
        // A read that fails keeps what was read last (Request-VoiceSettings); the page says "Server offline"
        // itself when /health says so.
        if a.code == 200 && a.body.is_object() {
            tab.settings = Some(a.body);
        }
        models::voice_settings_view(tab.settings.as_ref())
    })
    .await
}

fn settings_changed(client: Client, body: Value, timeout: std::time::Duration, idle: bool) -> SettingsChange {
    let a = post(client, "/voice-settings", body, timeout);
    let mut tab = lock(&TAB);
    let change = if idle {
        models::idle_set(&a, tab.settings.as_ref())
    } else {
        models::stability_set(&a, tab.settings.as_ref())
    };
    if change.ok {
        tab.settings = Some(a.body);
    }
    change
}

/// A stability chip: `deterministic`, `consistent` or `expressive` (Steady, Balanced, Expressive).
#[tauri::command]
async fn set_stability(host: State<'_, HostState>, preset: String) -> Result<SettingsChange, String> {
    let client = host.client();
    let preset = models::STABILITY_PRESETS
        .iter()
        .map(|(p, _, _)| *p)
        .find(|p| p.eq_ignore_ascii_case(preset.trim()))
        .ok_or_else(|| format!("not a stability preset: {preset:.40}"))?;
    blocking(move || settings_changed(client, json!({ "consistency": preset }), timeouts::STABILITY_SET, false)).await
}

/// An idle chip: unload the voice after this many idle minutes (0: never).
#[tauri::command]
async fn set_idle_unload(host: State<'_, HostState>, minutes: f64) -> Result<SettingsChange, String> {
    let client = host.client();
    let minutes = models::idle_chip(minutes).ok_or_else(|| format!("not an idle choice: {minutes}"))?;
    blocking(move || {
        settings_changed(
            client,
            json!({ "idle_unload_minutes": minutes }),
            timeouts::IDLE_SET,
            true,
        )
    })
    .await
}

/// Free VRAM now (`POST /unload`): ends the worker; the next line starts it again.
#[tauri::command]
async fn free_vram(host: State<'_, HostState>) -> Result<Line, String> {
    let (client, sovits) = (host.client(), host.life.status().sovits);
    blocking(move || {
        let a = post(client, "/unload", json!({}), timeouts::UNLOAD);
        models::vram_freed(&a, sovits)
    })
    .await
}

// ---- This PC ----

/// This PC's line from `GET /hardware` (the last one read when the server does not answer now).
#[tauri::command]
async fn hardware_line(host: State<'_, HostState>) -> Result<String, String> {
    let client = host.client();
    blocking(move || {
        let a = get(client, "/hardware", timeouts::HARDWARE);
        let mut tab = lock(&TAB);
        if a.code == 200 && a.body.is_object() {
            tab.hardware = Some(a.body);
        } else if tab.hardware.is_none() {
            return models::HARDWARE_RETRY.to_string();
        }
        models::hardware_line(tab.hardware.as_ref())
    })
    .await
}

// ---- Find more voices ----

/// Searches Hugging Face (through the server) for text-to-speech models, checked against this PC.
/// `active_id`: the model `/health` names, whose row says ACTIVE.
#[tauri::command]
async fn hf_search(host: State<'_, HostState>, query: String, active_id: String) -> Result<HfSearched, String> {
    pack_only()?;
    let client = host.client();
    blocking(move || {
        let a = get(client, &models::hf_search_path(&query), timeouts::HF_SEARCH);
        let mut tab = lock(&TAB);
        if let Some(hw) = a.get("hardware").filter(|h| h.is_object()) {
            tab.hardware = Some(hw.clone());
        }
        tab.hf.searched(&a, &active_id)
    })
    .await
}

/// The result rows again (the model in use changed).
#[tauri::command]
async fn hf_view(active_id: String) -> Result<HfView, String> {
    blocking(move || lock(&TAB).hf.view(&active_id)).await
}

/// Starts downloading one repo (one download at a time).
#[tauri::command]
async fn hf_download(host: State<'_, HostState>, repo: String, active_id: String) -> Result<HfProgressed, String> {
    pack_only()?;
    let (client, repo) = (host.client(), id_arg(&repo)?);
    blocking(move || {
        let a = post(client, "/hf/download", json!({ "repo": repo }), timeouts::HF_DOWNLOAD);
        lock(&TAB).hf.download_started(&a, &active_id)
    })
    .await
}

/// The download's progress (`null`: nothing to change).
#[tauri::command]
async fn hf_status(host: State<'_, HostState>, active_id: String) -> Result<Option<HfProgressed>, String> {
    let client = host.client();
    blocking(move || {
        let a = get(client, "/hf/status", timeouts::HF_STATUS);
        lock(&TAB).hf.status(&a, &active_id)
    })
    .await
}

#[derive(Serialize)]
pub struct Cancelled {
    cancelled: bool,
}

/// Stops the download (the page then reads `hf_status`, which says it was cancelled).
#[tauri::command]
async fn hf_cancel(host: State<'_, HostState>) -> Result<Cancelled, String> {
    let client = host.client();
    blocking(move || {
        let a = post(client, "/hf/cancel", json!({}), timeouts::HF_CANCEL);
        Cancelled {
            cancelled: a.get("cancelled").is_some_and(|c| c.as_bool() == Some(true)),
        }
    })
    .await
}

/// A row's Use: switch Kafka to a downloaded model she can speak with.
#[tauri::command]
async fn hf_use(host: State<'_, HostState>, id: String) -> Result<Line, String> {
    let (client, id) = (host.client(), id_arg(&id)?);
    if !models::may_use(&id, lock(&TAB).models.as_ref()) {
        return Err(models::PACK_ONLY_TIP.into());
    }
    blocking(move || models::hf_used(&post(client, "/model", json!({ "id": id }), timeouts::MODEL_SWITCH))).await
}

// ---- The live readout ----

/// The card Windows calls the fast one, looked up once.
fn fast_card() -> Option<&'static str> {
    static CARD: LazyLock<Option<String>> = LazyLock::new(|| kafka_sovits::Card::fast().map(|c| c.name));
    CARD.as_deref()
}

/// One reading of the CPU, the GPU and the loaded model. `health`: the last `/health` the frame read (the
/// health command), so the readout adds no call to the server. The page asks every 2 s while the window
/// can be seen, and calls [`system_stats_pause`] when it cannot.
#[tauri::command]
async fn system_stats(health: Option<Value>) -> Result<SystemStats, String> {
    blocking(move || {
        let mut monitor = lock(&MONITOR);
        let (cpu, gpu) = monitor.sample();
        let mut stats = sysstats::system_stats(cpu, gpu.as_ref(), health.as_ref().filter(|h| h.is_object()));
        stats.gpu_error = monitor.gpu_error().map(str::to_string);
        // SoVITS takes the card Windows calls the fast one, which on a PC with two may not be the one read above.
        if health.as_ref().is_some_and(health::speaks_with_sovits)
            && let Some(card) = fast_card()
        {
            stats.voice = health::voice_card(health.as_ref(), Some(card));
        }
        stats
    })
    .await
}

/// The window cannot be seen: close the GPU query until the next reading.
#[tauri::command]
async fn system_stats_pause() -> Result<(), String> {
    blocking(|| lock(&MONITOR).pause()).await
}

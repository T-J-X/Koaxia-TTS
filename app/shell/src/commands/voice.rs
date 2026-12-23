//! The Voice tab and the frame's own commands: the player's name (`PlayerName`), the voice's name, speaking
//! a test line through the exe's speak mode and stopping it, the footer's bridge summary, and the Setup
//! Guide.
//!
//! Speaking: [`speak`] runs this exe again as `--speak --voice <name> --text <line>` (hidden), which
//! speaks through SAPI and exits ([`speak_mode`]); the bridge DLL is only ever loaded into that process.
//! While it runs, a thread reads its sound level and emits [`LEVEL_EVENT`] every 65 ms, then
//! [`DONE_EVENT`] once it has ended (spoken, failed, or stopped).

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use kafka_app_core::health::{self, BridgeLog, BridgeSummary};
use kafka_app_core::paths;
use kafka_app_core::speech::{self, SpeakExit, SpeakRequest};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use crate::host::HostState;

super::area_commands![
    voice_info,
    set_player_name,
    speak,
    stop_speaking,
    bridge_summary,
    open_guide
];

/// `{ id, level }` while a line is spoken: how loud she is now (0..1).
pub const LEVEL_EVENT: &str = "voice://level";
/// `{ id, secs, outcome }` once it has ended: `spoken`, `default_voice`, `failed` or `stopped`.
pub const DONE_EVENT: &str = "voice://done";

/// A line's speak process, and whether Stop ended it. Each line has its own (its follow thread holds it to
/// the end); [`CURRENT`] points at the newest.
struct Speaking {
    child: Child,
    stopped: bool,
}

type Line = Arc<Mutex<Speaking>>;

/// The line Stop ends. Held across stop, spawn and store in [`speak`], so two quick lines never leave a
/// process that nothing can stop.
static CURRENT: Mutex<Option<Line>> = Mutex::new(None);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Serialize)]
pub struct VoiceInfo {
    /// The saved name as the greeting says it (empty: none saved).
    player_name: String,
    /// The SAPI voice WoW picks (`Spoken Players Kafka`), named by its token.
    voice_name: String,
}

/// The player's name and the voice's name, from the registry.
#[tauri::command(async)]
fn voice_info() -> VoiceInfo {
    VoiceInfo {
        player_name: health::clean_player_name(&saved_player_name().unwrap_or_default()),
        voice_name: voice_name(),
    }
}

#[derive(Serialize)]
pub struct SavedName {
    /// The name as it was saved (cleaned: `kafka_app_core::health::clean_player_name`).
    name: String,
}

/// Cleans and saves the player's name (`HKCU\SOFTWARE\KafkaTTS\PlayerName`).
#[tauri::command(async)]
fn set_player_name(name: String) -> Result<SavedName, String> {
    let name = health::clean_player_name(&name);
    save_player_name(&name).map_err(|e| format!("the name was not saved: {e}"))?;
    Ok(SavedName { name })
}

#[derive(Serialize)]
pub struct Started {
    id: u64,
}

#[derive(Clone, Serialize)]
struct Level {
    id: u64,
    level: f64,
}

#[derive(Clone, Serialize)]
struct Done {
    id: u64,
    secs: f64,
    outcome: &'static str,
}

/// Speaks `text` with the Kafka voice through the speak mode. A line already being spoken is stopped first.
#[tauri::command(async)]
fn speak<R: Runtime>(app: AppHandle<R>, text: String) -> Result<Started, String> {
    let text = speech::speakable(&text).ok_or("there is nothing to say")?;
    let voice = voice_name();
    let exe = std::env::current_exe().map_err(|e| format!("the app cannot find itself: {e}"))?;
    let mut current = lock(&CURRENT);
    if let Some(line) = current.take() {
        stop(&line);
    }
    let child = super::app::hidden(Command::new(&exe).args(speech::speak_args(&SpeakRequest { voice, text })))
        .spawn()
        .map_err(|e| format!("the speak mode did not start: {e}"))?;
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let pid = child.id();
    let line: Line = Arc::new(Mutex::new(Speaking { child, stopped: false }));
    let followed = Arc::clone(&line);
    let thread = std::thread::Builder::new().name("speech-level".into());
    if let Err(e) = thread.spawn(move || follow(app, id, pid, followed)) {
        // Nothing would follow it or report it: it must not go on speaking.
        let _ = lock(&line).child.kill();
        return Err(format!("the speech meter did not start: {e}"));
    }
    *current = Some(line);
    Ok(Started { id })
}

/// Stops the line being spoken (Esc, the Stop button). False when nothing was being spoken.
#[tauri::command(async)]
fn stop_speaking() -> bool {
    stop_current()
}

/// What the footer says about WoW and the bridge's last line (`%LOCALAPPDATA%\KafkaTTS\bridge.log`). The
/// page asks with every status poll; the log is read again only when its size or time changed. Whether the WoW in it
/// still runs, and the player's clock, are looked at each time.
#[tauri::command(async)]
fn bridge_summary() -> BridgeSummary {
    /// The log's size and time when it was last read, and what it held.
    type Seen = (Option<(u64, SystemTime)>, BridgeLog);
    static LAST: Mutex<Option<Seen>> = Mutex::new(None);
    let log = paths::bridge_log(&paths::data_dir());
    let stamp = std::fs::metadata(&log)
        .ok()
        .and_then(|m| Some((m.len(), m.modified().ok()?)));
    let held = {
        let mut last = lock(&LAST);
        match last.as_ref() {
            Some((seen, held)) if stamp.is_some() && *seen == stamp => held.clone(),
            _ => {
                let held = BridgeLog::read(&log);
                *last = Some((stamp, held.clone()));
                held
            }
        }
    };
    held.summary(utc_offset(), running_wows)
}

/// Opens the Setup Guide (`tutorial.html` in the install folder) in the browser.
#[tauri::command(async)]
fn open_guide(host: State<'_, HostState>) -> Result<(), String> {
    let guide = guide_candidates(&host.install_dir)
        .into_iter()
        .find(|p| p.is_file())
        .ok_or("the Setup Guide (tutorial.html) is not in the install folder")?;
    super::app::open_in_browser(&guide.to_string_lossy()).map_err(|e| format!("the browser did not open: {e}"))
}

/// Where the guide may be: the install folder (the installed kit), or `install\` beside it (a checkout).
fn guide_candidates(install_dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![
        install_dir.join("tutorial.html"),
        install_dir.join("install").join("tutorial.html"),
    ];
    if let Some(parent) = install_dir.parent() {
        out.push(parent.join("tutorial.html"));
        out.push(parent.join("install").join("tutorial.html"));
    }
    out
}

/// Ends the line being spoken; it is reported as stopped. True when one was. The host calls it too, when
/// the window is hidden, quit or closed (`Stop-ActiveSpeech` in `Hide-AppWindow`).
pub(crate) fn stop_current() -> bool {
    lock(&CURRENT).take().is_some_and(|line| stop(&line))
}

/// Ends one line's process if it is still running, marking it stopped. True when it was running.
fn stop(line: &Line) -> bool {
    let mut speaking = lock(line);
    if speaking.stopped || !matches!(speaking.child.try_wait(), Ok(None)) {
        return false;
    }
    speaking.stopped = true;
    let _ = speaking.child.kill();
    true
}

/// A lock that a panic elsewhere does not break for good (the state is a child handle and a flag).
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Emits the level of line `id` every tick until its process ends, then how it ended.
fn follow<R: Runtime>(app: AppHandle<R>, id: u64, pid: u32, line: Line) {
    let started = Instant::now();
    let mut meter = Meter::new(pid);
    let mut tick: u64 = 0;
    let mut seen = true;
    let outcome = loop {
        let ended = {
            let mut speaking = lock(&line);
            match speaking.child.try_wait() {
                Ok(None) => None,
                Ok(Some(status)) => Some(if speaking.stopped {
                    "stopped"
                } else {
                    outcome(status.code())
                }),
                Err(_) => Some("failed"),
            }
        };
        if let Some(outcome) = ended {
            break outcome;
        }
        // Nobody sees the level while the window is hidden or minimised: no meter read, no event.
        if tick.is_multiple_of(8) {
            seen = window_seen(&app);
        }
        if seen {
            let level = speech::speech_level(meter.peak(), tick);
            let _ = app.emit(LEVEL_EVENT, Level { id, level });
        }
        tick += 1;
        std::thread::sleep(Duration::from_millis(speech::LEVEL_TICK_MS));
    };
    drop(meter);
    {
        let mut current = lock(&CURRENT);
        if current.as_ref().is_some_and(|c| Arc::ptr_eq(c, &line)) {
            *current = None;
        }
    }
    let secs = (started.elapsed().as_secs_f64() * 10.0).round() / 10.0;
    let _ = app.emit(DONE_EVENT, Done { id, secs, outcome });
}

/// Whether the main window can be seen (shown and not minimised). No window: as if seen.
fn window_seen<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.get_webview_window("main")
        .is_none_or(|w| w.is_visible().unwrap_or(true) && !w.is_minimized().unwrap_or(false))
}

/// Ends a line still being spoken when the app exits: nothing could stop it after that.
pub fn plugin<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("voice")
        .on_event(|_app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                stop_current();
            }
        })
        .build()
}

fn outcome(code: Option<i32>) -> &'static str {
    match code.and_then(SpeakExit::from_code) {
        Some(SpeakExit::Spoken) => "spoken",
        Some(SpeakExit::DefaultVoice) => "default_voice",
        _ => "failed",
    }
}

/// The speak mode (`--speak ...` as the first argument): speaks the line and exits with a
/// [`SpeakExit`] code. Returns without doing anything when the exe was not started in this mode.
/// `main` calls it first, before the single instance check and the window.
pub fn speak_mode() {
    let Some(parsed) = speech::parse_speak_args(std::env::args_os().skip(1)) else {
        return;
    };
    let exit = match parsed {
        Ok(request) => speak_now(&request),
        Err(why) => {
            eprintln!("{why}");
            SpeakExit::Usage
        }
    };
    std::process::exit(exit.code());
}

#[cfg(windows)]
fn speak_now(request: &SpeakRequest) -> SpeakExit {
    kafka_app_core::win::speech::speak(request)
}

#[cfg(not(windows))]
fn speak_now(_request: &SpeakRequest) -> SpeakExit {
    SpeakExit::Failed
}

/// The saved name (`PlayerName`), as it is in the registry.
#[cfg(windows)]
fn saved_player_name() -> Option<String> {
    kafka_app_core::win::settings::player_name()
}

#[cfg(not(windows))]
fn saved_player_name() -> Option<String> {
    None
}

/// The Kafka voice's name: its token's (`TokenKey`) default value.
#[cfg(windows)]
pub(super) fn voice_name() -> String {
    use kafka_app_core::win::settings;
    settings::voice_name(&settings::token_key())
}

#[cfg(not(windows))]
pub(super) fn voice_name() -> String {
    speech::DEFAULT_VOICE_NAME.into()
}

#[cfg(windows)]
fn save_player_name(name: &str) -> std::io::Result<()> {
    kafka_app_core::win::settings::set_player_name(name)
}

#[cfg(not(windows))]
fn save_player_name(_name: &str) -> std::io::Result<()> {
    Err(std::io::Error::other("the registry is Windows only"))
}

/// The process ids of the WoWs that run now.
#[cfg(windows)]
fn running_wows() -> Vec<u32> {
    kafka_app_core::win::process::wow_processes()
}

#[cfg(not(windows))]
fn running_wows() -> Vec<u32> {
    Vec::new()
}

/// How many minutes the player's clock is ahead of UTC.
#[cfg(windows)]
fn utc_offset() -> i32 {
    kafka_app_core::win::time::utc_offset_minutes()
}

#[cfg(not(windows))]
fn utc_offset() -> i32 {
    0
}

/// The speak process's peak meter (COM on the level thread), or no meter off Windows.
#[cfg(windows)]
struct Meter(Option<kafka_app_core::win::speech::PeakMeter>);

#[cfg(windows)]
impl Meter {
    fn new(pid: u32) -> Self {
        let com = kafka_app_core::win::speech::start_meter_thread();
        Meter(com.then(|| kafka_app_core::win::speech::PeakMeter::new(pid)))
    }

    fn peak(&mut self) -> Option<f32> {
        self.0.as_mut().and_then(|m| m.peak())
    }
}

#[cfg(windows)]
impl Drop for Meter {
    /// The meter's COM objects go first, then COM ends on the thread.
    fn drop(&mut self) {
        if self.0.take().is_some() {
            kafka_app_core::win::speech::end_meter_thread();
        }
    }
}

#[cfg(not(windows))]
struct Meter;

#[cfg(not(windows))]
impl Meter {
    fn new(_pid: u32) -> Self {
        Meter
    }

    fn peak(&mut self) -> Option<f32> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guide_is_looked_for_in_the_install_folder_first() {
        let dir = Path::new("kit").join("KafkaTTS");
        let found = guide_candidates(&dir);
        assert_eq!(found[0], dir.join("tutorial.html"));
        assert_eq!(found[1], dir.join("install").join("tutorial.html"));
        assert_eq!(found.len(), 4);
    }

    #[test]
    fn outcomes_by_exit_code() {
        assert_eq!(outcome(Some(0)), "spoken");
        assert_eq!(outcome(Some(SpeakExit::DefaultVoice.code())), "default_voice");
        assert_eq!(outcome(Some(SpeakExit::Failed.code())), "failed");
        assert_eq!(outcome(Some(1)), "failed");
        assert_eq!(outcome(None), "failed");
    }

    #[test]
    fn nothing_to_stop_at_first() {
        assert!(!stop_current());
    }
}

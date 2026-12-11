//! The host: one app (the mutex and the show and exit events), the window hidden to the tray and shown again,
//! Quit, and the server it starts and keeps running. A port of the `APP:BEGIN..APP:END` block of
//! `install/helper-ui.ps1` and the server functions of `install/common.ps1`.
//!
//! True Kafka TTS is one app, like any tray app: X (and Alt+F4) hides the window to the tray; the tray icon
//! opens it (click) or its menu (right-click); Quit in that menu ends the app and stops the server it
//! started (supervisor, model worker, Piper), leaving `app-quit.flag` so that nothing starts the voice again
//! until the app is opened. Opening the app starts the server when it is not running, and starts it again if
//! it stops.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use kafka_app_core::health::{self, LiveStatus};
use kafka_app_core::launch::{self, Launch, ServerSettings};
use kafka_app_core::server_api::{self, Client};
use kafka_app_core::supervise::{self, Supervision};
use kafka_app_core::{paths, tray as tray_core};
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, Runtime, Window, WindowEvent};

use crate::tray;

/// The main window's label (`tauri.conf.json`).
pub const MAIN: &str = "main";
/// What the page hears when the window is shown or hidden (to the tray, or minimised): `"shown"` or
/// `"hidden"`. The frame pauses the hero and stops speaking on `"hidden"`.
pub const VISIBILITY_EVENT: &str = "app://visibility";
/// Check for updates in the tray menu: the window is shown and the page checks (the update banner).
pub const CHECK_UPDATES_EVENT: &str = "app://check-updates";
/// Start or Restart from the tray menu: `{ action: "Start" | "Restart", phase: "begin" | "done", how }`, so
/// the page can say "Restarting Kafka server..." as its own Restart button does.
pub const SERVER_EVENT: &str = "app://server";
/// How often the host reads `/health` for the tray and the supervision (the WPF app's poll).
const POLL: Duration = Duration::from_millis(3500);
/// How long Quit waits for the server's processes to end (`Stop-KafkaServer`).
const STOP_WAIT: Duration = Duration::from_secs(15);
/// The registry values under `HKCU\SOFTWARE\KafkaTTS`.
pub const QUIT_WITHOUT_ASKING: &str = "QuitWithoutAsking";
pub const TRAY_HINT_SHOWN: &str = "TrayHintShown";

/// The command line: `--minimized` (the logon task: start hidden in the tray).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Args {
    pub minimized: bool,
}

impl Args {
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Args {
        let minimized = args.into_iter().skip(1).any(|a| {
            a.to_str().is_some_and(|a| {
                let a = a.trim_start_matches(['-', '/']);
                a.eq_ignore_ascii_case("minimized") || a.eq_ignore_ascii_case("startminimized")
            })
        });
        Args { minimized }
    }
}

/// Shared by every command (`tauri::State<HostState>`).
pub struct HostState {
    pub client: Client,
    /// The kit's install folder (where `kit-version.txt` is): the exe's folder.
    pub install_dir: PathBuf,
    pub life: Lifecycle,
}

impl HostState {
    /// `owns_server`: whether this app starts and supervises the server (not in a smoke test).
    pub fn new(args: &Args, owns_server: bool) -> Self {
        let install_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        let env = |name: &str| std::env::var(name).ok();
        let test_settings = ServerSettings::from_test_env(env);
        let port = launch::test_port(env)
            .or_else(installed_port)
            .unwrap_or(server_api::DEFAULT_PORT);
        HostState {
            client: Client::new(port),
            install_dir,
            life: Lifecycle {
                minimized_start: args.minimized,
                owns_server,
                test_settings,
                quitting: AtomicBool::new(false),
                hint_shown: AtomicBool::new(false),
                server_op: Mutex::new(()),
                supervision: Mutex::new(Supervision::new()),
                last: Mutex::new(None),
                visible: Mutex::new(None),
                #[cfg(windows)]
                job: Mutex::new(new_job()),
            },
        }
    }
}

/// The job for the server, made at start so that it is ready the moment a server is spawned.
#[cfg(windows)]
fn new_job() -> Option<kafka_app_core::win::job::Job> {
    kafka_app_core::win::job::Job::kill_on_close()
        .map_err(|e| log(&format!("no job for the server: {e}")))
        .ok()
}

/// The app's own state: quitting, the server it runs, and what it last saw.
pub struct Lifecycle {
    pub minimized_start: bool,
    pub owns_server: bool,
    /// Test-only server values from the environment (Windows CI's stub server).
    test_settings: Option<ServerSettings>,
    quitting: AtomicBool,
    hint_shown: AtomicBool,
    /// One start, stop or restart at a time.
    server_op: Mutex<()>,
    supervision: Mutex<Supervision>,
    /// The last `/health` as the tray shows it, and whether the server answered.
    last: Mutex<Option<(LiveStatus, bool)>>,
    /// What the page was last told (`app://visibility`).
    visible: Mutex<Option<bool>>,
    /// The job the server this app started runs in.
    #[cfg(windows)]
    job: Mutex<Option<kafka_app_core::win::job::Job>>,
}

impl Lifecycle {
    pub fn quitting(&self) -> bool {
        self.quitting.load(Ordering::SeqCst)
    }

    /// The last status, and whether the server answered (before the first poll: checking, offline).
    pub fn status(&self) -> (LiveStatus, bool) {
        lock(&self.last)
            .clone()
            .unwrap_or_else(|| (health::checking("there"), false))
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `Write-AppLog`: a line in `%LOCALAPPDATA%\KafkaTTS\app.log` (moved to `app.log.1` past 200 KB). A log
/// that cannot be written is not an error.
pub fn log(text: &str) {
    let _ = paths::append_log(
        &paths::app_log(&paths::data_dir()),
        &paths::log_stamp(),
        text,
    );
}

/// The port the install chose (`HKLM\SOFTWARE\KafkaTTS\Port`).
fn installed_port() -> Option<u16> {
    #[cfg(windows)]
    {
        use kafka_app_core::win::registry::{Hive, read_number};
        read_number(Hive::LocalMachine, launch::SETTINGS_KEY, "Port")
            .and_then(|p| u16::try_from(p).ok())
            .filter(|&p| p != 0)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

// ---- One app ---------------------------------------------------------------------------------------------

/// What a start does: run (the first app; without the events if the mutex could not be made at all), or exit
/// (a second start, which has asked the first to show its window unless it was started minimized).
#[cfg(windows)]
pub enum Start {
    Run(Option<kafka_app_core::win::instance::AppInstance>),
    Exit,
}

#[cfg(windows)]
pub fn claim_instance(args: &Args) -> Start {
    use kafka_app_core::win::instance::{self, Claim};
    match instance::claim() {
        Ok(Claim::First(app)) => Start::Run(Some(app)),
        Ok(Claim::Second) => {
            if !args.minimized {
                // The first app may still be making its events: a short while to find them.
                let until = Instant::now() + Duration::from_secs(3);
                while !instance::signal(instance::SHOW_EVENT) && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            Start::Exit
        }
        Err(e) => {
            // One app is a convenience; the voice is the point.
            log(&format!("no app mutex: {e}"));
            Start::Run(None)
        }
    }
}

/// Listens for a second start (show) and the installer (exit) for the life of the app.
#[cfg(windows)]
fn watch_instance<R: Runtime>(
    app: &AppHandle<R>,
    instance: kafka_app_core::win::instance::AppInstance,
) {
    use kafka_app_core::win::instance::AppSignal;
    let app = app.clone();
    std::thread::Builder::new()
        .name("app-events".into())
        .spawn(move || {
            loop {
                match instance.wait() {
                    Ok(AppSignal::Exit) => {
                        exit_for_installer(&app);
                        return;
                    }
                    Ok(AppSignal::Show) => {
                        log("showing the window (the app was started again)");
                        show_main(&app);
                    }
                    Err(e) => {
                        // The app keeps its name for the rest of its life even so.
                        log(&format!("app event: {e}"));
                        std::mem::forget(instance);
                        return;
                    }
                }
            }
        })
        .expect("a thread for the app's events");
}

// ---- Start ---------------------------------------------------------------------------------------------

/// Builder setup: the tray icon and its menu window, the events, the poll; the window shown unless the app
/// started minimized (and has a tray icon to be opened from).
pub fn setup<R: Runtime>(
    app: &mut tauri::App<R>,
    #[cfg(windows)] instance: Option<kafka_app_core::win::instance::AppInstance>,
) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    #[cfg(windows)]
    kafka_app_core::win::notify::set_app_id("TJX.TrueKafkaTTS.VoiceStudio");

    let has_tray = match tray::create(&handle) {
        Ok(()) => true,
        Err(e) => {
            log(&format!("no tray icon: {e}"));
            false
        }
    };
    // Without a tray icon there is no menu to show, and a hidden window would keep the app alive once its
    // window is closed.
    if has_tray && let Err(e) = tray::create_menu_window(&handle) {
        log(&format!("no tray menu window: {e}"));
    }
    #[cfg(windows)]
    if let Some(instance) = instance {
        watch_instance(&handle, instance);
    }

    let state = handle.state::<HostState>();
    let life = &state.life;
    if life.owns_server {
        // Opening the app asks for the voice: a Quit before no longer keeps it down.
        if let Err(e) = paths::clear_quit_flag(&paths::data_dir()) {
            log(&format!("the quit flag could not be removed: {e}"));
        }
        log(&format!(
            "True Kafka TTS opened{} (pid {})",
            if life.minimized_start {
                " in the tray"
            } else {
                ""
            },
            std::process::id()
        ));
    }
    start_poll(&handle);

    if life.minimized_start && has_tray {
        set_visibility(&handle, false);
    } else {
        show_main(&handle);
    }
    Ok(())
}

/// Every [`POLL`]: `/health`, the tray icon's ring and tip, and the server kept running while the app is
/// open (`Update-TrayState`). The first poll starts a server that is not running (`the app opened`).
fn start_poll<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    std::thread::Builder::new()
        .name("health-poll".into())
        .spawn(move || {
            let mut first = true;
            let mut shown_colour = None;
            let mut shown_tip = String::new();
            loop {
                let state = app.state::<HostState>();
                if state.life.quitting() {
                    return;
                }
                let answer = state.client.health();
                let online = answer.is_some();
                let status = health::live_status(answer.as_ref(), state.client.port(), "there");
                if shown_colour != Some(status.colour) {
                    shown_colour = Some(status.colour);
                    tray::set_colour(&app, status.colour);
                }
                if shown_tip != status.tray_tip {
                    shown_tip.clone_from(&status.tray_tip);
                    tray::set_tip(&app, &status.tray_tip);
                }
                *lock(&state.life.last) = Some((status, online));

                if state.life.owns_server && !state.life.quitting() {
                    let now = Instant::now();
                    if first && !online {
                        start_server(&app, "the app opened");
                    } else if lock(&state.life.supervision).observe(now, online) {
                        start_server(&app, "it was not running");
                    }
                }
                first = false;
                std::thread::sleep(POLL);
            }
        })
        .expect("a thread for the health poll");
}

// ---- The window -------------------------------------------------------------------------------------------

/// Tells the page whether it can be seen, once per change.
pub fn set_visibility<R: Runtime>(app: &AppHandle<R>, shown: bool) {
    let state = app.state::<HostState>();
    let mut last = lock(&state.life.visible);
    if *last != Some(shown) {
        *last = Some(shown);
        let _ = app.emit_to(
            MAIN,
            VISIBILITY_EVENT,
            if shown { "shown" } else { "hidden" },
        );
    }
}

/// Whether the page can be seen now, as it was last told.
pub fn visibility<R: Runtime>(app: &AppHandle<R>) -> &'static str {
    if lock(&app.state::<HostState>().life.visible).unwrap_or(false) {
        "shown"
    } else {
        "hidden"
    }
}

/// `Show-AppWindow`: the window shown, restored and in front (over a full-screen game too, for a moment).
pub fn show_main<R: Runtime>(app: &AppHandle<R>) {
    if app.state::<HostState>().life.quitting() {
        return;
    }
    tray::hide_menu(app);
    let Some(w) = app.get_webview_window(MAIN) else {
        return;
    };
    let _ = w.show();
    if w.is_minimized().unwrap_or(false) {
        let _ = w.unminimize();
    }
    let _ = w.set_focus();
    let _ = w.set_always_on_top(true);
    let _ = w.set_always_on_top(false);
    set_visibility(app, true);
}

/// `Hide-AppWindow`: the window hidden to the tray; the first time ever, a balloon says the app still runs.
pub fn hide_main<R: Runtime>(app: &AppHandle<R>) {
    if let Some(w) = app.get_webview_window(MAIN) {
        let _ = w.hide();
    }
    set_visibility(app, false);
    let state = app.state::<HostState>();
    if !tray::exists(app) || state.life.hint_shown.swap(true, Ordering::SeqCst) || tray_hint_shown()
    {
        return;
    }
    if tray::balloon(app, tray_core::BALLOON_TITLE, tray_core::BALLOON_TEXT) {
        remember_tray_hint();
    } else {
        // Not shown: the next hide tries again.
        state.life.hint_shown.store(false, Ordering::SeqCst);
    }
}

fn tray_hint_shown() -> bool {
    #[cfg(windows)]
    {
        use kafka_app_core::win::registry::{Hive, read_flag};
        read_flag(Hive::CurrentUser, launch::SETTINGS_KEY, TRAY_HINT_SHOWN)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn remember_tray_hint() {
    #[cfg(windows)]
    if let Err(e) =
        kafka_app_core::win::registry::write_user_dword(launch::SETTINGS_KEY, TRAY_HINT_SHOWN, 1)
    {
        log(&format!("TrayHintShown: {e}"));
    }
}

/// The builder's window events: X and Alt+F4 on the main window hide it to the tray (only Quit, the
/// installer or a smoke test end the app); the tray menu hides when it loses the focus; a minimised window
/// counts as hidden for the page.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    let app = window.app_handle();
    match (window.label(), event) {
        (MAIN, WindowEvent::CloseRequested { api, .. }) => {
            let state = app.state::<HostState>();
            if state.life.quitting() || !state.life.owns_server {
                return;
            }
            api.prevent_close();
            if tray::exists(app) {
                hide_main(app);
            } else {
                // No tray to come back from: the app closes, and leaves the server running for WoW (as the WPF
                // app did without its tray icon).
                close_leaving_server(app, "closing (no tray icon)");
            }
        }
        // The menu window is made once: Alt+F4 on it hides it.
        (tray::MENU, WindowEvent::CloseRequested { api, .. })
            if !app.state::<HostState>().life.quitting() =>
        {
            api.prevent_close();
            tray::hide_menu(app);
        }
        (MAIN, WindowEvent::Resized(_)) => {
            let minimised = window.is_minimized().unwrap_or(false);
            let visible = window.is_visible().unwrap_or(false);
            set_visibility(app, visible && !minimised);
        }
        (tray::MENU, WindowEvent::Focused(false)) => tray::on_menu_blur(app),
        _ => {}
    }
}

// ---- The server -------------------------------------------------------------------------------------------

/// What a start did: `direct`, `command`, `task`, or `""` when nothing could start it.
pub type How = &'static str;

/// `Start-AppServer` / `Start-KafkaServerDirect`: starts the server now (the quit flag and the load tries
/// cleared), and says how. The server this app starts runs in the app's job.
pub fn start_server<R: Runtime>(app: &AppHandle<R>, why: &str) -> How {
    let state = app.state::<HostState>();
    let _one = lock(&state.life.server_op);
    start_locked(&state, why)
}

fn start_locked(state: &HostState, why: &str) -> How {
    // Quit may have come while this waited for the lock: nothing starts after Quit.
    if state.life.quitting() {
        return "";
    }
    lock(&state.life.supervision).started(Instant::now());
    let _ = paths::clear_quit_flag(&paths::data_dir());
    let _ = paths::clear_load_tries(&paths::log_dir());
    let (settings, start_command) = match &state.life.test_settings {
        Some(test) => (test.clone(), None),
        None => installed_settings(),
    };
    let ways = launch::plan(
        &settings,
        start_command.as_deref(),
        state.life.test_settings.is_some(),
        &launch::RealFiles,
    );
    for way in &ways {
        match spawn(state, way) {
            Ok(()) => {
                log(&format!("starting the server ({why}): {}", way.how()));
                return way.how();
            }
            Err(e) => log(&format!(
                "starting the server ({why}) {} failed: {e}",
                way.how()
            )),
        }
    }
    log(&format!(
        "starting the server ({why}): nothing could start it"
    ));
    ""
}

/// What the install wrote (`HKLM\SOFTWARE\KafkaTTS`) and the voice's StartCommand.
fn installed_settings() -> (ServerSettings, Option<String>) {
    #[cfg(windows)]
    {
        use kafka_app_core::win::registry::{Hive, read_string};
        let get = |name: &str| {
            read_string(Hive::LocalMachine, launch::SETTINGS_KEY, name).filter(|v| !v.is_empty())
        };
        let settings = ServerSettings {
            pythonw: get("ServerPythonw"),
            args: get("ServerArgs"),
            dir: get("ServerDir"),
        };
        let token = get("TokenKey").unwrap_or_else(|| launch::DEFAULT_TOKEN_KEY.to_string());
        let start = read_string(
            Hive::LocalMachine,
            &launch::voice_token_key(&token),
            "StartCommand",
        );
        (settings, start)
    }
    #[cfg(not(windows))]
    {
        (ServerSettings::default(), None)
    }
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
fn spawn(state: &HostState, way: &Launch) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut cmd = match way {
        Launch::Direct {
            exe,
            args,
            dir,
            venv,
        } => {
            let mut cmd = Command::new(exe);
            cmd.raw_arg(args).current_dir(dir);
            match venv {
                Some(venv) => cmd.env(launch::PYVENV_LAUNCHER, venv),
                None => cmd.env_remove(launch::PYVENV_LAUNCHER),
            };
            cmd
        }
        Launch::Command { exe, args } => {
            let mut cmd = Command::new(exe);
            cmd.raw_arg(args);
            cmd
        }
        Launch::Task => {
            let status = Command::new(system32("schtasks.exe"))
                .args(["/Run", "/TN", launch::SERVER_TASK])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?;
            return if status.success() {
                Ok(())
            } else {
                Err(std::io::Error::other(format!("schtasks /Run: {status}")))
            };
        }
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // In the app's job from its first instruction, so that the server and all it starts end with the app
    // however the app ends.
    match lock(&state.life.job).as_ref() {
        Some(job) => {
            let (_child, refused) = job.spawn(&mut cmd, CREATE_NO_WINDOW)?;
            if let Some(e) = refused {
                log(&format!("the server is not in the app's job: {e}"));
            }
        }
        None => {
            cmd.creation_flags(CREATE_NO_WINDOW).spawn()?;
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn spawn(_state: &HostState, _way: &Launch) -> std::io::Result<()> {
    Err(std::io::Error::other(
        "the server is started on Windows only",
    ))
}

#[cfg(windows)]
fn system32(exe: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join(exe)
}

/// `Stop-KafkaServer`: the scheduled task ended, the app's job ended, and every server process ended by its
/// command line (a server the app did not start: the task, `start-server.cmd`). Returns how many are left.
fn stop_locked(state: &HostState) -> usize {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        if state.life.test_settings.is_none() {
            // Ends the task's instance; it may not exist, which is fine.
            let _ = Command::new(system32("schtasks.exe"))
                .args(["/End", "/TN", launch::SERVER_TASK])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        if let Some(job) = lock(&state.life.job).as_ref()
            && let Err(e) = job.terminate()
        {
            log(&format!("ending the server's job: {e}"));
        }
        kafka_app_core::win::process::stop_servers(STOP_WAIT)
    }
    #[cfg(not(windows))]
    {
        let _ = state;
        0
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RestartAnswer {
    /// `Restart` when a server answered, else `Start` (as the button says).
    pub action: &'static str,
    /// How it was started: `direct`, `command`, `task`, or `""`.
    pub how: How,
}

/// The Restart button (`tray-helper.ps1 -Action Restart|Start`): with a server, stops it and starts it
/// again; without one, starts it.
pub fn restart_server<R: Runtime>(app: &AppHandle<R>) -> RestartAnswer {
    let state = app.state::<HostState>();
    let online = state.client.health().is_some();
    let action = if online { "Restart" } else { "Start" };
    let _ = app.emit(SERVER_EVENT, json!({ "action": action, "phase": "begin" }));
    let how = {
        let _one = lock(&state.life.server_op);
        if online {
            let left = stop_locked(&state);
            log(&format!(
                "restart: the server stopped ({left} processes left)"
            ));
        }
        start_locked(&state, if online { "restart" } else { "start" })
    };
    let _ = app.emit(
        SERVER_EVENT,
        json!({ "action": action, "phase": "done", "how": how }),
    );
    RestartAnswer { action, how }
}

/// Free VRAM now: the server lets the model go (Piper speaks the next line while it loads again).
pub fn free_vram<R: Runtime>(app: &AppHandle<R>) {
    let client = app.state::<HostState>().client;
    // The server waits up to 10 s for the model's process to end.
    match client.post_json("/unload", &json!({}), Duration::from_secs(15)) {
        Ok((status, _)) if (200..300).contains(&status) => {
            log("freed the model from VRAM (tray menu)")
        }
        Ok((status, _)) => log(&format!(
            "freeing VRAM failed: the server answered {status}"
        )),
        Err(e) => log(&format!("freeing VRAM failed: {e}")),
    }
}

// ---- Quit -------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct QuitAnswer {
    /// True when the app asks first (WoW runs) instead of quitting now.
    pub asked: bool,
}

/// Quit (`Invoke-AppQuit`). While WoW runs it asks first, unless told not to (`QuitWithoutAsking`) or the
/// question was answered (`confirmed`); `dont_ask_again` with a confirmed quit sets `QuitWithoutAsking`.
pub fn request_quit<R: Runtime>(
    app: &AppHandle<R>,
    confirmed: bool,
    dont_ask_again: bool,
) -> QuitAnswer {
    if app.state::<HostState>().life.quitting() {
        return QuitAnswer { asked: false };
    }
    if !confirmed && supervise::ask_before_quit(wow_running(), quit_without_asking()) {
        tray::ask_quit(app);
        return QuitAnswer { asked: true };
    }
    if confirmed && dont_ask_again {
        #[cfg(windows)]
        if let Err(e) = kafka_app_core::win::registry::write_user_dword(
            launch::SETTINGS_KEY,
            QUIT_WITHOUT_ASKING,
            1,
        ) {
            log(&format!("QuitWithoutAsking: {e}"));
        }
    }
    let app = app.clone();
    std::thread::spawn(move || quit_now(&app));
    QuitAnswer { asked: false }
}

fn wow_running() -> bool {
    #[cfg(windows)]
    {
        kafka_app_core::win::process::wow_running()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn quit_without_asking() -> bool {
    #[cfg(windows)]
    {
        use kafka_app_core::win::registry::{Hive, read_flag};
        read_flag(Hive::CurrentUser, launch::SETTINGS_KEY, QUIT_WITHOUT_ASKING)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// The app and everything it started: the flag left, the tray icon gone, the windows hidden, the server, the
/// model worker and Piper stopped, then the app ends.
fn quit_now<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<HostState>();
    if state.life.quitting.swap(true, Ordering::SeqCst) {
        return;
    }
    log("quit: stopping the server, the model worker and Piper");
    tray::remove(app);
    for label in [MAIN, tray::MENU] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.hide();
        }
    }
    set_visibility(app, false);
    // The flag under the server lock: a start or restart that is under way finishes first, and none starts
    // after it (start_locked checks for Quit), so nothing clears the flag once it is written.
    let left = {
        let _one = lock(&state.life.server_op);
        if let Err(e) = paths::set_quit_flag(&paths::data_dir(), &paths::log_stamp()) {
            log(&format!("quit: the flag could not be written: {e}"));
        }
        stop_locked(&state)
    };
    log(&format!("quit: done ({left} server processes left)"));
    app.exit(0);
}

/// The installer's exit event (`Exit-AppForUpdate`): close, leave the server to the installer, do not mark a
/// quit.
#[cfg_attr(not(windows), allow(dead_code))]
fn exit_for_installer<R: Runtime>(app: &AppHandle<R>) {
    close_leaving_server(app, "closing for the installer");
}

/// Ends the app without a quit: no flag, and the server it started keeps running (its job lets it go).
fn close_leaving_server<R: Runtime>(app: &AppHandle<R>, why: &str) {
    let state = app.state::<HostState>();
    if state.life.quitting.swap(true, Ordering::SeqCst) {
        return;
    }
    log(why);
    #[cfg(windows)]
    if let Some(job) = lock(&state.life.job).as_ref()
        && let Err(e) = job.release()
    {
        log(&format!("the server's job could not let it go: {e}"));
    }
    tray::remove(app);
    app.exit(0);
}

// ---- The kit's own tools ----------------------------------------------------------------------------------

/// Runs one of the kit's `.cmd` tools (`Test Kafka Voice.cmd`, `Kafka Doctor.cmd`) in its own console, from
/// the install folder (or its `install` folder, in a kit unpacked as it is in git).
pub fn run_kit_cmd(install_dir: &Path, name: &str) {
    let Some(cmd) = [
        install_dir.join(name),
        install_dir.join("install").join(name),
    ]
    .into_iter()
    .find(|p| p.is_file()) else {
        log(&format!("{name} is not in {}", install_dir.display()));
        return;
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        let dir = cmd.parent().unwrap_or(install_dir).to_path_buf();
        let started = std::process::Command::new(system32("cmd.exe"))
            // /s and the doubled quotes: the path's own quotes survive (a folder named "Kafka (2)" or "R&D").
            .args(["/d", "/s", "/c"])
            .raw_arg(format!("\"\"{}\"\"", cmd.display()))
            .current_dir(dir)
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn();
        if let Err(e) = started {
            log(&format!("{name}: {e}"));
        }
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Open logs folder: `%LOCALAPPDATA%\KafkaTTS` in Explorer, when it is there.
pub fn open_logs_folder() {
    let dir = paths::data_dir();
    if !dir.is_dir() {
        return;
    }
    #[cfg(windows)]
    {
        let explorer = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("explorer.exe");
        if let Err(e) = std::process::Command::new(explorer).arg(&dir).spawn() {
            log(&format!("open logs folder: {e}"));
        }
    }
}

/// Check for updates: the window shown, and the page asked to check.
pub fn check_updates<R: Runtime>(app: &AppHandle<R>) {
    show_main(app);
    let _ = app.emit_to(MAIN, CHECK_UPDATES_EVENT, ());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Args {
        Args::parse(list.iter().map(OsString::from))
    }

    #[test]
    fn minimized_from_the_logon_task() {
        assert!(!args(&["app"]).minimized);
        assert!(args(&["app", "--minimized"]).minimized);
        assert!(args(&["app", "-Minimized"]).minimized);
        assert!(args(&["app", "/minimized"]).minimized);
        assert!(args(&["app", "-StartMinimized"]).minimized);
        assert!(
            !args(&["--minimized"]).minimized,
            "the program's own name is not an argument"
        );
        assert!(!args(&["app", "--smoke-test", "minimized.json"]).minimized);
    }
}

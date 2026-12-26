//! The host: one app (the mutex and the show and exit events), the window hidden to the tray and shown again,
//! Quit, and the server it starts and keeps running. A port of the `APP:BEGIN..APP:END` block of
//! `install/helper-ui.ps1` and the server functions of `install/common.ps1`.
//!
//! Koaxia TTS is one app, like any tray app: X (and Alt+F4) hides the window to the tray; the tray icon
//! opens it (click) or its menu (right-click); Quit in that menu ends the app and stops the server it
//! started (the supervisor with its Piper backup, and the model worker), leaving `app-quit.flag` so that
//! nothing starts the voice again until the app is opened. Opening the app starts the server when it is not
//! running, and starts it again if it stops.
//!
//! Lightweight in the tray: started `--minimized` (the logon task) the app makes no window and no WebView2
//! at all until it is first opened; while hidden only the health watchdog runs.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use kafka_app_core::health::{self, LiveStatus};
use kafka_app_core::launch::{self, Launch, ServerSettings, Transport};
use kafka_app_core::mailbox::Mailbox;
use kafka_app_core::rest::Rest;
use kafka_app_core::server_api::{self, Client};
use kafka_app_core::supervise::Supervision;
use kafka_app_core::{paths, tray as tray_core, version};
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewWindowBuilder, Window, WindowEvent};

use crate::{rest, tray, window_watch};

/// The main window's label (`tauri.conf.json`).
pub const MAIN: &str = "main";
/// The app's identity in the taskbar (decision 6).
pub const APP_USER_MODEL_ID: &str = "TJX.TrueKafkaTTS.VoiceStudio";
/// What the page hears when the window is shown or hidden (to the tray, or minimised): `"shown"` or
/// `"hidden"`. The frame pauses the hero on `"hidden"`; the host itself stops a line being spoken when the
/// window is hidden to the tray, quit or closed.
pub const VISIBILITY_EVENT: &str = "app://visibility";
/// Check for updates in the tray menu: the window is shown and the page checks (the update banner).
pub const CHECK_UPDATES_EVENT: &str = "app://check-updates";
/// Start or Restart from the tray menu: `{ action: "Start" | "Restart", phase: "begin" | "done", how }`, so
/// the page can say "Restarting TTS server..." as its own Restart button does.
pub const SERVER_EVENT: &str = "app://server";
/// How often the host reads `/health` for the tray and the supervision (the WPF app's poll).
const POLL: Duration = Duration::from_millis(3500);
/// How long Quit waits for the server's processes to end (`Stop-KafkaServer`).
const STOP_WAIT: Duration = Duration::from_secs(15);
/// The watchdog does not start a server another start made this recently (it has not listened yet).
const JUST_STARTED: Duration = Duration::from_secs(10);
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

/// Where the server's start comes from: the install (the registry, then the voice's StartCommand, then the
/// task), or the test values of Windows CI's stub server (`KAFKA_APP_TEST_*`: direct only, no task).
enum ServerSource {
    Installed,
    Test(ServerSettings),
}

impl ServerSource {
    /// The ways to start the server, in order.
    fn ways(&self) -> Vec<Launch> {
        let app_exe = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        match self {
            ServerSource::Installed => {
                // Check the installed layout before reading Alpha's command, venv or engine.
                #[cfg(windows)]
                if kafka_app_core::win::settings::native_server() {
                    return launch::native_plan(Path::new(&app_exe));
                }
                let (settings, start_command) = sys::installed_settings();
                // The ServerEngine switch (R1): `rust` starts this exe with --server first.
                launch::plan_with_engine(
                    sys::server_engine(),
                    &app_exe,
                    &settings,
                    start_command.as_deref(),
                    false,
                    &launch::RealFiles,
                )
            }
            ServerSource::Test(settings) => {
                let mut ways = launch::plan(settings, None, true, &launch::RealFiles);
                if let Some(args) = test_hooks::rust_supervisor_args() {
                    let way = Launch::Direct {
                        exe: app_exe,
                        args,
                        dir: settings.dir.clone().unwrap_or_default(),
                        venv: None,
                    };
                    ways.insert(0, way);
                }
                ways
            }
        }
    }

    /// Whether stopping the server also ends the scheduled task's instance.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn ends_task(&self) -> bool {
        matches!(self, ServerSource::Installed)
    }
}

/// Shared by every command (`tauri::State<HostState>`).
pub struct HostState {
    port: u16,
    /// Whether the server's pipe is to be tried first (R2): once `Transport` said pipe while the app runs, or a
    /// server served one when it started. The bridge in WoW goes by the same rule.
    pipe_wanted: AtomicBool,
    /// Windows CI's stub server speaks HTTP on its own port, whatever this PC's settings say.
    stub_server: bool,
    /// The kit's install folder (where `kit-version.txt` is): the exe's folder.
    pub install_dir: PathBuf,
    pub life: Lifecycle,
    kit_version: OnceLock<String>,
    /// The tray's Check for updates, kept until the page is up (`kafka_app_core::mailbox`).
    update_check: Mailbox,
    /// Which hide a release of the window belongs to (`crate::rest`).
    pub rest: Rest,
}

impl HostState {
    /// `owns_server`: whether this app starts and supervises the server (not in a smoke test).
    pub fn new(args: &Args, owns_server: bool) -> Self {
        let install_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        let (test_settings, test_port) = test_hooks::server();
        let source = match test_settings {
            Some(test) => ServerSource::Test(test),
            None => ServerSource::Installed,
        };
        let port = test_port
            .or_else(sys::installed_port)
            .unwrap_or(server_api::DEFAULT_PORT);
        // A server that serves its pipe is reached there even when the setting has changed since it started.
        let stub_server = test_port.is_some();
        HostState {
            port,
            pipe_wanted: AtomicBool::new(!stub_server && sys::pipe_served()),
            stub_server,
            install_dir,
            kit_version: OnceLock::new(),
            update_check: Mailbox::new(),
            rest: Rest::new(),
            life: Lifecycle {
                minimized_start: args.minimized,
                owns_server,
                source,
                ending: AtomicBool::new(false),
                hint_shown: AtomicBool::new(sys::user_flag(TRAY_HINT_SHOWN)),
                making: AtomicBool::new(false),
                server_op: Mutex::new(()),
                server_run: AtomicU64::new(0),
                supervision: Mutex::new(Supervision::new()),
                last: Mutex::new(None),
                visible: Mutex::new(None),
                job: sys::new_job(),
            },
        }
    }

    /// The way to the server, by the settings as they are now: the port, or (R2, `Transport` pipe) its pipe, and
    /// the port only while no server of this user serves one ([`Client::with_pipe`]).
    pub fn client(&self) -> Client {
        let client = Client::new(self.port);
        if !self.stub_server && sys::transport() == Transport::Pipe {
            self.pipe_wanted.store(true, Ordering::SeqCst);
        }
        if self.pipe_wanted.load(Ordering::SeqCst) {
            client.with_pipe(sys::pipe_name())
        } else {
            client
        }
    }

    /// The installed kit's version as it reads ("Alpha 0.12.2"), read once: the installer closes the app
    /// before it changes the kit.
    pub fn kit_version(&self) -> &str {
        self.kit_version.get_or_init(|| {
            let tag = version::installed_kit_tag(&self.install_dir, &paths::local_appdata());
            version::format_kit_version(&tag)
        })
    }
}

/// The app's own state: ending, the server it runs, and what it last saw.
pub struct Lifecycle {
    pub minimized_start: bool,
    pub owns_server: bool,
    source: ServerSource,
    /// Quit or a close has begun: nothing starts or shows after this.
    ending: AtomicBool,
    /// The one-time balloon was shown (`TrayHintShown`, read at start).
    hint_shown: AtomicBool,
    /// The main window is being made: a second make would fail (its label taken) and say WebView2 is broken.
    making: AtomicBool,
    /// One start, stop or restart at a time.
    server_op: Mutex<()>,
    /// Counts this app's stops of the server: one that ends while the count is still what it was at its start has ended
    /// by itself. (Not the starts: one made while a server runs but does not answer ends at once, and the other is
    /// watched on.)
    server_run: AtomicU64,
    supervision: Mutex<Supervision>,
    /// The last `/health` as the tray shows it.
    last: Mutex<Option<LiveStatus>>,
    /// What the page was last told (`app://visibility`).
    visible: Mutex<Option<bool>>,
    /// The job the server this app starts runs in.
    #[cfg_attr(not(windows), allow(dead_code))]
    job: Option<sys::Job>,
}

impl Lifecycle {
    pub fn ending(&self) -> bool {
        self.ending.load(Ordering::SeqCst)
    }

    /// Marks the main window as being made; false when a make is already under way (the caller then does
    /// nothing: that make shows the window when it is done).
    fn begin_making(&self) -> bool {
        !self.making.swap(true, Ordering::SeqCst)
    }

    fn end_making(&self) {
        self.making.store(false, Ordering::SeqCst);
    }

    /// Marks the app as ending; false when it already was (the caller then does nothing).
    fn begin_ending(&self) -> bool {
        !self.ending.swap(true, Ordering::SeqCst)
    }

    /// The last status (before the first poll: checking).
    pub fn status(&self) -> LiveStatus {
        lock(&self.last).clone().unwrap_or_else(|| health::checking("there"))
    }
}

/// A lock that survives a thread that panicked while holding it.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `Write-AppLog`: a line in `%LOCALAPPDATA%\KafkaTTS\app.log` (moved to `app.log.1` past 200 KB). A log
/// that cannot be written is not an error.
pub fn log(text: &str) {
    let _ = paths::append_log(&paths::app_log(&paths::data_dir()), &paths::log_stamp(), text);
}

/// What the host reads and writes on Windows: the registry, WoW, the job, and the programs it runs. Off
/// Windows (where the shell is only built, never run) each answers "not there".
#[cfg(windows)]
mod sys {
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    use kafka_app_core::launch::{self, ServerSettings};
    pub use kafka_app_core::win::CREATE_NO_WINDOW;
    pub use kafka_app_core::win::front::game_in_front;
    pub use kafka_app_core::win::job::Job;
    use kafka_app_core::win::settings;

    use super::log;

    /// The port the install chose (`HKLM\SOFTWARE\KafkaTTS\Port`).
    pub fn installed_port() -> Option<u16> {
        settings::installed_port()
    }

    /// What the install wrote (`HKLM\SOFTWARE\KafkaTTS`) and the voice's StartCommand.
    pub fn installed_settings() -> (ServerSettings, Option<String>) {
        settings::installed_server()
    }

    /// One of the player's values under `HKCU\SOFTWARE\KafkaTTS`, read as `if (Get-RegValue ...)` reads it.
    pub fn user_flag(name: &str) -> bool {
        settings::user_flag(name)
    }

    /// Which supervisor the server is (`ServerEngine`).
    pub fn server_engine() -> launch::Engine {
        settings::server_engine()
    }

    /// How the server is to be reached (`Transport`, R2).
    pub fn transport() -> launch::Transport {
        settings::transport()
    }

    /// This user's pipe to the server.
    pub fn pipe_name() -> &'static str {
        kafka_app_core::win::pipe::my_name()
    }

    /// Whether a server of this user serves the pipe now.
    pub fn pipe_served() -> bool {
        kafka_app_core::win::pipe::connect(pipe_name(), std::time::Duration::from_millis(1)).is_ok()
    }

    /// Sets one of the player's values to 1.
    pub fn set_user_flag(name: &str) {
        if let Err(e) = settings::set_user_flag(name) {
            log(&format!("{name}: {e}"));
        }
    }

    pub fn wow_running() -> bool {
        kafka_app_core::win::process::wow_running()
    }

    /// A warning box of its own (it waits until it is closed).
    pub fn warn_box(title: &str, text: &str) {
        kafka_app_core::win::notify::warn_box(title, text);
    }

    /// Ends every server process by its command line; how many are left after waiting.
    pub fn stop_servers(wait: std::time::Duration) -> usize {
        kafka_app_core::win::process::stop_servers(wait)
    }

    /// The job for the server, made at start so that it is ready the moment a server is spawned.
    pub fn new_job() -> Option<Job> {
        Job::kill_on_close()
            .map_err(|e| log(&format!("no job for the server: {e}")))
            .ok()
    }

    /// `schtasks.exe <verb> /TN "KafkaTTS Server"`, hidden, started (the caller waits or not).
    pub fn schtasks(verb: &str) -> std::io::Result<Child> {
        let exe = kafka_app_core::tools::system_root().join(r"System32\schtasks.exe");
        Command::new(exe)
            .args([verb, "/TN", launch::SERVER_TASK])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    }
}

#[cfg(not(windows))]
mod sys {
    use kafka_app_core::launch::ServerSettings;

    pub struct Job;

    pub fn game_in_front() -> bool {
        false
    }
    pub fn installed_port() -> Option<u16> {
        None
    }
    pub fn installed_settings() -> (ServerSettings, Option<String>) {
        (ServerSettings::default(), None)
    }
    pub fn user_flag(_name: &str) -> bool {
        false
    }
    pub fn server_engine() -> kafka_app_core::launch::Engine {
        kafka_app_core::launch::Engine::Python
    }
    pub fn transport() -> kafka_app_core::launch::Transport {
        kafka_app_core::launch::Transport::Http
    }
    pub fn pipe_name() -> &'static str {
        kafka_app_core::launch::PIPE_PREFIX
    }
    pub fn pipe_served() -> bool {
        false
    }
    pub fn set_user_flag(_name: &str) {}
    pub fn warn_box(title: &str, text: &str) {
        eprintln!("{title}: {text}");
    }
    pub fn wow_running() -> bool {
        false
    }
    pub fn stop_servers(_wait: std::time::Duration) -> usize {
        0
    }
    pub fn new_job() -> Option<Job> {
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

/// Before any window: the taskbar identity, then one app.
#[cfg(windows)]
pub fn claim_instance(args: &Args) -> Start {
    use kafka_app_core::win::instance::{self, Claim};
    kafka_app_core::win::notify::set_app_id(APP_USER_MODEL_ID);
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
fn watch_instance<R: Runtime>(app: &AppHandle<R>, instance: kafka_app_core::win::instance::AppInstance) {
    use kafka_app_core::win::instance::AppSignal;
    let app = app.clone();
    std::thread::Builder::new()
        .name("app-events".into())
        .spawn(move || {
            loop {
                match instance.wait() {
                    Ok(AppSignal::Exit) => {
                        close_leaving_server(&app, "closing for the installer");
                        return;
                    }
                    Ok(AppSignal::Show) => {
                        log("showing the window (the app was started again)");
                        show_window(&app, false);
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

/// Builder setup: the tray icon, the events, the poll; the window made and shown unless the app started
/// minimized (and has a tray icon to be opened from).
pub fn setup<R: Runtime>(
    app: &mut tauri::App<R>,
    #[cfg(windows)] instance: Option<kafka_app_core::win::instance::AppInstance>,
) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle().clone();
    let has_tray = match tray::create(&handle) {
        Ok(()) => true,
        Err(e) => {
            log(&format!("no tray icon: {e}"));
            false
        }
    };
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
        let where_ = if life.minimized_start { " in the tray" } else { "" };
        log(&format!("Koaxia TTS opened{where_} (pid {})", std::process::id()));
    }
    start_poll(&handle);
    rest::start(&handle);

    if life.minimized_start && has_tray {
        set_visibility(&handle, false, "started in the tray");
    } else {
        // Setup runs on the main thread before the event loop, where a window may be made directly. A window
        // that cannot be made never fails setup (Tauri would end the app with no word of why). A second start
        // of the app (watched above) may ask for the window meanwhile: it waits for this make.
        if life.begin_making() {
            let made = make_main(&handle);
            life.end_making();
            match made {
                Ok(()) => show_window(&handle, false),
                Err(e) => window_failed(&handle, &e),
            }
        }
    }
    Ok(())
}

/// The window could not be made (the WebView2 Runtime missing or broken, which the installer allows): logged,
/// and the player told in a box of its own. With a tray icon the app stays there and the voice keeps working;
/// without one it closes once the box is read and leaves the server running, as X with no tray icon does.
fn window_failed<R: Runtime>(app: &AppHandle<R>, e: &WindowError) {
    log(&format!("the window could not be made: {e}"));
    let stays = tray::exists(app);
    if stays {
        set_visibility(app, false, "the window could not be made");
    }
    let text = launch::window_failed_text(stays);
    let app = app.clone();
    let spawned = std::thread::Builder::new().name("window-failed".into()).spawn(move || {
        warn_box(&text);
        if !stays {
            close_leaving_server(&app, "closing: no window and no tray icon");
        }
    });
    if let Err(e) = spawned {
        log(&format!("the window's failure could not be shown: {e}"));
    }
}

/// A box of its own for what the window cannot say. It waits until the player has read it.
pub fn warn_box(text: &str) {
    sys::warn_box(kafka_app_core::PRODUCT_NAME, text);
}

/// The main window, from its entry in `tauri.conf.json` (`"create": false`).
fn make_main<R: Runtime>(app: &AppHandle<R>) -> Result<(), WindowError> {
    let config = app.config().app.windows.iter().find(|w| w.label == MAIN).cloned();
    log("making the window");
    // With no usable WebView2 Runtime, making the window can wait forever: asked first, as the installer does.
    #[cfg(windows)]
    match kafka_app_core::win::webview::runtime_version() {
        Some(version) => log(&format!("WebView2 Runtime {version}")),
        None => return Err(WindowError::NoWebView2),
    }
    match config {
        Some(config) => {
            let window = with_test_args(WebviewWindowBuilder::from_config(app, &config)?);
            // A runtime that is there but broken can keep it here for ever
            window_watch::begun(app);
            window.build().inspect_err(|_| window_watch::over())?;
            // Made after the first answer (started in the tray): the ring of the state now.
            tray::set_window_icon(app);
            Ok(())
        }
        None => Err(tauri::Error::WindowNotFound.into()),
    }
}

/// Why the window could not be made.
#[derive(Debug)]
enum WindowError {
    /// No WebView2 Runtime to make it with.
    #[cfg_attr(not(windows), allow(dead_code))] // asked only on Windows
    NoWebView2,
    Tauri(tauri::Error),
}

impl From<tauri::Error> for WindowError {
    fn from(e: tauri::Error) -> Self {
        WindowError::Tauri(e)
    }
}

impl std::fmt::Display for WindowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WindowError::NoWebView2 => f.write_str("the Microsoft Edge WebView2 Runtime is not there"),
            WindowError::Tauri(e) => e.fmt(f),
        }
    }
}

pub(crate) use test_hooks::with_test_args;

/// Windows CI's hooks (`KAFKA_APP_TEST_*`: the stub server's port and values, the DevTools port), built only
/// with the `test-hooks` feature, which the lifecycle test's build turns on. The exe players get has none:
/// it never reads those variables (CI checks that their names are not in it).
#[cfg(feature = "test-hooks")]
mod test_hooks {
    use kafka_app_core::launch::{self, ServerSettings};
    use tauri::{Manager, Runtime, WebviewWindowBuilder};

    fn env(name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    /// The stub server's values and port.
    pub fn server() -> (Option<ServerSettings>, Option<u16>) {
        (ServerSettings::from_test_env(env), launch::test_port(env))
    }

    /// A Rust supervisor that cannot run (`KAFKA_APP_TEST_RUST_FAILS`): this exe as the server, with an option it
    /// does not know, so that it ends at once and never reads an installed kit's command.
    pub fn rust_supervisor_args() -> Option<String> {
        env("KAFKA_APP_TEST_RUST_FAILS").map(|_| format!("{} --no-such-option", launch::SERVER_ARG))
    }

    /// The test's shorter wait before the hidden window is closed.
    pub fn release_after() -> Option<std::time::Duration> {
        kafka_app_core::rest::test_release_after(env)
    }

    /// The test's shorter wait for a window whose page says nothing (`KAFKA_APP_TEST_WINDOW_SECS`).
    pub fn window_wait() -> Option<std::time::Duration> {
        let seconds = env("KAFKA_APP_TEST_WINDOW_SECS")?.parse().ok()?;
        Some(std::time::Duration::from_secs(seconds))
    }

    /// A window with the test's WebView2 arguments, when a test gives some.
    pub fn with_test_args<'a, R: Runtime, M: Manager<R>>(
        builder: WebviewWindowBuilder<'a, R, M>,
    ) -> WebviewWindowBuilder<'a, R, M> {
        match launch::browser_args(env) {
            Some(args) => builder.additional_browser_args(&args),
            None => builder,
        }
    }
}

#[cfg(not(feature = "test-hooks"))]
mod test_hooks {
    use kafka_app_core::launch::ServerSettings;
    use tauri::{Manager, Runtime, WebviewWindowBuilder};

    pub fn server() -> (Option<ServerSettings>, Option<u16>) {
        (None, None)
    }

    pub fn rust_supervisor_args() -> Option<String> {
        None
    }

    pub fn release_after() -> Option<std::time::Duration> {
        None
    }

    pub fn window_wait() -> Option<std::time::Duration> {
        None
    }

    pub fn with_test_args<'a, R: Runtime, M: Manager<R>>(
        builder: WebviewWindowBuilder<'a, R, M>,
    ) -> WebviewWindowBuilder<'a, R, M> {
        builder
    }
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
            let state = app.state::<HostState>();
            while !state.life.ending() {
                let answer = state.client().health();
                let status = health::live_status(answer.as_ref(), state.port, "there");
                let online = status.online;
                let (colour, tip) = (status.colour, status.tray_tip.clone());
                // Stored first: the window icon reads the state it shows from here.
                *lock(&state.life.last) = Some(status);
                if shown_colour != Some(colour) {
                    shown_colour = Some(colour);
                    tray::set_colour(&app, colour);
                    tray::set_window_icon(&app);
                }
                if shown_tip != tip {
                    tray::set_tip(&app, &tip);
                    shown_tip = tip;
                }

                if state.life.owns_server {
                    if first && !online {
                        start_server(&app, "the app opened", true);
                    } else if lock(&state.life.supervision).observe(Instant::now(), online) {
                        start_server(&app, "it was not running", true);
                    }
                }
                first = false;
                std::thread::sleep(POLL);
            }
        })
        .expect("a thread for the health poll");
}

// ---- The window -------------------------------------------------------------------------------------------

/// Tells the page whether it can be seen, once per change; `app.log` says what changed it.
pub fn set_visibility<R: Runtime>(app: &AppHandle<R>, shown: bool, why: &str) {
    let state = app.state::<HostState>();
    {
        let mut last = lock(&state.life.visible);
        if *last == Some(shown) {
            return;
        }
        *last = Some(shown);
    }
    log(&format!(
        "the window is {} ({why})",
        if shown { "shown" } else { "out of sight" }
    ));
    let _ = app.emit_to(MAIN, VISIBILITY_EVENT, if shown { "shown" } else { "hidden" });
    if shown {
        rest::on_shown(app);
    } else {
        rest::on_hidden(app);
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
/// Started in the tray, the window is made the first time it is shown; that is done off the main thread,
/// because making a window from an event handler on it would wait on itself.
pub fn show_main<R: Runtime>(app: &AppHandle<R>) {
    show_window(app, true);
}

/// A click in the tray asks for the window directly. A start of the exe can be an installer's handoff to either
/// a new app or one already in the tray. The game can have come to the front while WebView2 was starting.
fn show_window<R: Runtime>(app: &AppHandle<R>, clicked: bool) {
    if app.state::<HostState>().life.ending() {
        return;
    }
    let main = app.get_webview_window(MAIN);
    if !clicked && sys::game_in_front() {
        if tray::exists(app) {
            log("World of Warcraft is in front: leaving the app in the tray");
            return;
        }
        // With no tray icon there must still be a way back to the app.
        #[cfg(windows)]
        if let Some(w) = &main {
            if let Ok(hwnd) = w.hwnd() {
                kafka_app_core::win::front::show_behind(hwnd.0 as isize);
            }
            return;
        }
    }
    tray::hide_menu(app);
    let Some(w) = main else {
        // One make at a time: a second click (or a second start of the app) while one is under way is answered
        // by that make, which shows the window when it is done.
        if !app.state::<HostState>().life.begin_making() {
            return;
        }
        let app = app.clone();
        std::thread::spawn(move || {
            let made = make_main(&app);
            app.state::<HostState>().life.end_making();
            match made {
                Ok(()) => {
                    log("the window was made");
                    show_window(&app, clicked);
                }
                Err(e) => window_failed(&app, &e),
            }
        });
        return;
    };
    let _ = w.show();
    if w.is_minimized().unwrap_or(false) {
        let _ = w.unminimize();
    }
    let _ = w.set_focus();
    let _ = w.set_always_on_top(true);
    let _ = w.set_always_on_top(false);
    set_visibility(app, true, "shown");
}

/// `Hide-AppWindow`: the window hidden to the tray; the first time ever, a balloon says the app still runs.
pub fn hide_main<R: Runtime>(app: &AppHandle<R>) {
    // Nobody hears a line from a hidden window: it stops, as Hide-AppWindow stopped it.
    if crate::commands::voice::stop_current() {
        log("hiding the window: the line being spoken was stopped");
    }
    if let Some(w) = app.get_webview_window(MAIN) {
        let _ = w.hide();
    }
    set_visibility(app, false, "hidden to the tray");
    let hint = &app.state::<HostState>().life.hint_shown;
    if !tray::exists(app) || hint.swap(true, Ordering::SeqCst) {
        return;
    }
    if tray::balloon(app, tray_core::BALLOON_TITLE, tray_core::BALLOON_TEXT) {
        sys::set_user_flag(TRAY_HINT_SHOWN);
    } else {
        // Not shown: the next hide tries again.
        hint.store(false, Ordering::SeqCst);
    }
}

/// X, Alt+F4, the taskbar's Close and the page's own close: the window hides to the tray. With no tray icon to
/// come back from, the app closes instead and leaves the server running for WoW (the WPF window's Closing
/// handler let the window close when it had no tray icon).
pub fn close_main<R: Runtime>(app: &AppHandle<R>) {
    if tray::exists(app) {
        hide_main(app);
    } else {
        close_leaving_server(app, "closing (no tray icon)");
    }
}

/// The builder's window events: X and Alt+F4 on the main window hide it to the tray (only Quit, the
/// installer or a smoke test end the app); the tray menu hides when it loses the focus or is closed; a
/// minimised window counts as hidden for the page.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    let app = window.app_handle();
    match (window.label(), event) {
        (MAIN, WindowEvent::CloseRequested { api, .. }) if app.state::<HostState>().life.owns_server => {
            api.prevent_close();
            close_main(app);
        }
        (MAIN, WindowEvent::Resized(_)) => {
            let minimised = window.is_minimized().unwrap_or(false);
            let visible = window.is_visible().unwrap_or(false);
            set_visibility(
                app,
                visible && !minimised,
                &format!("resized: visible {visible}, minimised {minimised}"),
            );
        }
        (tray::MENU, WindowEvent::CloseRequested { api, .. }) => {
            api.prevent_close();
            tray::hide_menu(app);
        }
        (tray::MENU, WindowEvent::Focused(false)) => tray::on_menu_blur(app),
        _ => {}
    }
}

// ---- The server -------------------------------------------------------------------------------------------

/// What a start did: `direct`, `command`, `task`, or `""` when nothing could start it.
pub type How = &'static str;

/// `Start-AppServer` / `Start-KafkaServerDirect`: starts the server now (the quit flag and the load tries
/// cleared), and says how. The server this app starts runs in the app's job. A start by the watchdog
/// (`auto`) is skipped when another start (Restart, Start) has just been made while it waited for the lock.
pub fn start_server<R: Runtime>(app: &AppHandle<R>, why: &str, auto: bool) -> How {
    let state = app.state::<HostState>();
    let _one = lock(&state.life.server_op);
    if auto && lock(&state.life.supervision).started_within(Instant::now(), JUST_STARTED) {
        return "";
    }
    start_locked(app, &state, why)
}

fn start_locked<R: Runtime>(app: &AppHandle<R>, state: &HostState, why: &str) -> How {
    // Quit may have come while this waited for the lock: nothing starts after Quit.
    if state.life.ending() {
        return "";
    }
    let data = paths::data_dir();
    let _ = paths::clear_quit_flag(&data);
    let _ = paths::clear_load_tries(&data);
    start_one_of(app, state, why, state.life.source.ways(), false)
}

/// Starts the server the first way that works. `rust_failed`: the Rust supervisor has just failed, so what is
/// started now is not to hand over to it again ([`launch::SUPERVISOR_ENV`]).
fn start_one_of<R: Runtime>(
    app: &AppHandle<R>,
    state: &HostState,
    why: &str,
    ways: Vec<Launch>,
    rust_failed: bool,
) -> How {
    lock(&state.life.supervision).started(Instant::now());
    let run = state.life.server_run.load(Ordering::SeqCst);
    for way in ways {
        match spawn(state, &way, rust_failed) {
            Ok(server) => {
                log(&format!("starting the server ({why}): {}", way.how()));
                if let Some(server) = server {
                    watch_server(app, server, way.is_rust_supervisor(), run);
                }
                return way.how();
            }
            Err(e) => log(&format!("starting the server ({why}) {} failed: {e}", way.how())),
        }
    }
    log(&format!("starting the server ({why}): nothing could start it"));
    ""
}

/// Waits, on a thread of its own, for the server this app started as its `run`th to end. One that ended by itself
/// leaves its exit code in the log. On Alpha a Python supervisor can take over when the Rust one
/// failed right after its start (`launch::gives_way`).
fn watch_server<R: Runtime>(app: &AppHandle<R>, mut server: Child, rust: bool, run: u64) {
    let app = app.clone();
    let started = Instant::now();
    let _ = std::thread::Builder::new().name("server-watch".into()).spawn(move || {
        let Ok(status) = server.wait() else {
            return;
        };
        let lasted = started.elapsed();
        let state = app.state::<HostState>();
        let _one = lock(&state.life.server_op);
        if state.life.ending() || state.life.server_run.load(Ordering::SeqCst) != run {
            return; // this app stopped it
        }
        log(&format!(
            "the server ended by itself after {:.1} s with exit code {}{} (its own logs: server.log, {CONSOLE})",
            lasted.as_secs_f64(),
            launch::exit_code_text(status.code()),
            if status.code() == Some(launch::PLACE_TAKEN) {
                ": another one runs, or the port is not to be had"
            } else {
                ""
            }
        ));
        if !rust || !launch::gives_way(lasted, status.code()) {
            return; // the watchdog starts it again when nothing else does
        }
        if state.client().health().is_some() {
            log("another server answers: it is left running");
            return;
        }
        let ways = state.life.source.ways();
        let python: Vec<_> = ways.into_iter().filter(|way| !way.is_rust_supervisor()).collect();
        if python.is_empty() {
            return; // The native kit keeps its backoff. The watchdog will retry.
        }
        // The load that ended with it is no failed one, which the next would wait two minutes for
        let _ = paths::clear_load_tries(&paths::data_dir());
        start_one_of(&app, &state, "the Rust one failed, so the Python one", python, true);
    });
}

/// Where what the server prints goes, next to the logs: the last words of one that crashes, mostly. (Its Python
/// supervisor makes the same file when it has nowhere to print: `give_missing_streams_a_file`.)
const CONSOLE: &str = "server_console.log";

/// Starts the server one way. Returns its process, when it is the server itself (not `start-server.cmd` or the task,
/// which start one and end).
#[cfg(windows)]
fn spawn(state: &HostState, way: &Launch, rust_failed: bool) -> std::io::Result<Option<Child>> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut cmd = match way {
        Launch::Direct { exe, args, dir, venv } => {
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
            let status = sys::schtasks("/Run")?.wait()?;
            return if status.success() {
                Ok(None)
            } else {
                Err(std::io::Error::other(format!("schtasks /Run: {status}")))
            };
        }
    };
    if rust_failed {
        cmd.env(launch::SUPERVISOR_ENV, "python");
    }
    let direct = matches!(way, Launch::Direct { .. });
    let console = direct
        .then(|| kafka_app_core::server::proc::console_file(&paths::data_dir().join(CONSOLE)))
        .flatten();
    let (out, err) = match console.and_then(|f| Some((f.try_clone().ok()?, f))) {
        Some((out, err)) => (Stdio::from(out), Stdio::from(err)),
        None => (Stdio::null(), Stdio::null()),
    };
    cmd.stdin(Stdio::null()).stdout(out).stderr(err);
    // In the app's job from its first instruction, so that the server and all it starts end with the app
    // however the app ends.
    let child = match &state.life.job {
        Some(job) => {
            let (child, refused) = job.spawn(&mut cmd, sys::CREATE_NO_WINDOW)?;
            if let Some(e) = refused {
                log(&format!("the server is not in the app's job: {e}"));
            }
            child
        }
        None => cmd.creation_flags(sys::CREATE_NO_WINDOW).spawn()?,
    };
    Ok(direct.then_some(child))
}

#[cfg(not(windows))]
fn spawn(_state: &HostState, _way: &Launch, _rust_failed: bool) -> std::io::Result<Option<Child>> {
    Err(std::io::Error::other("the server is started on Windows only"))
}

/// `Stop-KafkaServer`: the scheduled task's instance ended, the app's job ended, and every server process
/// ended by its command line (a server the app did not start: the task, `start-server.cmd`). Returns how
/// many are left.
fn stop_locked(state: &HostState) -> usize {
    state.life.server_run.fetch_add(1, Ordering::SeqCst);
    #[cfg(windows)]
    {
        // The task may not exist, which is fine; it is waited for after the rest, which does not need it.
        let task = state
            .life
            .source
            .ends_task()
            .then(|| sys::schtasks("/End").ok())
            .flatten();
        if let Some(job) = &state.life.job
            && let Err(e) = job.terminate()
        {
            log(&format!("ending the server's job: {e}"));
        }
        let left = sys::stop_servers(STOP_WAIT);
        if let Some(mut task) = task {
            let _ = task.wait();
        }
        left
    }
    #[cfg(not(windows))]
    {
        let _ = state;
        sys::stop_servers(STOP_WAIT)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RestartAnswer {
    /// `Restart` when a server answered, else `Start` (as the button says).
    pub action: &'static str,
    /// How it was started: `direct`, `command`, `task`, `""` (nothing could start it), or `already` (another
    /// Restart started it while this one waited).
    pub how: How,
}

/// The Restart button (`tray-helper.ps1 -Action Restart|Start`): with a server, stops it and starts it
/// again; without one, starts it. Whether there is one is asked under the server lock, so two quick Restarts
/// never both restart, nor does one see the server down halfway through the other's restart and start a
/// second: the one that waited finds the server just started and leaves it (`how` is `already`).
pub fn restart_server<R: Runtime>(app: &AppHandle<R>) -> RestartAnswer {
    let state = app.state::<HostState>();
    let asked = Instant::now();
    let _one = lock(&state.life.server_op);
    if lock(&state.life.supervision).started_since(asked) {
        log("restart: the server was started while this Restart waited; it is left running");
        return RestartAnswer {
            action: "Restart",
            how: "already",
        };
    }
    let online = state.client().health().is_some();
    let action = if online { "Restart" } else { "Start" };
    let _ = app.emit(SERVER_EVENT, json!({ "action": action, "phase": "begin" }));
    if online {
        let left = stop_locked(&state);
        log(&format!("restart: the server stopped ({left} processes left)"));
    }
    let how = start_locked(app, &state, if online { "restart" } else { "start" });
    let _ = app.emit(SERVER_EVENT, json!({ "action": action, "phase": "done", "how": how }));
    RestartAnswer { action, how }
}

/// Free VRAM now: the server lets the model go (Piper speaks the next line while it loads again).
pub fn free_vram<R: Runtime>(app: &AppHandle<R>) {
    let client = app.state::<HostState>().client();
    // The server waits up to 10 s for the model's process to end.
    match client.post_json("/unload", &json!({}), Duration::from_secs(15)) {
        Ok((status, _)) if (200..300).contains(&status) => log("freed the model from VRAM (tray menu)"),
        Ok((status, _)) => log(&format!("freeing VRAM failed: the server answered {status}")),
        Err(e) => log(&format!("freeing VRAM failed: {e}")),
    }
}

// ---- Quit and close ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct QuitAnswer {
    /// True when the app asks first (WoW runs) instead of quitting now.
    pub asked: bool,
}

/// Quit (`Invoke-AppQuit`). While WoW runs it asks first, unless told not to (`QuitWithoutAsking`) or the
/// question was answered (`confirmed`); `dont_ask_again` with a confirmed quit sets `QuitWithoutAsking`.
pub fn request_quit<R: Runtime>(app: &AppHandle<R>, confirmed: bool, dont_ask_again: bool) -> QuitAnswer {
    if app.state::<HostState>().life.ending() {
        return QuitAnswer { asked: false };
    }
    // Asks while WoW runs, unless told not to; the registry first, so with "Don't ask again" the process
    // list is not read at all.
    if !confirmed && !sys::user_flag(QUIT_WITHOUT_ASKING) && sys::wow_running() {
        tray::ask_quit(app);
        return QuitAnswer { asked: true };
    }
    if confirmed && dont_ask_again {
        sys::set_user_flag(QUIT_WITHOUT_ASKING);
    }
    let app = app.clone();
    std::thread::spawn(move || quit_now(&app));
    QuitAnswer { asked: false }
}

/// The app and everything it started: the tray icon gone, the windows hidden, the flag left, the server
/// (with its Piper backup) and the model worker stopped, then the app ends.
fn quit_now<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<HostState>();
    if !state.life.begin_ending() {
        return;
    }
    log("quit: stopping the server, the model worker and Piper");
    crate::commands::voice::stop_current();
    crate::commands::update::stop_for_quit();
    tray::remove(app);
    for label in [MAIN, tray::MENU] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.hide();
        }
    }
    set_visibility(app, false, "quitting");
    // The flag under the server lock: a start or restart that is under way finishes first, and none starts
    // after it (start_locked checks), so nothing clears the flag once it is written.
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

/// Ends the app without a quit (`Exit-AppForUpdate`; and X with no tray icon): no flag, and the server it
/// started keeps running (its job lets it go).
fn close_leaving_server<R: Runtime>(app: &AppHandle<R>, why: &str) {
    let state = app.state::<HostState>();
    if !state.life.begin_ending() {
        return;
    }
    log(why);
    crate::commands::voice::stop_current();
    #[cfg(windows)]
    if let Some(job) = &state.life.job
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
    // One launcher with the Health tab's tools: the same folders, the same way of starting a .cmd.
    use kafka_app_core::tools;
    let found = tools::kit_file_candidates(install_dir, name)
        .into_iter()
        .find(|p| p.is_file());
    let Some(cmd) = found else {
        log(&format!("{name} is not in {}", install_dir.display()));
        return;
    };
    let launch = tools::Launch {
        dir: cmd.parent().map(Path::to_path_buf),
        program: cmd,
        args: Vec::new(),
        console: true,
        quote_args: false,
    };
    if let Err(e) = crate::commands::health::start(&launch) {
        log(&format!("{name}: {e}"));
    }
}

/// Open logs folder: `%LOCALAPPDATA%\KafkaTTS` in Explorer, when it is there.
pub fn open_logs_folder() {
    let dir = paths::data_dir();
    if !dir.is_dir() {
        return;
    }
    #[cfg(windows)]
    {
        let explorer = kafka_app_core::tools::system_root().join("explorer.exe");
        if let Err(e) = std::process::Command::new(explorer).arg(&dir).spawn() {
            log(&format!("open logs folder: {e}"));
        }
    }
}

/// Check for updates: the window shown, and the page asked to check.
/// Started in the tray, the window and its page are made by this: the check is kept until the page is up.
pub fn check_updates<R: Runtime>(app: &AppHandle<R>) {
    show_main(app);
    if app.state::<HostState>().update_check.ask() {
        let _ = app.emit_to(MAIN, CHECK_UPDATES_EVENT, ());
    }
}

/// Whether the app lives on with no window: always, however its server started (started here or adopted),
/// except in a smoke test (`owns_server` is false only there) or once it is ending.
pub fn stays_in_tray<R: Runtime>(app: &AppHandle<R>) -> bool {
    let life = &app.state::<HostState>().life;
    life.owns_server && !life.ending()
}

/// The window's page is gone (closed at rest): what is asked for from now on waits for the next page.
pub fn page_gone<R: Runtime>(app: &AppHandle<R>) {
    app.state::<HostState>().update_check.page_gone();
}

/// The test's shorter wait for a window that does not come up (`window_watch`).
pub fn window_wait() -> Option<Duration> {
    test_hooks::window_wait()
}

/// How long the window stays in the tray before it is closed (`kafka_app_core::rest`).
pub fn release_after() -> Duration {
    test_hooks::release_after().unwrap_or(kafka_app_core::rest::RELEASE_AFTER)
}

/// The page is up (`ui_ready`): what was kept for it is delivered.
pub fn page_up<R: Runtime>(app: &AppHandle<R>) {
    window_watch::over();
    if app.state::<HostState>().update_check.page_up() {
        let _ = app.emit_to(MAIN, CHECK_UPDATES_EVENT, ());
    }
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

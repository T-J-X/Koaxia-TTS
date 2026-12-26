//! The installer's window (`--setup --kit <kit>`; docs/REDESIGN.md, section 12): `installer.html` in the app's frame, in a
//! process of its own that runs as the player. It starts the installer, which Windows asks about, or watches the one the
//! updater started, and shows where it is. Without WebView2, or as an administrator, there is no window: the installer
//! runs in its console, as it does without this.
//!
//! The page asks through `commands/setup.rs`; the words of every screen are core's (`setup/session.rs`).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kafka_app_core::install::options::{EXIT_CANCELLED, EXIT_FAILED, EXIT_FULL_KIT, EXIT_OK};
use kafka_app_core::paths;
use kafka_app_core::setup::choices::{self, Answers, Layout, SetupOptions};
use kafka_app_core::setup::session::{self, End, Session, View};
use kafka_app_core::win::setup::{self as win, Installer};
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewWindow, WebviewWindowBuilder, Window, WindowEvent};

use crate::host::{self, lock};

/// The window's label (`capabilities/setup.json`).
const WINDOW: &str = "setup";
const PAGE: &str = "installer.html";
/// To the page: the player wants to close the window (Alt+F4), and whether it can be seen.
const CLOSE_EVENT: &str = "setup://close";
const VISIBLE_EVENT: &str = "setup://visible";

/// How often the installer is looked at.
const LOOK: Duration = Duration::from_millis(400);
/// An installer that is not this window's own has gone when it is away this long: it says its last word right after.
const AWAY: Duration = Duration::from_secs(5);
/// From the start to the page's first word. A WebView2 that is there but broken never says it.
const PAGE_WAIT: Duration = Duration::from_secs(45);
/// An update that is done, with no app to open, stays this long before the window goes.
const DONE_FOR: Duration = Duration::from_secs(4);

/// The window's state (`tauri::State<Setup>`).
pub struct Setup {
    pub options: SetupOptions,
    layout: OnceLock<Layout>,
    /// This exe, the kit's own: what it starts as the installer.
    exe: PathBuf,
    /// What the player chose. `None` in an update, which changes none of it.
    answers: Mutex<Option<Answers>>,
    session: Mutex<Option<Session>>,
    /// [`WAITING`], then one of [`UP`] and [`GAVE_UP`], for good.
    page: AtomicU8,
    /// The player closed the window while it installs: it is hidden, and this process stays until the end.
    closed: AtomicBool,
    /// The window is on its way out (the app comes up in its place): nothing more is started.
    leaving: AtomicBool,
}

/// The page has not said a word yet.
const WAITING: u8 = 0;
const UP: u8 = 1;
/// It never came: the console installer runs in its place.
const GAVE_UP: u8 = 2;

impl Setup {
    /// Read the kit once, on an async command or installer thread, outside the session lock.
    pub fn layout(&self) -> Layout {
        *self.layout.get_or_init(|| self.options.layout())
    }

    /// Whether this is what came of the page: only the first who says so is right.
    fn page_is(&self, now: u8) -> bool {
        let (order, or) = (Ordering::SeqCst, Ordering::SeqCst);
        self.page.compare_exchange(WAITING, now, order, or).is_ok()
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// `--setup ...`: the window until it is closed. The exit code is the installer's (3: closed before it began).
pub fn main(options: Result<SetupOptions, String>) -> i32 {
    win::harden();
    let (options, exe) = match (options, std::env::current_exe()) {
        (Ok(options), Ok(exe)) => (options, exe),
        (Err(why), _) => return cannot(&why),
        (_, Err(why)) => return cannot(&why.to_string()),
    };
    kafka_app_core::server::log::note_panics(&paths::app_log(&paths::data_dir()));
    if !win::can_show() {
        // (the updater's installer is not kept waiting: it goes on in its console when no window comes)
        return if options.watch.is_some() {
            EXIT_FAILED
        } else {
            win::install_in_console(&exe, &options)
        };
    }
    let setup = Setup {
        layout: OnceLock::new(),
        session: Mutex::new(options.watch.as_deref().map(|run| Session::watching(run, now_ms()))),
        options,
        exe,
        answers: Mutex::new(None),
        page: AtomicU8::new(WAITING),
        closed: AtomicBool::new(false),
        leaving: AtomicBool::new(false),
    };
    tauri::Builder::default()
        .manage(setup)
        .plugin(crate::stay_on_the_app())
        .invoke_handler(crate::commands::setup::handler())
        .on_window_event(on_window_event)
        .setup(|app| {
            let app = app.handle();
            // (an error handed back here would end this process at once, with nothing installed and nothing said)
            if let Err(e) = begin(app) {
                host::log(&format!("the installer's window could not be made: {e}"));
                in_background(app, "setup-no-window", no_window);
            }
            Ok(())
        })
        .build(crate::context())
        .expect("Koaxia TTS could not start the installer's window")
        .run(|_, _| {});
    EXIT_FAILED // (not reached: the window ends with a code of its own)
}

fn cannot(why: &str) -> i32 {
    host::warn_box(&format!("Koaxia TTS Setup could not start: {why}"));
    EXIT_FAILED
}

fn begin<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let watched = app.state::<Setup>().options.watch.clone();
    if watched.is_some() {
        in_background(app, "setup-follow", |app| follow(app, None));
    }
    // Before the window is made: a broken WebView2 can keep that waiting for ever
    in_background(app, "setup-page-watch", |app| {
        std::thread::sleep(PAGE_WAIT);
        no_window(app);
    });
    #[cfg(feature = "test-hooks")]
    if std::env::var_os("KAFKA_APP_TEST_SETUP_NO_WINDOW").is_some() {
        return Err(tauri::Error::WindowNotFound);
    }
    let mut config = app
        .config()
        .app
        .windows
        .first()
        .cloned()
        .ok_or(tauri::Error::WindowNotFound)?;
    config.label = WINDOW.into();
    config.title = "Koaxia TTS Setup".into();
    config.url = tauri::WebviewUrl::App(PAGE.into());
    // A folder of its own: the installed app may be open, and WebView2 lets two programs share one only when both ask for
    // the same of it
    let builder =
        WebviewWindowBuilder::from_config(app, &config)?.data_directory(paths::data_dir().join("setup-window"));
    host::with_test_args(builder).build()?;
    Ok(())
}

/// No page came: the console installer runs in its place, and this process ends with its code.
fn no_window<R: Runtime>(app: &AppHandle<R>) {
    let setup = app.state::<Setup>();
    if !setup.page_is(GAVE_UP) {
        return;
    }
    host::log("the installer's window did not come up: the console installer runs");
    let code = match setup.options.watch {
        Some(_) => EXIT_FAILED, // (it installs already)
        None => win::install_in_console(&setup.exe, &setup.options),
    };
    std::process::exit(code);
}

/// Work that waits, on a thread of its own.
fn in_background<R: Runtime>(app: &AppHandle<R>, name: &str, work: impl FnOnce(&AppHandle<R>) + Send + 'static) {
    let handle = app.clone();
    if let Err(e) = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || work(&handle))
    {
        host::log(&format!("{name}: {e}"));
    }
}

// ---- The page asks ----------------------------------------------------------------------------------------

/// The page is up: the window shows.
pub fn page_up<R: Runtime>(app: &AppHandle<R>) {
    let setup = app.state::<Setup>();
    if !setup.page_is(UP) {
        return;
    }
    host::log("the installer's window is up");
    if !setup.closed.load(Ordering::SeqCst) {
        show(app);
    }
}

/// The install as it is now. `None` on the Setup screen.
pub fn view(setup: &Setup) -> Option<View> {
    let native = setup.layout().is_native();
    lock(&setup.session)
        .as_mut()
        .map(|session| session.view_for(now_ms(), native))
}

/// Install, with the player's answers.
pub fn install<R: Runtime>(app: &AppHandle<R>, answers: Answers) -> Result<(), String> {
    let setup = app.state::<Setup>();
    if setup.options.watch.is_some() {
        return Err("This update is under way.".into());
    }
    start(app, Some(answers))
}

/// Try again, with the same choices.
pub fn retry<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let answers = lock(&app.state::<Setup>().answers).clone();
    start(app, answers)
}

fn start<R: Runtime>(app: &AppHandle<R>, answers: Option<Answers>) -> Result<(), String> {
    let setup = app.state::<Setup>();
    if setup.page.load(Ordering::SeqCst) == GAVE_UP {
        return Err("The installer runs in its own window.".into());
    }
    let nonce = win::new_run().map_err(|e| e.to_string())?;
    let run = kafka_app_core::install::rules::window_run(std::process::id(), &nonce);
    let params = choices::install_params(&setup.options.kit, setup.options.fast, &run, answers.as_ref());
    {
        // One at a time: a second press while Windows asks starts nothing
        let mut session = lock(&setup.session);
        if setup.leaving.load(Ordering::SeqCst) {
            return Err("Setup is closing.".into());
        }
        if session.as_ref().is_some_and(|s| !s.is_over()) {
            return Err("It is installing already.".into());
        }
        *session = Some(match session.as_ref() {
            Some(earlier) => Session::again(&run, now_ms(), earlier),
            None => Session::asking(&run, now_ms()),
        });
    }
    *lock(&setup.answers) = answers;
    in_background(app, "setup-install", move |app| {
        let setup = app.state::<Setup>();
        let answer = win::launch(&setup.exe, &params);
        let (installer, answered) = match answer {
            Ok(Some(installer)) => (Some(installer), Ok(true)),
            Ok(None) => (None, Ok(false)),
            Err(why) => (None, Err(why.to_string())),
        };
        if let Some(session) = lock(&setup.session).as_mut() {
            session.answered(answered);
        }
        match installer {
            Some(installer) => follow(app, Some(installer)),
            None => over(app),
        }
    });
    Ok(())
}

pub fn cancel(setup: &Setup) {
    if let Some(session) = lock(&setup.session).as_mut() {
        session.cancel(); // (`follow` tells the installer)
    }
}

/// The page closes the window: the player has said so, or there is nothing left to ask about. An app the install had
/// closed opens in its place.
pub fn close<R: Runtime>(app: &AppHandle<R>) {
    let setup = app.state::<Setup>();
    let end = match lock(&setup.session).as_ref() {
        None => Some((EXIT_CANCELLED, false)),
        Some(session) if session.is_over() => Some((session.exit_code(), session.reopens())),
        // It carries on, and whoever started this window waits for how it ends. Noted while the session is held: `over`
        // sees it, or this sees that it is over
        Some(_) => {
            setup.closed.store(true, Ordering::SeqCst);
            None
        }
    };
    match end {
        Some((code, open_app)) => leave(app, code, open_app),
        None => {
            hide(app);
            // It ended just then and has something to say, but was shown before this hid it
            if !setup.closed.load(Ordering::SeqCst) {
                show(app);
            }
        }
    }
}

/// Open Koaxia TTS, on the Done screen: the app in front, and this window gone. An app that cannot be started is said,
/// and the window stays.
pub fn open_app<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let setup = app.state::<Setup>();
    {
        // Only Done offers Open. Claim the handoff under the same lock as Try again.
        let session = lock(&setup.session);
        if !session
            .as_ref()
            .is_some_and(|s| s.is_over() && s.exit_code() == EXIT_OK)
        {
            return Err("Finish installing Koaxia TTS before opening it.".into());
        }
        if setup.leaving.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
    }
    match win::open_app(true) {
        Ok(how) => {
            host::log(how.says());
            app.exit(EXIT_OK);
            Ok(())
        }
        Err(why) => {
            setup.leaving.store(false, Ordering::SeqCst);
            Err(why.to_string())
        }
    }
}

/// The window goes with the installer's code. If it owes the app a reopen, wait off the window's own thread.
fn leave<R: Runtime>(app: &AppHandle<R>, code: i32, open_app: bool) {
    let setup = app.state::<Setup>();
    {
        // Try again may already have started a new install. A close for the last one never ends the new one.
        let session = lock(&setup.session);
        if session.as_ref().is_some_and(|s| !s.is_over()) || setup.leaving.swap(true, Ordering::SeqCst) {
            return;
        }
    }
    if !open_app {
        app.exit(code);
        return;
    }
    in_background(app, "setup-leave", move |app| {
        match win::open_app(false) {
            Ok(how) => host::log(how.says()),
            Err(why) => host::log(&format!("Koaxia TTS could not be opened again: {why}")),
        }
        app.exit(code);
    });
}

// ---- The installer, followed to its end -------------------------------------------------------------------

/// Reads where the installer is until it is over. `own`: the process this window started; else the updater's.
fn follow<R: Runtime>(app: &AppHandle<R>, own: Option<Installer>) {
    let setup = app.state::<Setup>();
    let file = win::progress_file();
    let mut away_since: Option<Instant> = None;
    loop {
        // Whether it is there comes first, what it wrote after: its last word is never missed
        let ended = match &own {
            Some(installer) => installer.ended_within(LOOK),
            None => {
                std::thread::sleep(LOOK);
                Ok(None)
            }
        };
        let away = own.is_none() && !win::installer_there();
        away_since = if away {
            away_since.or_else(|| Some(Instant::now()))
        } else {
            None
        };
        let mut session = lock(&setup.session);
        let Some(session) = session.as_mut() else { return };
        session.read(&file);
        match ended {
            Ok(None) => {}
            Ok(code) => session.gone(code),
            // Windows does not say whether it still runs
            Err(e) => {
                host::log(&format!("the installer cannot be followed: {e}"));
                session.gone(None);
            }
        }
        if away_since.is_some_and(|since| since.elapsed() >= AWAY) {
            session.not_there(now_ms());
        }
        if session.is_over() {
            break;
        }
        if session.wants_cancel()
            && let Err(e) = win::ask_to_cancel(session.run())
        {
            host::log(&format!("the installer cannot be asked to cancel: {e}"));
            session.cannot_cancel();
        }
    }
    over(app);
}

/// It has ended (`session::at_the_end`): the window goes and the app it had closed comes up in its place, or it stays in
/// front alone with what is to be read. A window the player closed goes for good, or comes back with that.
fn over<R: Runtime>(app: &AppHandle<R>) {
    let setup = app.state::<Setup>();
    let native = setup.layout().is_native();
    let (view, code, reopen) = {
        let mut session = lock(&setup.session);
        let Some(session) = session.as_mut() else { return };
        (
            session.view_for(now_ms(), native),
            session.exit_code(),
            session.reopens(),
        )
    };
    host::log(&format!(
        "the install is over: {:?} ({code}){}",
        view.screen,
        if reopen { ", the app was open" } else { "" }
    ));
    let update = setup.options.watch.is_some();
    let closed = setup.closed.swap(false, Ordering::SeqCst);
    match session::at_the_end(&view, code, update, closed, reopen) {
        End::Leave { open_app } => {
            // (a Done that nobody has seen yet, with nothing coming in its place, is shown for a moment)
            if !open_app && !closed && code != EXIT_FULL_KIT {
                std::thread::sleep(DONE_FOR);
            }
            leave(app, code, open_app);
        }
        End::ComeBack => show(app),
        End::Stay => {}
    }
}

// ---- The window -------------------------------------------------------------------------------------------

fn window<R: Runtime>(app: &AppHandle<R>) -> Option<WebviewWindow<R>> {
    app.get_webview_window(WINDOW)
}

/// The window shown, in front. Nobody pressed for it (the page is up, or the install ended with something to read): a
/// game in front keeps its place, and the window waits in the taskbar, which flashes.
fn show<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = window(app) else { return };
    if win::game_in_front() {
        host::log("World of Warcraft is in front: the installer's window waits in the taskbar");
        if let Ok(hwnd) = window.hwnd() {
            win::show_behind(hwnd.0 as isize);
        }
        let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
        return; // (the page hears that it can be seen when the player opens it: `on_window_event`)
    }
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
    let _ = window.emit(VISIBLE_EVENT, true);
}

fn hide<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = window(app) {
        let _ = window.emit(VISIBLE_EVENT, false);
        let _ = window.hide();
    }
}

fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    let app = window.app_handle();
    match event {
        // Alt+F4, or Close in the taskbar: the page asks when there is something to ask
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            if app.state::<Setup>().page.load(Ordering::SeqCst) == UP {
                let _ = window.emit(CLOSE_EVENT, ());
            } else {
                close(app);
            }
        }
        WindowEvent::Resized(_) => {
            let seen = window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false);
            let _ = window.emit(VISIBLE_EVENT, seen);
        }
        _ => {}
    }
}

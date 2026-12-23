//! The installer's window (`--setup --kit <kit>`; docs/REDESIGN.md, section 12): `installer.html` in the app's frame, in a
//! process of its own that runs as the player. It starts the installer, which Windows asks about, or watches the one the
//! updater started, and shows where it is. Without WebView2, or as an administrator, there is no window: the installer
//! runs in its console, as it does without this.
//!
//! The page asks through `commands/setup.rs`; the words of every screen are core's (`setup/session.rs`).

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kafka_app_core::install::options::{EXIT_CANCELLED, EXIT_FAILED, EXIT_FULL_KIT};
use kafka_app_core::paths;
use kafka_app_core::setup::choices::{self, Answers, SetupOptions};
use kafka_app_core::setup::session::{self, Session, View};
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
/// An update that is done stays this long: the installer opens the app behind it.
const DONE_FOR: Duration = Duration::from_secs(4);

/// The window's state (`tauri::State<Setup>`).
pub struct Setup {
    pub options: SetupOptions,
    /// This exe, the kit's own: what it starts as the installer.
    exe: PathBuf,
    /// What the player chose. `None` in an update, which changes none of it.
    answers: Mutex<Option<Answers>>,
    session: Mutex<Option<Session>>,
    /// [`WAITING`], then one of [`UP`] and [`GAVE_UP`], for good.
    page: AtomicU8,
    /// The player closed the window while it installs: it is hidden, and this process stays until the end.
    closed: AtomicBool,
}

/// The page has not said a word yet.
const WAITING: u8 = 0;
const UP: u8 = 1;
/// It never came: the console installer runs in its place.
const GAVE_UP: u8 = 2;

impl Setup {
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
        session: Mutex::new(options.watch.as_deref().map(|run| Session::watching(run, now_ms()))),
        options,
        exe,
        answers: Mutex::new(None),
        page: AtomicU8::new(WAITING),
        closed: AtomicBool::new(false),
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
    lock(&setup.session).as_mut().map(|session| session.view(now_ms()))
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
    let run = win::new_run().map_err(|e| e.to_string())?;
    let params = choices::install_params(&setup.options.kit, setup.options.fast, &run, answers.as_ref());
    {
        // One at a time: a second press while Windows asks starts nothing
        let mut session = lock(&setup.session);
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

/// The page closes the window: the player has said so, or there is nothing left to ask about.
pub fn close<R: Runtime>(app: &AppHandle<R>) {
    let setup = app.state::<Setup>();
    let code = match lock(&setup.session).as_ref() {
        None => Some(EXIT_CANCELLED),
        Some(session) if session.is_over() => Some(session.exit_code()),
        // It carries on, and whoever started this window waits for how it ends. Noted while the session is held: `over`
        // sees it, or this sees that it is over
        Some(_) => {
            setup.closed.store(true, Ordering::SeqCst);
            None
        }
    };
    match code {
        Some(code) => app.exit(code),
        None => {
            hide(app);
            // It ended just then and has something to say, but was shown before this hid it
            if !setup.closed.load(Ordering::SeqCst) {
                show(app);
            }
        }
    }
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

/// It has ended. A window the player closed goes for good, or comes back with what they need to know.
fn over<R: Runtime>(app: &AppHandle<R>) {
    let setup = app.state::<Setup>();
    let (view, code) = {
        let mut session = lock(&setup.session);
        let Some(session) = session.as_mut() else { return };
        (session.view(now_ms()), session.exit_code())
    };
    host::log(&format!("the install is over: {:?} ({code})", view.screen));
    let update = setup.options.watch.is_some();
    // get-kafka.ps1 downloads the full kit next, and opens that one's window
    if code == EXIT_FULL_KIT && !update {
        app.exit(code);
        return;
    }
    if update && session::nothing_to_read(&view) {
        std::thread::sleep(DONE_FOR);
        app.exit(code);
        return;
    }
    if setup.closed.swap(false, Ordering::SeqCst) {
        if view.screen == session::Screen::Stopped || !view.notes.is_empty() {
            show(app);
        } else {
            app.exit(code);
        }
    }
}

// ---- The window -------------------------------------------------------------------------------------------

fn window<R: Runtime>(app: &AppHandle<R>) -> Option<WebviewWindow<R>> {
    app.get_webview_window(WINDOW)
}

fn show<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = window(app) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        let _ = window.emit(VISIBLE_EVENT, true);
    }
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

//! The installer's window: what its page asks (`js/installer.js`), answered by `crate::setup`. These commands exist in
//! that window alone; the app's own handler does not have them, nor this one the app's.

use kafka_app_core::GITHUB_URL;
use kafka_app_core::setup::choices::{Answers, Drive, Folder};
use kafka_app_core::setup::probes::Info;
use kafka_app_core::setup::session::View;
use kafka_app_core::win::setup as win;
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Runtime, State, WebviewWindow};

use crate::host;
use crate::setup::{self, Setup};

/// This window's whole invoke handler.
pub fn handler<R: Runtime>() -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        setup_info,
        setup_pick_folder,
        setup_use_folder,
        setup_install,
        setup_retry,
        setup_view,
        setup_cancel,
        setup_log,
        setup_open,
        setup_ready,
        setup_close,
    ]
}

/// The install folder as it is now chosen.
#[derive(Serialize)]
struct Choice {
    folder: Folder,
    drives: Vec<Drive>,
}

impl Choice {
    fn of(path: &str, setup: &Setup) -> Choice {
        let (folder, drives) = win::folder_choice(path, setup.layout());
        Choice { folder, drives }
    }
}

/// What the Setup screen opens with.
#[tauri::command(async)]
fn setup_info(setup: State<'_, Setup>) -> Info {
    win::info(&setup.options, setup.layout())
}

/// Change: Windows' own folder picker. Nothing when the player closed it.
#[tauri::command(async)]
fn setup_pick_folder<R: Runtime>(
    window: WebviewWindow<R>,
    setup: State<'_, Setup>,
    from: String,
) -> Result<Option<Choice>, String> {
    let owner = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
    // A thread of its own: the picker needs one that is COM's own way (an apartment), and keeps it until it closes
    let picked = std::thread::spawn(move || win::pick_folder(owner, &from))
        .join()
        .map_err(|_| "Windows' folder picker did not open".to_string())?;
    match picked {
        Ok(path) => Ok(path.map(|path| Choice::of(&path, &setup))),
        Err(why) => Err(format!("Windows' folder picker did not open: {why}")),
    }
}

/// A drive the window offered.
#[tauri::command(async)]
fn setup_use_folder(setup: State<'_, Setup>, path: String) -> Choice {
    Choice::of(&path, &setup)
}

/// Install with these answers. Windows asks for permission next.
#[tauri::command(async)]
fn setup_install<R: Runtime>(
    app: AppHandle<R>,
    dir: String,
    name: String,
    start_with_windows: bool,
) -> Result<(), String> {
    let answers = Answers {
        dir,
        name,
        start_with_windows,
    };
    setup::install(&app, answers)
}

#[tauri::command(async)]
fn setup_retry<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    setup::retry(&app)
}

/// The install as it is now. Nothing on the Setup screen.
#[tauri::command(async)]
fn setup_view(setup: State<'_, Setup>) -> Option<View> {
    setup::view(&setup)
}

#[tauri::command(async)]
fn setup_cancel(setup: State<'_, Setup>) {
    setup::cancel(&setup);
}

/// The log's last lines.
#[tauri::command(async)]
fn setup_log() -> Vec<String> {
    win::log_end()
}

/// Opens one of three things this window knows by itself; the page only says which. The app opens in front and this
/// window goes (`setup::open_app`).
#[tauri::command(async)]
fn setup_open<R: Runtime>(app: AppHandle<R>, what: String) -> Result<(), String> {
    match what.as_str() {
        "log" => win::open_log(),
        "app" => return setup::open_app(&app),
        "project" => super::app::open_in_browser(GITHUB_URL),
        _ => return Err(format!("nothing to open: {what:.40}")),
    }
    .map_err(|e| e.to_string())
}

/// The page is up (`report`: what it built, for the log).
#[tauri::command(async)]
fn setup_ready<R: Runtime>(app: AppHandle<R>, report: Value) {
    if let Some(why) = report.get("error") {
        host::log(&format!("the installer's page did not start: {why}"));
    }
    setup::page_up(&app);
}

#[tauri::command(async)]
fn setup_close<R: Runtime>(app: AppHandle<R>) {
    setup::close(&app);
}

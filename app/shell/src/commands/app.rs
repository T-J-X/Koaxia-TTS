//! The app itself: what it is (`app_info`), the page saying it is up (`ui_ready`), the one way the page
//! reaches the server (`server_call`, through `kafka_app_core::server_api`), and the app's life: Restart,
//! Quit, hiding to the tray, and the tray menu window's own commands (`tray_*`). The host tells the page
//! `app://visibility` (`"shown"` / `"hidden"`) whenever the window is shown, hidden or minimised.

use std::path::PathBuf;
use std::time::Duration;

use kafka_app_core::server_api::{self, Method};
use kafka_app_core::{paths, version};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Runtime, State};

use crate::host::{self, HostState, QuitAnswer, RestartAnswer};
use crate::smoke::SmokeTest;
use crate::tray::{self, TrayView};

super::area_commands![
    app_info,
    ui_ready,
    server_call,
    open_link,
    restart_server,
    quit_app,
    hide_to_tray,
    app_visibility,
    tray_state,
    tray_layout,
    tray_action,
    tray_hide,
];

#[derive(Serialize)]
pub struct AppInfo {
    name: &'static str,
    author: &'static str,
    github: &'static str,
    app_version: &'static str,
    /// The installed kit's tag (`kit-version.txt`), and how it reads ("Alpha 0.12.2").
    kit_tag: String,
    kit_version: String,
    /// Known before the server answers, including on first launch.
    native: bool,
    port: u16,
    data_dir: PathBuf,
}

/// What the header and the tray menu show about the app. (Every command that touches files or processes
/// is async: Tauri runs sync commands on the main thread.)
#[tauri::command(async)]
fn app_info(host: State<'_, HostState>) -> AppInfo {
    let kit_tag = version::installed_kit_tag(&host.install_dir, &paths::local_appdata());
    let kit_version = host.kit_version().to_string();
    AppInfo {
        name: kafka_app_core::PRODUCT_NAME,
        author: kafka_app_core::AUTHOR,
        github: kafka_app_core::GITHUB_URL,
        app_version: kafka_app_core::APP_VERSION,
        kit_version,
        kit_tag,
        #[cfg(windows)]
        native: kafka_app_core::win::settings::native_server(),
        #[cfg(not(windows))]
        native: false,
        port: host.client().port(),
        data_dir: paths::data_dir(),
    }
}

/// The page has built its frame and tabs. `report` says what it built; with `--smoke-test` it is written
/// out and the app exits.
#[tauri::command(async)]
fn ui_ready<R: Runtime>(app: AppHandle<R>, smoke: State<'_, SmokeTest>, report: Value) {
    crate::host::log("the window's page is up");
    host::page_up(&app);
    smoke.finish(&app, report);
}

#[derive(Serialize)]
pub struct ServerAnswer {
    status: u16,
    body: Value,
}

/// One call to the server: `GET` or `POST` on one of the app's routes, with a JSON body for a POST.
/// Fails with a message when the server is not there, does not answer in time, or the route is not one
/// the app calls.
#[tauri::command]
async fn server_call(
    host: State<'_, HostState>,
    method: String,
    path: String,
    body: Option<Value>,
    timeout_ms: Option<u64>,
) -> Result<ServerAnswer, String> {
    let method = Method::parse(&method).ok_or_else(|| format!("unknown method {method}"))?;
    let client = host.client();
    let timeout = timeout_ms
        .map(Duration::from_millis)
        .unwrap_or(server_api::DEFAULT_TIMEOUT);
    tauri::async_runtime::spawn_blocking(move || {
        let raw = match (method, body) {
            (Method::Post, Some(b)) => Some(serde_json::to_vec(&b).map_err(|e| e.to_string())?),
            _ => None,
        };
        let resp = client
            .request(method, &path, raw.as_deref(), timeout)
            .map_err(|e| e.to_string())?;
        let body = if resp.body.is_empty() {
            Value::Null
        } else {
            resp.json().map_err(|e| e.to_string())?
        };
        Ok(ServerAnswer {
            status: resp.status,
            body,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Opens one of the app's web pages (`kafka_app_core::LINKS`) in the default browser.
#[tauri::command(async)]
fn open_link(url: String) -> Result<(), String> {
    if !kafka_app_core::link_allowed(&url) {
        return Err(format!("not a page the app opens: {url:.80}"));
    }
    open_in_browser(&url).map_err(|e| format!("the browser did not open: {e}"))
}

/// rundll32 by its full path in System32: a bare name would be looked for in the app's own folder first.
#[cfg(windows)]
pub(super) fn open_in_browser(url: &str) -> std::io::Result<()> {
    let windows = kafka_app_core::tools::system_root();
    hidden(
        std::process::Command::new(windows.join(r"System32\rundll32.exe")).args(["url.dll,FileProtocolHandler", url]),
    )
    .spawn()
    .map(drop)
}

/// A process started with no console window of its own.
#[cfg(windows)]
pub(super) fn hidden(command: &mut std::process::Command) -> &mut std::process::Command {
    use std::os::windows::process::CommandExt;
    command.creation_flags(kafka_app_core::win::CREATE_NO_WINDOW)
}

#[cfg(not(windows))]
pub(super) fn hidden(command: &mut std::process::Command) -> &mut std::process::Command {
    command
}

#[cfg(not(windows))]
pub(super) fn open_in_browser(url: &str) -> std::io::Result<()> {
    std::process::Command::new("xdg-open").arg(url).spawn().map(drop)
}

/// The Restart button: with a server, stops it and starts it again; without one, starts it. Answers when the
/// new server has been started (not when it listens): `{ action: "Restart" | "Start", how }`, `how` being
/// `direct`, `command`, `task`, or `""` when nothing could start it.
#[tauri::command]
async fn restart_server<R: Runtime>(app: AppHandle<R>) -> Result<RestartAnswer, String> {
    tauri::async_runtime::spawn_blocking(move || host::restart_server(&app))
        .await
        .map_err(|e| e.to_string())
}

/// Quit Koaxia TTS: the app and the server it runs. While WoW runs it asks first (`{ asked: true }`: the
/// question is shown, and its Quit calls this again with `confirmed`); `dont_ask_again` with a confirmed quit
/// stops it asking.
#[tauri::command(async)]
fn quit_app<R: Runtime>(app: AppHandle<R>, confirmed: Option<bool>, dont_ask_again: Option<bool>) -> QuitAnswer {
    host::request_quit(&app, confirmed.unwrap_or(false), dont_ask_again.unwrap_or(false))
}

/// The window to the tray (as X does); with no tray icon, the app closes and leaves the server running.
#[tauri::command(async)]
fn hide_to_tray<R: Runtime>(app: AppHandle<R>) {
    host::close_main(&app);
}

/// Whether the window is shown now (`"shown"` / `"hidden"`), for a page that starts before the first
/// `app://visibility`.
#[tauri::command(async)]
fn app_visibility<R: Runtime>(app: AppHandle<R>) -> &'static str {
    host::visibility(&app)
}

/// What the tray menu window draws: its mode, header, state and items.
#[tauri::command(async)]
fn tray_state<R: Runtime>(app: AppHandle<R>) -> TrayView {
    tray::view(&app)
}

/// The tray menu page has drawn itself at this size (CSS pixels): the host places and shows it.
#[tauri::command(async)]
fn tray_layout<R: Runtime>(app: AppHandle<R>, width: f64, height: f64) -> Result<(), String> {
    if !(width.is_finite() && height.is_finite()) {
        return Err("not a size".into());
    }
    tray::layout(&app, width, height);
    Ok(())
}

/// A tray menu item chosen, by its id.
#[tauri::command(async)]
fn tray_action<R: Runtime>(app: AppHandle<R>, id: kafka_app_core::tray::TrayItem) {
    tray::action(&app, id);
}

/// Hides the tray menu window (Esc, Keep running).
#[tauri::command(async)]
fn tray_hide<R: Runtime>(app: AppHandle<R>) {
    tray::hide_menu(&app);
}

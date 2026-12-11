//! The app itself: what it is (`app_info`), the page saying it is up (`ui_ready`), and the one way the
//! page reaches the server (`server_call`, through `kafka_app_core::server_api`).

use std::path::PathBuf;
use std::time::Duration;

use kafka_app_core::server_api::{self, Method};
use kafka_app_core::{paths, version};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Runtime, State};

use crate::host::HostState;
use crate::smoke::SmokeTest;

super::area_commands![app_info, ui_ready, server_call, open_link];

#[derive(Serialize)]
pub struct AppInfo {
    name: &'static str,
    author: &'static str,
    github: &'static str,
    app_version: &'static str,
    /// The installed kit's tag (`kit-version.txt`), and how it reads ("Alpha 0.12.2").
    kit_tag: String,
    kit_version: String,
    port: u16,
    data_dir: PathBuf,
}

/// What the header and the tray menu show about the app. (Every command that touches files or processes
/// is async: Tauri runs sync commands on the main thread.)
#[tauri::command(async)]
fn app_info(host: State<'_, HostState>) -> AppInfo {
    let kit_tag = version::installed_kit_tag(&host.install_dir, &paths::local_appdata());
    AppInfo {
        name: kafka_app_core::PRODUCT_NAME,
        author: kafka_app_core::AUTHOR,
        github: kafka_app_core::GITHUB_URL,
        app_version: kafka_app_core::APP_VERSION,
        kit_version: version::format_kit_version(&kit_tag),
        kit_tag,
        port: host.client.port(),
        data_dir: paths::data_dir(),
    }
}

/// The page has built its frame and tabs. `report` says what it built; with `--smoke-test` it is written
/// out and the app exits.
#[tauri::command(async)]
fn ui_ready<R: Runtime>(app: AppHandle<R>, smoke: State<'_, SmokeTest>, report: Value) {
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
    let client = host.client;
    let timeout = timeout_ms.map(Duration::from_millis).unwrap_or(server_api::DEFAULT_TIMEOUT);
    tauri::async_runtime::spawn_blocking(move || {
        let raw = match (method, body) {
            (Method::Post, Some(b)) => Some(serde_json::to_vec(&b).map_err(|e| e.to_string())?),
            _ => None,
        };
        let resp = client.request(method, &path, raw.as_deref(), timeout).map_err(|e| e.to_string())?;
        let body = if resp.body.is_empty() { Value::Null } else { resp.json().map_err(|e| e.to_string())? };
        Ok(ServerAnswer { status: resp.status, body })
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

#[cfg(windows)]
pub(super) fn open_in_browser(url: &str) -> std::io::Result<()> {
    hidden(std::process::Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", url])).spawn().map(drop)
}

/// A process started with no console window of its own.
#[cfg(windows)]
pub(super) fn hidden(command: &mut std::process::Command) -> &mut std::process::Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW)
}

#[cfg(not(windows))]
pub(super) fn hidden(command: &mut std::process::Command) -> &mut std::process::Command {
    command
}

#[cfg(not(windows))]
pub(super) fn open_in_browser(url: &str) -> std::io::Result<()> {
    std::process::Command::new("xdg-open").arg(url).spawn().map(drop)
}

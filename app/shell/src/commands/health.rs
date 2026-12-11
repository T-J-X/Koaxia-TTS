//! The server's state (`/health` and what the window shows from it, `kafka_app_core::health`), and the
//! Health tab: the six voice checks of this PC (`kafka_app_core::checks`) and its four tools.

use std::process::Command;

use kafka_app_core::checks::{self, Check, Summary};
use kafka_app_core::health::{self, LiveStatus};
use kafka_app_core::tools::{self, Launch, Tool};
use kafka_app_core::paths;
use serde::Serialize;
use serde_json::Value;
use tauri::State;

use crate::host::HostState;

super::area_commands![health, voice_checks, run_tool];

#[derive(Serialize)]
pub struct HealthAnswer {
    /// The colour, status line, greeting and tray tip.
    status: LiveStatus,
    /// The server's own answer (`null`: nothing answered).
    health: Value,
}

/// Reads `/health` once. `who` is the player's name as the greeting says it.
#[tauri::command]
async fn health(host: State<'_, HostState>, who: Option<String>) -> Result<HealthAnswer, String> {
    let client = host.client;
    let answer = tauri::async_runtime::spawn_blocking(move || client.health()).await.map_err(|e| e.to_string())?;
    let who = who.filter(|w| !w.trim().is_empty()).unwrap_or_else(|| "there".into());
    let status = health::live_status(answer.as_ref(), client.port(), who.trim());
    Ok(HealthAnswer { status, health: answer.unwrap_or(Value::Null) })
}

#[derive(Serialize)]
pub struct VoiceChecks {
    /// The six rows, in order.
    checks: Vec<Check>,
    /// "All 6 checks passed", or how many did and what to do.
    summary: Summary,
    /// The path a chat line takes, with the server's port.
    pipeline: String,
}

/// Runs the six checks of this PC. They read the registry, the engine's file and SAPI's voice list, so they
/// run on a blocking thread; the page asks when the tab opens and on F5, never on a timer.
#[tauri::command]
async fn voice_checks(host: State<'_, HostState>) -> Result<VoiceChecks, String> {
    let port = host.client.port();
    let checks = tauri::async_runtime::spawn_blocking(read_checks).await.map_err(|e| e.to_string())??;
    Ok(VoiceChecks { summary: checks::summary(&checks), checks, pipeline: checks::pipeline_line(port) })
}

#[cfg(windows)]
fn read_checks() -> Result<Vec<Check>, String> {
    Ok(checks::evaluate(&kafka_app_core::win::checks::facts()))
}

#[cfg(not(windows))]
fn read_checks() -> Result<Vec<Check>, String> {
    Err("the voice checks need Windows".into())
}

/// Starts one of the tools: `doctor`, `console` (the voice console), `logs` (the logs folder) or
/// `simulate` (Simulate WoW), as the WPF buttons start them, from the install folder.
#[tauri::command(async)]
fn run_tool(host: State<'_, HostState>, tool: String) -> Result<(), String> {
    let tool = Tool::parse(&tool).ok_or_else(|| format!("unknown tool {tool:.40}"))?;
    let data_dir = paths::data_dir();
    let found = tool.file().and_then(|name| {
        tools::kit_file_candidates(&host.install_dir, name).into_iter().find(|p| p.is_file())
    });
    if tool == Tool::Logs {
        std::fs::create_dir_all(&data_dir).map_err(|e| format!("the logs folder was not made: {e}"))?;
    }
    let voice = super::voice::voice_name();
    let launch = tools::tool_launch(tool, found, &data_dir, &voice, &tools::system_root())?;
    start(&launch).map_err(|e| format!("{} did not start: {e}", tool.title()))
}

/// Starts what a [`Launch`] says, not waiting for it (a console tool gets a console window of its own).
pub(super) fn start(launch: &Launch) -> std::io::Result<()> {
    let mut command = Command::new(&launch.program);
    command.args(&launch.args);
    if let Some(dir) = &launch.dir {
        command.current_dir(dir);
    }
    if launch.console {
        new_console(&mut command);
    }
    command.spawn().map(drop)
}

#[cfg(windows)]
fn new_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    command.creation_flags(CREATE_NEW_CONSOLE);
}

#[cfg(not(windows))]
fn new_console(_command: &mut Command) {}

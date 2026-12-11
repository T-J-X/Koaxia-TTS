//! The server's state: `/health` and what the window shows from it (`kafka_app_core::health`).

use kafka_app_core::health::{self, LiveStatus};
use serde::Serialize;
use serde_json::Value;
use tauri::State;

use crate::host::HostState;

super::area_commands![health];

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

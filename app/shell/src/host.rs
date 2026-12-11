//! The host: single instance, quit, and supervising the server (C2 builds these out). For now it holds
//! what the commands share: the server client and the install folder.

use std::path::PathBuf;

use kafka_app_core::server_api::{self, Client};

/// Shared by every command (`tauri::State<HostState>`).
pub struct HostState {
    pub client: Client,
    /// The kit's install folder (where `kit-version.txt` is): the exe's folder.
    pub install_dir: PathBuf,
}

impl HostState {
    pub fn new() -> Self {
        let install_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        HostState { client: Client::new(server_api::DEFAULT_PORT), install_dir }
    }
}

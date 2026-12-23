//! The WoW tab: where WoW and the Spoken Players addon are (`kafka_app_core::wow`), the voice to pick in
//! `/sp`, and Edit lexicon (Notepad on `server\lexicon.txt` in the install folder).

use kafka_app_core::{tools, wow};
use serde::Serialize;
use tauri::State;

use crate::host::HostState;

super::area_commands![wow_setup, edit_lexicon];

#[derive(Serialize)]
pub struct WowSetup {
    /// Step 01: what was found, in words.
    addon: wow::AddonStep,
    /// The flavours WoW and the addon were found in.
    found: wow::Detection,
    /// Step 03: the voice's exact name, and the sentence that names it.
    voice_name: String,
    pick_text: String,
}

/// Looks for WoW and Spoken Players on this PC (the registry, then the usual folders). Reads the disk (a
/// sleeping drive can take seconds), so on a blocking thread; the page asks when the tab opens and on F5,
/// never on a timer.
#[tauri::command]
async fn wow_setup() -> Result<WowSetup, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let found = wow::detect(&roots());
        let voice_name = super::voice::voice_name();
        WowSetup {
            addon: wow::addon_step(&found),
            found,
            pick_text: wow::pick_step_text(&voice_name),
            voice_name,
        }
    })
    .await
    .map_err(|e| e.to_string())
}

/// Opens the lexicon in Notepad: as administrator when the player may not write the file, which Windows asks about
/// first. That question stays open as long as the player likes, so all of it runs on a blocking thread.
#[tauri::command]
async fn edit_lexicon(host: State<'_, HostState>) -> Result<(), String> {
    let install_dir = host.install_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let found = tools::lexicon_candidates(&install_dir)
            .into_iter()
            .find(|p| p.is_file());
        if let Some(file) = &found
            && tools::lexicon_needs_admin(&install_dir, file)
        {
            return notepad_as_administrator(file);
        }
        let launch = tools::lexicon_launch(found, &tools::system_root())?;
        super::health::start(&launch).map_err(|e| format!("Notepad did not open: {e}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Notepad from Windows' own folder (not `%SystemRoot%`, which any program of the player's can change).
#[cfg(windows)]
fn notepad_as_administrator(file: &std::path::Path) -> Result<(), String> {
    use kafka_app_core::win::{elevate, install::sys};
    match elevate::start(&sys::system32("notepad.exe"), &format!("\"{}\"", file.display())) {
        Ok(true) => Ok(()),
        Ok(false) => Err(
            "Windows did not get a Yes, and only an administrator can change this file. Click Edit lexicon again, then Yes"
                .into(),
        ),
        Err(e) => Err(format!("Notepad did not open as administrator: {e}")),
    }
}

#[cfg(not(windows))]
fn notepad_as_administrator(_file: &std::path::Path) -> Result<(), String> {
    Err("needs Windows".into())
}

#[cfg(windows)]
fn roots() -> Vec<std::path::PathBuf> {
    kafka_app_core::win::wow::roots()
}

#[cfg(not(windows))]
fn roots() -> Vec<std::path::PathBuf> {
    Vec::new()
}

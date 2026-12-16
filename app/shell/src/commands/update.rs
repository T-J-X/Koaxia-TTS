//! The update check, the update channel and Download update (C6): `Start-UpdateCheck`, `Complete-UpdateCheck`,
//! `Set-UpdateChannel` and the `UpdateNowBtn` handler of `install/helper-ui.ps1` (lines 4760-4932). The
//! banner's words come from `kafka_app_core::update`; the page (`js/update.js`) decides when to check: at start,
//! every 30 minutes while the window can be seen, on the top bar's button, on the tray menu's Check for updates
//! (`app://check-updates`), and when the channel changes. Not the Tauri updater plugin (plan decision 10).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use kafka_app_core::update::{self, Banner, Channel, UpdateView};
use kafka_app_core::{kit_progress, paths, version};
use serde::Serialize;
use serde_json::Value;
use tauri::State;

use crate::host::{self, HostState, lock};

super::area_commands![
    update_info,
    set_update_channel,
    check_updates,
    download_update,
    update_progress
];

/// A check this recent is answered from its result: a manual check right after one on its own (or two
/// windows of the page asking at once) makes one request to GitHub, not two.
const REUSE: Duration = Duration::from_secs(10);

/// The last answer from GitHub, and when; one request at a time (the lock is held while it runs).
static LAST: Mutex<Option<(Instant, Result<Value, String>)>> = Mutex::new(None);

#[derive(Serialize)]
pub struct UpdateInfo {
    channel: Channel,
    /// The banner while a check asked for by hand runs.
    checking: Banner,
    /// The top bar button's tooltip with nothing ready.
    tooltip: String,
    /// How often the page checks on its own while the window can be seen.
    check_every_ms: u64,
}

fn info(channel: Channel) -> UpdateInfo {
    UpdateInfo {
        channel,
        checking: update::checking_banner(channel),
        tooltip: update::idle_tooltip(channel),
        check_every_ms: update::CHECK_EVERY.as_millis() as u64,
    }
}

/// The channel and the words the page needs before its first check.
#[tauri::command(async)]
fn update_info() -> UpdateInfo {
    info(sys::channel())
}

/// The channel button: saves `alpha` or `stable` (`HKCU\SOFTWARE\KafkaTTS\UpdateChannel`). Anything else is
/// alpha, as `Set-UpdateChannel` has it.
#[tauri::command(async)]
fn set_update_channel(channel: String) -> Result<UpdateInfo, String> {
    let channel = Channel::parse(Some(&channel));
    sys::set_channel(channel).map_err(|e| format!("the channel was not saved: {e}"))?;
    Ok(info(channel))
}

/// One check: GitHub's releases list (off the UI thread, with a User-Agent and a 45 s limit), and what the
/// banner says. `manual`: asked for by hand. `dismissed`: the update whose banner the player closed.
#[tauri::command]
async fn check_updates(
    host: State<'_, HostState>,
    manual: Option<bool>,
    dismissed: Option<String>,
) -> Result<UpdateView, String> {
    let install_dir = host.install_dir.clone();
    let manual = manual.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        let channel = sys::channel();
        let installed = version::installed_kit_tag(&install_dir, &paths::local_appdata());
        let releases = releases();
        if let Err(e) = &releases {
            host::log(&format!("update check: {e}"));
        }
        let view = update::complete_check(
            releases.as_ref().ok(),
            &installed,
            channel,
            manual,
            dismissed.as_deref(),
        );
        if let Some(tag) = &view.available {
            host::log(&format!(
                "update check: {tag} is ready on the {} channel",
                channel.as_str()
            ));
        }
        view
    })
    .await
    .map_err(|e| e.to_string())
}

/// GitHub's releases list: the last answer if it is very recent, else a new request.
fn releases() -> Result<Value, String> {
    let mut last = lock(&LAST);
    if let Some((at, answer)) = last.as_ref()
        && at.elapsed() < REUSE
    {
        return answer.clone();
    }
    let answer = test_hooks::releases().unwrap_or_else(update::fetch_releases);
    // Only an answer is reused: after a failure the next check (a retry by hand) asks again.
    *last = answer.is_ok().then(|| (Instant::now(), answer.clone()));
    answer
}

/// Download update. With `InstallerEngine` `rust` (R3) the app downloads and checks the kit itself and starts
/// the kit's own exe elevated with `--install`: no PowerShell. Otherwise (the default until the owner's live
/// check) Windows PowerShell runs get-kafka.ps1 in its own window (the channel and `KAFKA_KIT_PAUSE` set), as the
/// WPF app's button does. Either installer closes this app before it replaces the files.
#[tauri::command(async)]
fn download_update() -> Result<(), String> {
    let channel = sys::channel();
    if sys::rust_installer() {
        // One download at a time, whatever the page thinks (a reload resets its own flag)
        static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if RUNNING.swap(true, std::sync::atomic::Ordering::AcqRel) {
            return Err("an update is already downloading".into());
        }
        host::log(&format!(
            "download update: the Rust installer on the {} channel",
            channel.as_str()
        ));
        std::thread::spawn(move || {
            if let Err(e) = sys::run_rust_update(channel) {
                host::log(&format!("download update stopped: {e}"));
            }
            RUNNING.store(false, std::sync::atomic::Ordering::Release);
        });
        return Ok(());
    }
    host::log(&format!(
        "download update: get-kafka.ps1 on the {} channel",
        channel.as_str()
    ));
    sys::run_update(channel).map_err(|e| format!("the update did not start: {e}"))
}

/// How far the update download is, for the banner's liquid bar: get-kafka.ps1's own progress file for its
/// download screen (`<kit dir>\ui\progress.json`), read-only (`kafka_app_core::kit_progress`). None until a
/// download has written one. The page asks only while a download it started runs and the window can be seen.
#[tauri::command(async)]
fn update_progress() -> Option<kit_progress::KitProgress> {
    let path = kit_progress::progress_file(
        std::env::var_os("KAFKA_KIT_DIR").as_deref(),
        std::env::var_os("LOCALAPPDATA").as_deref(),
    )?;
    kit_progress::read_progress(&path)
}

#[cfg(windows)]
mod sys {
    use std::path::PathBuf;

    use kafka_app_core::update::{self, Channel};
    use kafka_app_core::win::settings;

    pub fn channel() -> Channel {
        settings::update_channel()
    }

    pub fn set_channel(channel: Channel) -> std::io::Result<()> {
        settings::set_update_channel(channel)
    }

    /// `InstallerEngine` says `rust`.
    pub fn rust_installer() -> bool {
        settings::installer_engine() == kafka_app_core::install::options::Engine::Rust
    }

    pub fn run_rust_update(channel: Channel) -> std::io::Result<()> {
        kafka_app_core::win::install::fetch::run_update(channel)
    }

    /// Windows PowerShell by its full path (never whatever `powershell.exe` the PATH finds first), in a
    /// console window of its own.
    pub fn run_update(channel: Channel) -> std::io::Result<()> {
        let windows = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let powershell = windows.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        std::process::Command::new(powershell)
            .args(update::update_args(channel))
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
            .map(drop)
    }
}

/// Off Windows (where the shell is only built, never run): alpha, nothing saved, nothing run.
#[cfg(not(windows))]
mod sys {
    use kafka_app_core::update::Channel;

    pub fn channel() -> Channel {
        Channel::Alpha
    }

    pub fn set_channel(_: Channel) -> std::io::Result<()> {
        Ok(())
    }

    pub fn rust_installer() -> bool {
        false
    }

    pub fn run_rust_update(_: Channel) -> std::io::Result<()> {
        Err(std::io::Error::other("updates run on Windows"))
    }

    pub fn run_update(_: Channel) -> std::io::Result<()> {
        Err(std::io::Error::other("updates run on Windows"))
    }
}

/// Windows CI's hook (as `KAFKA_UI_RELEASES` is for the WPF app): `KAFKA_APP_TEST_RELEASES` names a JSON file
/// that stands in for GitHub's answer. Only in a build with the `test-hooks` feature.
#[cfg(feature = "test-hooks")]
mod test_hooks {
    use serde_json::Value;

    pub fn releases() -> Option<Result<Value, String>> {
        let path = std::env::var_os("KAFKA_APP_TEST_RELEASES")?;
        Some(
            std::fs::read(&path)
                .map_err(|e| e.to_string())
                .and_then(|raw| kafka_app_core::update::read_releases(200, &raw)),
        )
    }
}

#[cfg(not(feature = "test-hooks"))]
mod test_hooks {
    use serde_json::Value;

    pub fn releases() -> Option<Result<Value, String>> {
        None
    }
}

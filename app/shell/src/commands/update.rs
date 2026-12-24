//! The update check, the update channel and Download update (C6): `Start-UpdateCheck`, `Complete-UpdateCheck`,
//! `Set-UpdateChannel` and the `UpdateNowBtn` handler of `install/helper-ui.ps1` (lines 4760-4932). The
//! banner's words come from `kafka_app_core::update`; the page (`js/update.js`) decides when to check: at start,
//! every 30 minutes while the window can be seen, on the top bar's button, on the tray menu's Check for updates
//! (`app://check-updates`), and when the channel changes. Not the Tauri updater plugin (plan decision 10).

use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

/// The channel the last check's update is on. After an install that stopped part way that may not be the chosen one, and
/// get-kafka.ps1 is told the channel (the exe's own updater chooses as the check did).
static OFFERED: Mutex<Option<Channel>> = Mutex::new(None);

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
    /// The update that runs now without a window of its own: a page made again shows it at once.
    updating: Option<Started>,
    /// Why the last one stopped, when it did while no page was there to say so.
    stopped: Option<String>,
}

/// An update that has started.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Started {
    /// It runs in a window of its own (get-kafka.ps1), which says how it goes. Else only the banner does.
    window: bool,
    /// When (milliseconds since 1970): what was written about an update before that is an earlier one's.
    since_ms: u64,
}

/// The exe's own update (`InstallerEngine` `rust`), as this app started it.
struct Updater {
    /// The one that runs now: one at a time, whatever the page thinks (a page made again has forgotten it).
    running: Option<Started>,
    /// Why the last one stopped. The updater writes that too, but not when it never started (No in the Windows
    /// prompt) or was ended.
    stopped: Option<kit_progress::KitProgress>,
    /// A page has read that.
    told: bool,
}

static UPDATER: Mutex<Updater> = Mutex::new(Updater {
    running: None,
    stopped: None,
    told: false,
});

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn info(channel: Channel) -> UpdateInfo {
    let mut updater = lock(&UPDATER);
    let stopped = (!updater.told).then(|| updater.stopped.clone()).flatten();
    updater.told = true;
    UpdateInfo {
        channel,
        checking: update::checking_banner(channel),
        tooltip: update::idle_tooltip(channel),
        check_every_ms: update::CHECK_EVERY.as_millis() as u64,
        updating: updater.running,
        stopped: stopped.map(|s| s.error.unwrap_or_default()),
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
/// banner says. `manual`: asked for by hand. `dismissed`: the offer whose banner the player closed.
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
        let installed = version::installed_kit(&install_dir, &paths::local_appdata());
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
                view.on.as_str()
            ));
        }
        if !view.failed {
            *lock(&OFFERED) = view.available.is_some().then_some(view.on);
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

/// Download update. With `InstallerEngine` `rust` (R3) this app starts the installed exe as administrator with
/// `--update` (Windows asks, at the click): that downloads and checks the kit in a folder only administrators can
/// change, then starts the kit's own installer. No PowerShell, and no window until the installer's. Otherwise (the
/// default until the owner's live check) Windows PowerShell runs get-kafka.ps1 in its own window (the channel and
/// `KAFKA_KIT_PAUSE` set), as the WPF app's button does. Either installer closes this app before it replaces the files.
#[tauri::command(async)]
fn download_update() -> Result<Started, String> {
    let channel = sys::channel();
    if sys::rust_installer() {
        let by_itself = sys::can_update_itself();
        let mut updater = lock(&UPDATER);
        if let Some(running) = updater.running {
            return Ok(running); // the page follows the one that runs
        }
        if by_itself {
            host::log(&format!(
                "download update: the Rust installer on the {} channel",
                channel.as_str()
            ));
            let started = Started {
                window: false,
                since_ms: now_ms(),
            };
            updater.running = Some(started);
            updater.stopped = None;
            std::thread::spawn(move || {
                let result = sys::run_rust_update(channel);
                let mut updater = lock(&UPDATER);
                updater.running = None;
                if let Err(e) = result {
                    host::log(&format!("download update stopped: {e}"));
                    updater.stopped = Some(kit_progress::KitProgress::stopped(&e.to_string(), now_ms()));
                    updater.told = false;
                }
            });
            return Ok(started);
        }
        // get-kafka.ps1 reads InstallerEngine too: the kit's own exe still installs, started from its window
        host::log(
            "download update: this exe is not the installed one, or other programs could change its folder: get-kafka.ps1 gets the kit",
        );
    }
    let channel = lock(&OFFERED).unwrap_or(channel);
    host::log(&format!(
        "download update: get-kafka.ps1 on the {} channel",
        channel.as_str()
    ));
    let since_ms = now_ms();
    sys::run_update(channel).map_err(|e| format!("the update did not start: {e}"))?;
    Ok(Started { window: true, since_ms })
}

/// How far the update download is, for the banner's liquid bar: the progress file of what downloads, read-only
/// (`kafka_app_core::kit_progress`): get-kafka.ps1's own for its download screen (`<kit dir>\ui\progress.json`) or
/// the exe's updater's, whichever was written last. None until a download has written one. The page asks only while
/// an update runs and the window can be seen.
#[tauri::command(async)]
fn update_progress() -> Option<kit_progress::KitProgress> {
    let script = kit_progress::progress_file(
        std::env::var_os("KAFKA_KIT_DIR").as_deref(),
        std::env::var_os("LOCALAPPDATA").as_deref(),
    );
    let stopped = {
        let mut updater = lock(&UPDATER);
        updater.told |= updater.stopped.is_some();
        updater.stopped.clone()
    };
    kit_progress::newest(
        [script, sys::updater_progress_file()]
            .into_iter()
            .map(|file| kit_progress::read_progress(&file?))
            .chain([stopped]),
    )
}

#[cfg(windows)]
mod sys {
    use std::path::PathBuf;

    use kafka_app_core::update::{self, Channel};
    use kafka_app_core::win::install::fetch;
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

    /// This exe is the installed one and only administrators can change it and what lies round it: it may be started
    /// as administrator to update itself.
    pub fn can_update_itself() -> bool {
        fetch::updater().is_some()
    }

    /// Runs the exe's own update until its installer has started, or says why it stopped.
    pub fn run_rust_update(channel: Channel) -> std::io::Result<()> {
        fetch::start(channel)
    }

    pub fn updater_progress_file() -> Option<PathBuf> {
        Some(fetch::progress_file())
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

    pub fn can_update_itself() -> bool {
        false
    }

    pub fn run_rust_update(_: Channel) -> std::io::Result<()> {
        Err(std::io::Error::other("updates run on Windows"))
    }

    pub fn updater_progress_file() -> Option<std::path::PathBuf> {
        None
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

//! The update check, the update channel and Download update (C6): `Start-UpdateCheck`, `Complete-UpdateCheck`,
//! `Set-UpdateChannel` and the `UpdateNowBtn` handler of `install/helper-ui.ps1` (lines 4760-4932; that one opens a
//! console window for the script, this app runs it without one). The
//! banner's words come from `kafka_app_core::update`; the page (`js/update.js`) decides when to check: at start,
//! every 30 minutes while the window can be seen, on the top bar's button, on the tray menu's Check for updates
//! (`app://check-updates`), and when the channel changes. Not the Tauri updater plugin (plan decision 10).

use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kafka_app_core::update::{self, Banner, Channel, ScriptEnd, UpdateView};
use kafka_app_core::{kit_progress, paths, version};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Runtime, State};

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
    /// get-kafka.ps1 runs it, and its download window says how it goes too. Else only the banner does.
    window: bool,
    /// When (milliseconds since 1970): what was written about an update before that is an earlier one's.
    since_ms: u64,
    /// A quick retry can start inside the file timestamp's rounding interval. Its predecessor's last message
    /// cannot tell this download to finish, nor keep Quit from stopping it.
    #[serde(skip)]
    previous_ms: Option<u64>,
}

impl Started {
    fn begin(window: bool) -> Self {
        let previous_ms = progress_from(window).map(|p| p.updated_ms);
        Self {
            window,
            since_ms: now_ms(),
            previous_ms,
        }
    }

    fn progress(self) -> Option<kit_progress::KitProgress> {
        progress_from(self.window)
            .filter(|p| Some(p.updated_ms) != self.previous_ms && p.updated_ms >= self.since_ms.saturating_sub(2000))
    }
}

/// The update this app started: the exe's own (`InstallerEngine` `rust`), or get-kafka.ps1 without a window.
struct Updater {
    /// The one that runs now: one at a time, whatever the page thinks (a page made again has forgotten it).
    running: Option<Started>,
    /// The process of the get-kafka.ps1 that runs now.
    script: Option<u32>,
    /// How the last one ended without installing: why it stopped, or that the newest is installed. The updater writes
    /// that too, but not when it never started (No in the Windows prompt) or was ended; get-kafka.ps1 writes it where
    /// nobody sees it.
    stopped: Option<kit_progress::KitProgress>,
    /// A page has read that.
    told: bool,
}

static UPDATER: Mutex<Updater> = Mutex::new(Updater {
    running: None,
    script: None,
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
    // (that the newest is installed is no news for a page made later: its own check says so)
    let stopped = (!updater.told)
        .then(|| updater.stopped.clone())
        .flatten()
        .filter(|end| end.failed);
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

/// Only the native install carries this manifest beside the app. Old settings, or a Python left from an
/// earlier kit, do not choose its updater. The check for safe elevation is still `fetch::updater`.
fn native_install(dir: &std::path::Path) -> bool {
    dir.join("native-files.sha256").is_file()
        && dir.join(kafka_app_core::install::names::APP_EXE).is_file()
        && matches!(dir.join("server/kafka_server.py").try_exists(), Ok(false))
}

/// Download update. For native kits and with `InstallerEngine` `rust` (R3) this app starts the installed exe as administrator with
/// `--update` (Windows asks, at the click): that downloads and checks the kit in a folder only administrators can
/// change, then starts the kit's own installer. No PowerShell, and no window until the installer's. Otherwise (the
/// default until the owner's live check) Windows PowerShell runs get-kafka.ps1 (the channel and `KAFKA_KIT_PAUSE` set),
/// without a window of its own: the player sees its download window, then the installer's, and this app's banner, which
/// also says why it stopped when it did (`ended`). Either installer closes this app before it replaces the files.
#[tauri::command(async)]
fn download_update<R: Runtime>(app: AppHandle<R>, host: State<'_, HostState>) -> Result<Started, String> {
    let channel = sys::channel();
    let rust = native_install(&host.install_dir) || sys::rust_installer();
    let by_itself = rust && sys::can_update_itself();
    let mut updater = lock(&UPDATER);
    if let Some(running) = updater.running {
        return Ok(running); // the page follows the one that runs
    }
    if by_itself {
        host::log(&format!(
            "download update: the Rust installer on the {} channel",
            channel.as_str()
        ));
        let started = Started::begin(false);
        updater.running = Some(started);
        updater.stopped = None;
        std::thread::spawn(move || {
            // (once its installer has started there is nothing to say: that one closes this app)
            let end = match sys::run_rust_update(channel) {
                Ok(()) => ScriptEnd::Installed,
                Err(e) => ScriptEnd::Stopped(e.to_string()),
            };
            ended(&app, end);
        });
        return Ok(started);
    }
    if rust {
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
    let started = Started::begin(true);
    let mut script = sys::run_update(channel).map_err(|e| format!("the update did not start: {e}"))?;
    updater.running = Some(started);
    updater.script = script.id();
    updater.stopped = None;
    std::thread::spawn(move || {
        let progress = || started.progress();
        let (log_end, closed) = script.ended(progress);
        let end = if closed {
            ScriptEnd::Stopped(update::SCRIPT_CLOSED.into())
        } else {
            update::script_end(&log_end, progress().as_ref())
        };
        ended(&app, end);
        // (held until here: its process id was its own for as long as a quit could have ended it by that id)
        drop(script);
    });
    Ok(started)
}

/// The update this app started has ended while the app is still here. `end`: how. The page hears an end without an
/// install from here, once, after the process has gone (`update_progress`). A window that is out of sight cannot say a
/// stop: the tray does, and the banner has the reason when the player opens the app (nothing takes the foreground for
/// it). What the player did themselves, and that nothing newer exists, calls nobody.
fn ended<R: Runtime>(app: &AppHandle<R>, end: ScriptEnd) {
    let call = {
        let mut updater = lock(&UPDATER);
        updater.script = None;
        // (a quit has ended it, and says nothing more)
        if updater.running.take().is_none() {
            return;
        }
        let (kept, call) = match &end {
            ScriptEnd::Installed => return,
            ScriptEnd::Current => (kit_progress::KitProgress::current(now_ms()), false),
            ScriptEnd::Cancelled(why) => (kit_progress::KitProgress::stopped(why, now_ms()), false),
            ScriptEnd::Stopped(why) => (kit_progress::KitProgress::stopped(why, now_ms()), true),
        };
        host::log(&format!("download update ended without an install: {end:?}"));
        updater.stopped = Some(kept);
        updater.told = false;
        call
    };
    if call && host::visibility(app) != "shown" {
        let (title, text) = update::STOPPED_BALLOON;
        crate::tray::balloon(app, title, text);
    }
}

/// Quit: a get-kafka.ps1 this app runs without a window ends with the app, and with it what it started (the download).
/// Nobody could see it or stop it after that, and Windows would ask to allow an installer out of nowhere. What it has
/// is kept for the next try. Not once the kit is ready: from there the installer has it, which outlives this app as it
/// does when it closes it.
pub fn stop_for_quit() {
    // (the lock is kept to the end: the thread that waits for the script lets go of its process only under it, so the
    // id is the script's own until then)
    let mut updater = lock(&UPDATER);
    let (Some(run), Some(pid)) = (updater.running, updater.script) else {
        return;
    };
    if run.progress().is_some_and(|p| p.done) {
        return;
    }
    updater.running = None;
    updater.script = None;
    host::log("quit: ending the update that was downloading (what it has is kept for the next try)");
    sys::end_script(pid);
}

/// One updater's own progress file. A file left by the other updater has no say during this run.
fn progress_from(window: bool) -> Option<kit_progress::KitProgress> {
    let file = if window {
        kit_progress::progress_file(
            std::env::var_os("KAFKA_KIT_DIR").as_deref(),
            std::env::var_os("LOCALAPPDATA").as_deref(),
        )
    } else {
        sys::updater_progress_file()
    }?;
    kit_progress::read_progress(&file)
}

/// How far the update download is, for the banner's liquid bar: the progress file of what downloads, read-only
/// (`kafka_app_core::kit_progress`): get-kafka.ps1's own for its download screen (`<kit dir>\ui\progress.json`) or
/// the exe's updater's. With no run in this app a new page picks up the newest file. A get-kafka.ps1 that runs
/// without having written any (its download window did not open) is at work all the same. So is one whose file says an
/// end already: the script is gone a moment later, and then the end comes from here with its reason (`ended`), once.
/// The page asks only while an update runs and the window can be seen.
#[tauri::command(async)]
fn update_progress() -> Option<kit_progress::KitProgress> {
    let (stopped, running) = {
        let mut updater = lock(&UPDATER);
        updater.told |= updater.stopped.is_some();
        (updater.stopped.clone(), updater.running)
    };
    let Some(run) = running else {
        return stopped.or_else(|| kit_progress::newest([progress_from(true), progress_from(false)]));
    };
    let written = run.progress();
    if run.window && written.as_ref().is_none_or(|p| p.is_over()) {
        Some(kit_progress::KitProgress::at_work(now_ms()))
    } else {
        written
    }
}

#[cfg(windows)]
mod sys {
    use std::path::PathBuf;

    use std::time::Duration;

    use kafka_app_core::kit_progress::KitProgress;
    use kafka_app_core::paths;
    use kafka_app_core::update::{self, Channel};
    use kafka_app_core::win::install::{fetch, sys as install_sys};
    use kafka_app_core::win::{process, settings};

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

    /// A get-kafka.ps1 that runs without a window.
    pub struct Script {
        child: std::process::Child,
        /// What it writes goes to the log (else nowhere: the log could not be made).
        logged: bool,
    }

    /// Windows PowerShell by its full path (never whatever `powershell.exe` the PATH finds first), with no console
    /// window: what the player sees of an update is its download window, the installer's, and this app. What it writes
    /// goes to a file in the app's data folder (`update::UPDATE_CONSOLE_LOG`, a new one for each run), and nobody is
    /// there for its questions: each gets an end of input, which get-kafka.ps1 takes as "go on" or "no". The update
    /// does not depend on that file: when it cannot be made (a viewer holds it), the script runs without one.
    pub fn run_update(channel: Channel) -> std::io::Result<Script> {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        let system = install_sys::system32("");
        let powershell = system.join(r"WindowsPowerShell\v1.0\powershell.exe");
        let log = || -> std::io::Result<(std::fs::File, std::fs::File)> {
            let log = console_log();
            if let Some(dir) = log.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let log = std::fs::File::create(log)?;
            Ok((log.try_clone()?, log))
        };
        let (out, err, logged) = match log() {
            Ok((out, err)) => (Stdio::from(out), Stdio::from(err), true),
            Err(e) => {
                crate::host::log(&format!(
                    "download update: {} could not be made ({e}): the update runs without it",
                    update::UPDATE_CONSOLE_LOG
                ));
                (Stdio::null(), Stdio::null(), false)
            }
        };
        Command::new(powershell)
            .current_dir(system)
            .args(test_command().unwrap_or_else(|| update::update_args(channel).into()))
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .creation_flags(kafka_app_core::win::CREATE_NO_WINDOW)
            .spawn()
            .map(|child| Script { child, logged })
    }

    fn console_log() -> PathBuf {
        paths::data_dir().join(update::UPDATE_CONSOLE_LOG)
    }

    /// How often the script is looked at while it runs.
    const LOOK: Duration = Duration::from_secs(1);
    /// How many looks find its download window, once its progress file says it has one.
    const FINDS: u32 = 15;

    impl Script {
        pub fn id(&self) -> Option<u32> {
            Some(self.child.id())
        }

        /// Waits until it has ended: the end of what it wrote, and whether it was ended here because the player
        /// closed its download window. `progress`: its own progress file, read now.
        pub fn ended(&mut self, progress: impl Fn() -> Option<KitProgress>) -> (String, bool) {
            let closed = self.wait(progress);
            (self.log_end(), closed)
        }

        /// The download window is all the player sees of the script, and closing it is how they stop it (as closing
        /// its console was). The window also closes by itself, when the progress file says the kit is ready or the
        /// script is over: so the script is ended only when the file says it is still at work and the window ended
        /// the way a closed one does, with 0. One that failed, or that this user may not ask about, ends nothing.
        fn wait(&mut self, progress: impl Fn() -> Option<KitProgress>) -> bool {
            let me = self.child.id();
            let mut window: Option<process::Held> = None;
            let mut finds = FINDS;
            loop {
                if !matches!(self.child.try_wait(), Ok(None)) {
                    return false;
                }
                let file = progress();
                let at_work = file
                    .as_ref()
                    .is_some_and(|p| !(p.closed || p.done || p.failed || p.current));
                if !at_work {
                    // (a later run for the full kit opens another window)
                    if file.is_some() {
                        window = None;
                        finds = FINDS;
                    }
                } else if let Some(held) = &window {
                    match held.exit_code() {
                        Some(0) => {
                            process::end_tree(me);
                            let _ = self.child.wait();
                            return true;
                        }
                        Some(_) => {
                            window = None;
                            finds = 0;
                        }
                        None => {}
                    }
                } else if finds > 0 {
                    finds -= 1;
                    window = download_window(me);
                }
                std::thread::sleep(LOOK);
            }
        }

        fn log_end(&self) -> String {
            use std::io::{Read, Seek, SeekFrom};
            if !self.logged {
                return String::new();
            }
            let read = || -> std::io::Result<Vec<u8>> {
                let mut file = std::fs::File::open(console_log())?;
                let from = file.metadata()?.len().saturating_sub(update::CONSOLE_LOG_END);
                file.seek(SeekFrom::Start(from))?;
                let mut bytes = Vec::new();
                file.take(update::CONSOLE_LOG_END).read_to_end(&mut bytes)?;
                Ok(bytes)
            };
            // (a console program writes in the console's code page, not in UTF-8)
            install_sys::from_code_page(&read().unwrap_or_default(), install_sys::OEM)
        }
    }

    /// The download window of the script that runs as process `owner`, held open so that how it ends can be asked.
    fn download_window(owner: u32) -> Option<process::Held> {
        process::list()
            .into_iter()
            .filter(|p| p.parent == owner && p.name.eq_ignore_ascii_case("powershell.exe"))
            .find_map(|p| {
                let held = process::hold(p.pid)?;
                update::is_download_window(&held.command_line()?, owner).then_some(held)
            })
    }

    /// Ends the script and what it started.
    pub fn end_script(pid: u32) {
        process::end_tree(pid);
    }

    /// Test builds only: `KAFKA_APP_TEST_UPDATE_COMMAND` is the PowerShell command that stands in for get-kafka.ps1
    /// (which would download the real kit).
    #[cfg(feature = "test-hooks")]
    fn test_command() -> Option<Vec<String>> {
        let command = std::env::var("KAFKA_APP_TEST_UPDATE_COMMAND").ok()?;
        let mut args: Vec<String> = update::update_args(Channel::Alpha).into();
        args.pop();
        args.push(command);
        Some(args)
    }

    #[cfg(not(feature = "test-hooks"))]
    fn test_command() -> Option<Vec<String>> {
        None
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

    pub struct Script;

    impl Script {
        pub fn id(&self) -> Option<u32> {
            None
        }

        pub fn ended(&mut self, _: impl Fn() -> Option<kafka_app_core::kit_progress::KitProgress>) -> (String, bool) {
            (String::new(), false)
        }
    }

    pub fn end_script(_: u32) {}

    pub fn run_update(_: Channel) -> std::io::Result<Script> {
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

#[cfg(test)]
mod tests {
    use super::native_install;
    use std::fs;

    #[test]
    fn only_the_native_install_can_ignore_the_saved_installer() {
        let dir = std::env::temp_dir().join(format!("koaxia-update-{}-{}", std::process::id(), super::now_ms()));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("native-files.sha256"), "test").unwrap();
        assert!(!native_install(&dir));
        fs::write(dir.join(kafka_app_core::install::names::APP_EXE), "test").unwrap();
        fs::write(dir.join("pythonw.exe"), "left from an Alpha").unwrap();
        assert!(native_install(&dir));
        fs::create_dir(dir.join("server")).unwrap();
        fs::write(dir.join("server/kafka_server.py"), "test").unwrap();
        assert!(!native_install(&dir));
        fs::remove_file(dir.join("native-files.sha256")).unwrap();
        fs::remove_file(dir.join("server/kafka_server.py")).unwrap();
        assert!(!native_install(&dir));
        fs::remove_dir_all(dir).unwrap();
    }
}

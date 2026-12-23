//! The app's Download update with `InstallerEngine` `rust`: get-kafka.ps1 steps 1 to 7 without PowerShell, in two
//! halves.
//!
//! - [`start`], in the app, as the player: starts the installed exe again as administrator with `--update` (Windows
//!   asks once, at the click) and waits for it. It hands over nothing but the channel and its own process id.
//! - [`main`], that second process: downloads the newest kit into `%ProgramData%\KafkaTTS\update`, which only
//!   administrators can change, checks it against its SHA-256 and unpacks it there, then starts that kit's own
//!   installer and ends (the installer replaces the exe it ran from).
//!
//! So what was checked is what runs: a program the player runs can neither swap a file between the check and the
//! install (it could while the kit was unpacked in `%LOCALAPPDATA%\KafkaKit`, finding H5 of the R3 security review) nor
//! say what is downloaded. What is trusted is the exe in the install folder, Windows' own `curl.exe` and `tar.exe`,
//! and GitHub over HTTPS, reached directly: never through the player's proxy settings, which a program of theirs could
//! point at itself.
//!
//! Progress goes to `ui\progress.json` in that folder, the same few fields get-kafka.ps1 writes, for the banner's bar
//! (`kit_progress`).

use std::io::{self, Read as _};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use super::{console, procs, python, run, sys};
use crate::install::fetch::{self, Asset, HashSource, Hashes, Plan, Unpacked};
use crate::install::names::{APP_EXE, PIPER_VOICE, SETTINGS_KEY, UPDATE_DIR, UPDATE_LOG};
use crate::install::options::{
    self, EXIT_BUSY, EXIT_CANCELLED, EXIT_FAILED, EXIT_FULL_KIT, EXIT_NO_FOLDER, EXIT_OK, UpdateOptions,
};
use crate::install::{folder, rules};
use crate::update::Channel;
use crate::win::job::Job;
use crate::win::{CREATE_NO_WINDOW, OwnedHandle};

/// `%ProgramData%\KafkaTTS\update`.
fn root() -> PathBuf {
    PathBuf::from(sys::program_data()).join(UPDATE_DIR)
}

/// Where the updater writes how far it is (everyone may read it).
pub fn progress_file() -> PathBuf {
    root().join("ui").join("progress.json")
}

// ---- In the app, as the player ---------------------------------------------------------------------------

/// The exe the app may start as administrator: the installed one, when that is this one and only administrators can
/// change it and what lies round it. `None`: this is a copy somewhere else, or an install users can change; the
/// one-line installer does the update then.
pub fn updater() -> Option<PathBuf> {
    let dir = crate::win::settings::read_string(sys::HKLM, SETTINGS_KEY, "InstallDir")?;
    let exe = Path::new(&dir).join(APP_EXE);
    let me = std::env::current_exe().ok()?;
    (folder::same_dir(&exe.display().to_string(), &me.display().to_string())
        && sys::only_admins_change(&exe)
        && sys::only_admins_change(Path::new(&dir))
        && sys::no_link_on_way(&exe)
        && sys::open_parent(&dir).is_none()
        && ["curl.exe", "tar.exe"].iter().all(|x| sys::system32(x).is_file()))
    .then_some(exe)
}

/// Starts the update and waits until its installer has started (which then closes this app). An error says why it
/// stopped, for the banner.
pub fn start(channel: Channel) -> io::Result<()> {
    let exe = updater().ok_or_else(|| io::Error::other("this copy of Koaxia TTS is not the installed one"))?;
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let params = options::update_params(channel, std::process::id());
    match wait_for(&run_elevated(&exe, &params)?)? {
        EXIT_OK => Ok(()),
        EXIT_BUSY => Err(io::Error::other("another update is already downloading on this PC")),
        EXIT_CANCELLED => Err(io::Error::other("the update was stopped")),
        EXIT_NO_FOLDER => Err(python::no_safe_folder()),
        code => {
            // The updater wrote why; if it could not even do that, its exit code is all there is
            let why = crate::kit_progress::read_progress(&progress_file())
                .filter(|p| p.failed && p.updated_ms >= since)
                .and_then(|p| p.error);
            Err(io::Error::other(why.unwrap_or_else(|| {
                format!("the updater ended without saying why (code {code})")
            })))
        }
    }
}

/// Starts a program as administrator (Windows asks to allow changes).
fn run_elevated(exe: &Path, params: &str) -> io::Result<OwnedHandle> {
    use windows::Win32::Foundation::ERROR_CANCELLED;
    use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HRESULT, HSTRING, PCWSTR, w};
    let _com = super::com::Com::init();
    let file = HSTRING::from(exe.as_os_str());
    let p = HSTRING::from(params);
    let dir = HSTRING::from(sys::system32("").as_os_str()); // never the install folder, which the installer may move
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(p.as_ptr()),
        lpDirectory: PCWSTR(dir.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call; the process handle it returns is owned below.
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| {
        io::Error::other(if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
            "Windows was not given a Yes, so nothing was changed".to_string()
        } else {
            format!("Windows could not start the update as administrator ({})", e.message())
        })
    })?;
    OwnedHandle::new(info.hProcess.0).ok_or_else(|| io::Error::other("Windows did not say what it started"))
}

/// Waits for a process to end; its exit code.
fn wait_for(process: &OwnedHandle) -> io::Result<i32> {
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    // SAFETY: an open process handle with SYNCHRONIZE and query rights (ShellExecuteExW's).
    unsafe {
        if WaitForSingleObject(process.raw(), INFINITE) != WAIT_OBJECT_0 {
            return Err(io::Error::last_os_error());
        }
        let mut code = 0u32;
        if GetExitCodeProcess(process.raw(), &mut code) == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(code.cast_signed())
    }
}

// ---- The updater, as administrator ----------------------------------------------------------------------

/// `--update`. It has no window: how far it is and why it stopped are in the progress file (the app's banner) and in
/// `update.log` beside it.
pub fn main(o: &UpdateOptions) -> i32 {
    procs::may_end_any_program(); // the app can be another account's (an administrator's password at the prompt)
    let root = root();
    // Nothing may be downloaded into any other folder
    if !run::is_admin() || !sys::admin_data_folder(&python::kit_data()) || !sys::admin_data_folder(&root) {
        return EXIT_NO_FOLDER;
    }
    let Some(_lock) = lock(&root) else {
        return EXIT_BUSY;
    };
    console::start_log_at(&root.join(UPDATE_LOG));
    match update(&root, o.channel, &Stop::with(o.owner)) {
        Ok(()) => EXIT_OK,
        Err(e) if e.kind() == io::ErrorKind::Interrupted => {
            console::line("stopped: the app was closed");
            hud(&root, &json!({ "close": true }));
            EXIT_CANCELLED
        }
        Err(e) => {
            console::warn(&format!("stopped: {e}"));
            hud(&root, &json!({ "stage": 2, "error": e.to_string() }));
            EXIT_FAILED
        }
    }
}

/// One updater at a time on this PC: the file is open for this process alone until it ends.
fn lock(root: &Path) -> Option<std::fs::File> {
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(root.join("lock"))
        .ok()
}

/// When to stop: the app that asked has closed.
enum Stop {
    Never,
    /// It had closed already.
    Now,
    With(OwnedHandle),
}

impl Stop {
    fn with(owner: Option<u32>) -> Stop {
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
        let Some(pid) = owner else { return Stop::Never };
        // SAFETY: opening a process by id to wait on it; the handle is owned.
        match OwnedHandle::new(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) }) {
            Some(app) => Stop::With(app),
            None => Stop::Now,
        }
    }

    fn check(&self) -> io::Result<()> {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        let gone = match self {
            Stop::Never => false,
            Stop::Now => true,
            // SAFETY: an open process handle with SYNCHRONIZE; a wait of 0 only asks.
            Stop::With(app) => unsafe { WaitForSingleObject(app.raw(), 0) == WAIT_OBJECT_0 },
        };
        if gone {
            Err(io::Error::new(io::ErrorKind::Interrupted, "the app was closed"))
        } else {
            Ok(())
        }
    }
}

/// The fast update did not do for this PC: the banner says why the download is a long one.
static FULL_AFTER_ALL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Writes the progress the banner's bar reads (`Set-DownloadHud`).
fn hud(root: &Path, data: &Value) {
    let dir = root.join("ui");
    let mut data = data.clone();
    if FULL_AFTER_ALL.load(std::sync::atomic::Ordering::Relaxed) {
        data["full"] = true.into();
    }
    let _ = std::fs::create_dir_all(&dir);
    let tmp = dir.join("progress.json.tmp");
    if std::fs::write(&tmp, data.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, dir.join("progress.json"));
    }
}

/// Runs a program without a window and in the clean environment, until it ends or the app has closed; its exit code and
/// what it printed.
fn run_quietly(exe: &Path, args: &[&str], stop: &Stop) -> io::Result<(i32, String)> {
    let job = Job::kill_on_close()?;
    let mut cmd = python::hardened(exe);
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::null());
    let (mut child, _) = job.spawn(&mut cmd, CREATE_NO_WINDOW)?;
    let out = child.stdout.take();
    // Read while it runs: a full pipe would stop it
    std::thread::scope(|s| {
        let said = s.spawn(move || {
            let mut said = Vec::new();
            if let Some(mut out) = out {
                let _ = out.read_to_end(&mut said);
            }
            String::from_utf8_lossy(&said).into_owned()
        });
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok((status.code().unwrap_or(-1), said.join().unwrap_or_default()));
            }
            if let Err(e) = stop.check() {
                let _ = job.terminate();
                let _ = child.wait();
                return Err(e);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    })
}

/// Waits, unless the app closes.
fn pause(time: Duration, stop: &Stop) -> io::Result<()> {
    let until = Instant::now() + time;
    while Instant::now() < until {
        stop.check()?;
        std::thread::sleep(Duration::from_millis(200));
    }
    stop.check()
}

/// What curl made of a request: the last HTTP status (0: no answer), its exit code, and its own words for an error.
struct Got {
    status: u16,
    code: i32,
    words: String,
}

/// Windows' own `curl.exe` into `to`: `-q` first (no curlrc of anyone's), https only (redirects too).
fn curl(url: &str, to: &Path, more: &[&str], stop: &Stop) -> io::Result<Got> {
    let to = to.display().to_string();
    let proto = Source::get().proto();
    let mut args = vec!["-q", "--proto", proto, "--proto-redir", proto, "-L", "--fail", "-sS"];
    args.extend(["--connect-timeout", "30", "-H", "User-Agent: kafka-kit-installer"]);
    args.extend_from_slice(more);
    args.extend(["-w", "%{http_code} %{errormsg}", "-o", &to, url]);
    let (code, said) = run_quietly(&sys::system32("curl.exe"), &args, stop)?;
    let (status, words) = said.trim().split_once(' ').unwrap_or((said.trim(), ""));
    Ok(Got {
        status: status.parse().unwrap_or(0),
        code,
        words: words.trim().to_string(),
    })
}

/// A small text from GitHub (the releases list, a checksum), or in words why not.
fn get_text(url: &str, root: &Path, stop: &Stop) -> io::Result<String> {
    let file = root.join("answer.tmp");
    let _ = std::fs::remove_file(&file);
    let max = crate::update::MAX_RELEASES_BYTES.to_string();
    let limits = ["--retry", "3", "--max-time", "120", "--max-filesize", &max];
    let got = curl(url, &file, &limits, stop)?;
    if let Some(why) = fetch::refusal(got.status) {
        console::line(&format!("{url}: HTTP {}, curl {} {}", got.status, got.code, got.words));
        return Err(io::Error::other(why));
    }
    if got.code != 0 {
        return Err(io::Error::other(format!(
            "could not read {url} (curl {}: {})",
            got.code, got.words
        )));
    }
    let text = std::fs::read_to_string(&file)?;
    let _ = std::fs::remove_file(&file);
    Ok(text)
}

/// Where a download stands in the whole update, for the bar.
struct Progress<'a> {
    root: &'a Path,
    done: u64,
    total: u64,
}

fn length(file: &Path) -> u64 {
    std::fs::metadata(file).map_or(0, |m| m.len())
}

/// `<file>.partial`: what of it has come down so far.
fn partial_of(file: &Path) -> PathBuf {
    PathBuf::from(format!("{}.partial", file.display()))
}

/// How often in a row a download may stop without having got any further, and the pause after a stop: two minutes at
/// least, for a router that starts again in the middle of 7 GB.
const TRIES: u32 = 24;
const PAUSE: Duration = Duration::from_secs(5);

/// Downloads `asset` into `file`, carrying on from a `.partial` left by a stop, and checks its SHA-256. A file from
/// an earlier try is used only once its SHA-256 has been checked again.
fn download(asset: &Asset, file: &Path, sha: &str, at: &Progress<'_>, stop: &Stop) -> io::Result<()> {
    let want = sha.to_ascii_uppercase();
    // Checking 2 GB takes a while: the bar stands where this file is all there
    let checking = || {
        hud(
            at.root,
            &json!({ "stage": 2, "doneBytes": at.done + asset.size, "totalBytes": at.total }),
        )
    };
    if file.is_file() {
        checking();
        if length(file) == asset.size && run::file_sha256(file)? == want {
            console::line(&format!("{} is here already", asset.name));
            return Ok(());
        }
        std::fs::remove_file(file)?;
    }
    let partial = partial_of(file);
    for attempt in 1..=2 {
        fill(asset, &partial, at, stop)?;
        checking();
        if run::file_sha256(&partial)? == want {
            std::fs::rename(&partial, file)?;
            console::line(&format!("{}: downloaded and checked", asset.name));
            return Ok(());
        }
        std::fs::remove_file(&partial)?;
        console::warn(&format!("{} came down damaged (try {attempt})", asset.name));
    }
    Err(io::Error::other(format!(
        "{} came down damaged twice (its SHA-256 does not match): try again later",
        asset.name
    )))
}

/// Downloads until `partial` has all of `asset`'s bytes. Each try is a curl of its own that carries on (`-C -`) from the
/// end of the file. Never curl's `--retry` here: it first throws away what its own run had downloaded.
fn fill(asset: &Asset, partial: &Path, at: &Progress<'_>, stop: &Stop) -> io::Result<()> {
    let told = |retry: bool| {
        hud(
            at.root,
            &json!({ "stage": 2, "doneBytes": at.done, "totalBytes": at.total, "retry": retry, "partialPath": partial.display().to_string() }),
        )
    };
    let mut tries = 0;
    loop {
        let have = length(partial);
        if have == asset.size {
            return Ok(());
        }
        if have > asset.size {
            std::fs::remove_file(partial)?;
            continue;
        }
        told(tries > 1);
        // A connection that has gone silent for a minute is ended, and made again
        let more = ["--speed-limit", "1024", "--speed-time", "60", "-C", "-"];
        let got = curl(&asset.url, partial, &more, stop)?;
        let now = length(partial);
        if now == asset.size {
            continue;
        }
        console::line(&format!(
            "{}: {now} of {} bytes, then HTTP {}, curl {} {}",
            asset.name, asset.size, got.status, got.code, got.words
        ));
        if got.code == fetch::NO_RANGES && have > 0 {
            std::fs::remove_file(partial)?; // something on the way serves whole files only
        }
        tries = if now > have { 0 } else { tries + 1 };
        let refused = (400..500).contains(&got.status);
        if tries == TRIES || refused || got.code == fetch::WRITE_FAILED {
            let why = fetch::stopped_at(got.status, got.code, &got.words, now, asset.size);
            return Err(io::Error::other(why));
        }
        pause(PAUSE, stop)?;
    }
}

/// Unpacks a zip with Windows' `tar.exe` into a fresh folder.
fn unpack(zip: &Path, into: &Path, stop: &Stop) -> io::Result<()> {
    sys::remove_tree(into)?;
    std::fs::create_dir_all(into)?;
    let (from, to) = (zip.display().to_string(), into.display().to_string());
    let (code, _) = run_quietly(&sys::system32("tar.exe"), &["-xf", &from, "-C", &to], stop)?;
    if code != 0 {
        return Err(io::Error::other(format!(
            "unpacking {} failed (tar {code}): make room on the disk and try again",
            zip.file_name().unwrap_or_default().to_string_lossy()
        )));
    }
    Ok(())
}

/// Whether a fast update could do for this PC (`$canFastUpdate`): a finished venv, the voice model and the Piper voice in
/// the install folder. Whether the new kit can keep that venv only its own installer knows ([`fits`]).
fn may_be_fast(install_dir: &Path) -> bool {
    [
        r"venv\.kafka-ok",
        r"venv\Scripts\python.exe",
        r"models\Qwen--Qwen3-TTS-12Hz-1.7B-Base\model.safetensors",
    ]
    .iter()
    .all(|f| install_dir.join(f).is_file())
        && install_dir.join("piper").join(PIPER_VOICE).is_file()
}

/// The update: which kit, its files, its installer.
fn update(root: &Path, channel: Channel, stop: &Stop) -> io::Result<()> {
    hud(root, &json!({ "stage": 1, "pct": 2 }));
    let source = Source::get();
    let list = get_text(&source.releases(), root, stop)?;
    let releases = crate::update::read_releases(200, list.as_bytes()).map_err(io::Error::other)?;
    let install_dir = crate::win::settings::read_string(sys::HKLM, SETTINGS_KEY, "InstallDir")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("no installed Koaxia TTS was found to update"))?;
    // Only what the install folder says is installed, never the note in the player's own folder
    let installed = crate::version::installed_kit_tag(&install_dir, root);
    let tag = crate::version::select_kit_update(&releases, &installed, channel.as_str())
        .filter(|t| fetch::plain_name(t))
        .ok_or_else(|| io::Error::other("there is no newer kit on this channel"))?;
    let release =
        fetch::release(&releases, &tag).ok_or_else(|| io::Error::other(format!("GitHub did not list {tag}")))?;
    clear_others(root, &tag);
    let mut fast = may_be_fast(&install_dir);
    loop {
        let plan = fetch::plan(release, fast, |tag, url| source.ours(tag, url)).map_err(io::Error::other)?;
        console::line(&format!(
            "{installed} -> {tag} ({} update, {} channel)",
            if matches!(plan, Plan::Fast { .. }) {
                "fast"
            } else {
                "full"
            },
            channel.as_str()
        ));
        let kit = match unpacked_before(root, &tag, fast) {
            Some(kit) => {
                console::line("this kit was downloaded, checked and unpacked before: nothing to download");
                kit
            }
            None => get_kit(root, &tag, plan, &install_dir, stop)?,
        };
        if fits(root, &kit, stop)? {
            wait_for_the_game(root, stop)?;
            return start_installer(root, &kit);
        }
        fast = false; // once: the full kit has no such answer
        FULL_AFTER_ALL.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Asks the kit's own installer whether it can go ahead, before anything of this PC's is touched and while the reason
/// can still be shown in the app. False when it is a fast update and this PC needs the full kit: the new kit decides
/// that, by its own Python packages, not the old one that runs here.
fn fits(root: &Path, kit: &Unpacked, stop: &Stop) -> io::Result<bool> {
    hud(root, &json!({ "stage": 5, "pct": 96 }));
    let folder = kit_dir(root, kit);
    let args = options::installer_args(&folder.display().to_string(), kit.fast, true);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (code, said) = run_quietly(&folder.join("app").join(APP_EXE), &args, stop)?;
    let why = options::why_not(&said).unwrap_or_else(|| format!("the kit's installer cannot run here (code {code})"));
    match code {
        EXIT_OK => Ok(true),
        EXIT_FULL_KIT if kit.fast => {
            console::line(&format!("{why} Downloading it."));
            Ok(false)
        }
        _ => Err(io::Error::other(why)),
    }
}

/// The installer takes over the screen and needs World of Warcraft closed (it holds the voice's engine): it is not
/// started into a running game.
fn wait_for_the_game(root: &Path, stop: &Stop) -> io::Result<()> {
    if procs::wow_running() {
        console::line("World of Warcraft is running: waiting until it is closed");
        hud(root, &json!({ "stage": 5, "pct": 97, "wow": true }));
    }
    while procs::wow_running() {
        pause(Duration::from_secs(2), stop)?;
    }
    stop.check()
}

/// The kit's folder in `kit\<tag>\`.
fn kit_dir(root: &Path, kit: &Unpacked) -> PathBuf {
    root.join("kit").join(&kit.tag).join(&kit.folder)
}

fn mark_file(root: &Path) -> PathBuf {
    root.join("unpacked.json")
}

/// The kit an earlier try left whole and checked, when its install did not finish: only of this release, and not a
/// fast update's archive when this PC now needs the full kit.
fn unpacked_before(root: &Path, tag: &str, fast: bool) -> Option<Unpacked> {
    let kit = Unpacked::read(&std::fs::read_to_string(mark_file(root)).ok()?)?;
    let whole = kit.tag == tag && (fast || !kit.fast) && missing_file(&kit_dir(root, &kit), kit.fast).is_none();
    whole.then_some(kit)
}

/// The first file an unpacked kit lacks, or has cut short (`kit-manifest.txt`; a fast update has none).
fn missing_file(kit: &Path, fast: bool) -> Option<String> {
    let exe = format!(r"app\{APP_EXE}");
    for needed in [exe.as_str(), r"install\install.ps1", "kit-version.txt"] {
        if !kit.join(needed).is_file() {
            return Some(needed.to_string());
        }
    }
    if fast {
        return None;
    }
    let Ok(manifest) = std::fs::read_to_string(kit.join("kit-manifest.txt")) else {
        return Some("kit-manifest.txt".into());
    };
    rules::manifest_entries(&manifest)
        .into_iter()
        .find(|(size, path)| !std::fs::metadata(kit.join(path.replace('/', "\\"))).is_ok_and(|m| m.len() == *size))
        .map(|(_, path)| path)
}

/// What earlier updates left goes: other releases' downloads and kits, and anything half unpacked.
fn clear_others(root: &Path, tag: &str) {
    let names = |dir: &Path| -> Vec<String> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    };
    let here = names(root);
    for old in fetch::stale_downloads(here.iter().map(String::as_str), tag) {
        let _ = sys::remove_tree(&root.join(old));
    }
    let _ = sys::remove_tree(&root.join("kit.new"));
    let kits = root.join("kit");
    for old in names(&kits).iter().filter(|n| *n != tag) {
        let _ = sys::remove_tree(&kits.join(old));
    }
}

/// Downloads, checks and unpacks the kit, and remembers that it did.
fn get_kit(root: &Path, tag: &str, plan: Plan, install_dir: &Path, stop: &Stop) -> io::Result<Unpacked> {
    let _ = std::fs::remove_file(mark_file(root));
    let downloads = root.join(format!("download-{tag}"));
    std::fs::create_dir_all(&downloads)?;
    let staging = root.join("kit.new");
    let (folder, fast) = match plan {
        Plan::Fast { zip, sha_url } => {
            room(root, fetch::space_needed(zip.size, 0, Some(zip.size * 8), None))?;
            let sha = rules::sha256_from_text(&get_text(&sha_url, root, stop)?)
                .ok_or_else(|| io::Error::other("the fast update's checksum could not be read"))?;
            let file = downloads.join(&zip.name);
            let at = Progress {
                root,
                done: 0,
                total: zip.size.max(1),
            };
            download(&zip, &file, &sha, &at, stop)?;
            hud(root, &json!({ "stage": 5, "pct": 92 }));
            unpack(&file, &staging, stop)?;
            let top = std::fs::read_dir(&staging)?
                .flatten()
                .find(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .ok_or_else(|| io::Error::other("the fast update archive is empty"))?;
            let version = staging.join(&top).join("kit-version.txt");
            if !version.is_file() {
                std::fs::write(version, tag)?;
            }
            (top, true)
        }
        Plan::Full {
            parts,
            zip_name,
            zip_size,
            hashes,
        } => {
            let h = match hashes {
                HashSource::KitJson(u) => fetch::parse_kit_json(&get_text(&u, root, stop)?),
                HashSource::Sums(u) => fetch::parse_sums(&get_text(&u, root, stop)?, &zip_name),
            }
            .map_err(io::Error::other)?;
            let zip = downloads.join(&zip_name);
            let of_parts = parts.iter().map(|p| downloads.join(&p.name));
            let have = length(&zip) + of_parts.map(|f| length(&f) + length(&partial_of(&f))).sum::<u64>();
            // The installer itself wants room on the install folder's disk; without it, it would stop after all this
            let root_of = |p: &Path| folder::path_root(&p.display().to_string());
            let same_disk = root_of(install_dir).eq_ignore_ascii_case(&root_of(root));
            let install = same_disk.then_some(rules::UPDATE_NEEDS_GB << 30);
            room(root, fetch::space_needed(zip_size, have, h.unpacked, install))?;
            join_parts(root, &downloads, &zip, &parts, zip_size, &h, stop)?;
            hud(root, &json!({ "stage": 5, "pct": 92 }));
            unpack(&zip, &staging, stop)?;
            (fetch::kit_folder_name(&zip_name), false)
        }
    };
    if let Some(file) = missing_file(&staging.join(&folder), fast) {
        let _ = sys::remove_tree(&staging);
        return Err(io::Error::other(format!(
            "the unpacked kit has no whole {file} (antivirus, or the disk is full): make room, allow it, and try again"
        )));
    }
    let kit = Unpacked {
        tag: tag.to_string(),
        folder,
        fast,
    };
    let at = root.join("kit").join(tag);
    sys::remove_tree(&at)?;
    std::fs::create_dir_all(root.join("kit"))?;
    rename_folder(&staging, &at, stop)?;
    std::fs::write(mark_file(root), kit.text())?;
    let _ = sys::remove_tree(&downloads);
    console::line(&format!("unpacked to {}", kit_dir(root, &kit).display()));
    Ok(kit)
}

/// Gives a folder just unpacked its name. An antivirus that still reads a file in it keeps Windows from doing that for a
/// moment.
fn rename_folder(from: &Path, to: &Path, stop: &Stop) -> io::Result<()> {
    for _ in 0..15 {
        if std::fs::rename(from, to).is_ok() {
            return Ok(());
        }
        pause(Duration::from_secs(1), stop)?;
    }
    std::fs::rename(from, to).map_err(|e| {
        io::Error::other(format!(
            "the unpacked kit is in use (an antivirus that checks it?): try again in a few minutes ({e})"
        ))
    })
}

/// The full kit's parts, each downloaded and checked, joined into `zip`, and that checked too.
fn join_parts(
    root: &Path,
    downloads: &Path,
    zip: &Path,
    parts: &[Asset],
    zip_size: u64,
    h: &Hashes,
    stop: &Stop,
) -> io::Result<()> {
    if length(zip) != zip_size {
        let mut done = 0u64;
        for p in parts {
            let sha = h
                .part(&p.name)
                .ok_or_else(|| io::Error::other(format!("nothing says what {} should be (no SHA-256)", p.name)))?;
            let at = Progress {
                root,
                done,
                total: zip_size,
            };
            download(p, &downloads.join(&p.name), sha, &at, stop)?;
            done += p.size;
        }
        hud(root, &json!({ "stage": 3, "pct": 76 }));
        let mut out = std::fs::File::create(zip)?;
        for p in parts {
            stop.check()?;
            io::copy(&mut std::fs::File::open(downloads.join(&p.name))?, &mut out)?;
        }
    }
    hud(root, &json!({ "stage": 4, "pct": 86 }));
    if run::file_sha256(zip)? != h.zip {
        let _ = std::fs::remove_file(zip);
        return Err(io::Error::other(
            "the joined kit is damaged (its SHA-256 does not match): try again",
        ));
    }
    for p in parts {
        let _ = std::fs::remove_file(downloads.join(&p.name));
    }
    Ok(())
}

/// Stops when the disk has less than `need` bytes free.
fn room(root: &Path, need: u64) -> io::Result<()> {
    let drive = folder::path_root(&root.display().to_string());
    let free = crate::win::hardware::disk_free(Path::new(&drive)).unwrap_or(u64::MAX);
    match fetch::no_room(free, need, drive.trim_end_matches('\\')) {
        Some(why) => Err(io::Error::other(why)),
        None => Ok(()),
    }
}

/// Starts the kit's own installer (as administrator, as this is; it makes its own console window) and sees it through
/// its first seconds: one that Windows or antivirus stops at once is said, not lost.
fn start_installer(root: &Path, kit: &Unpacked) -> io::Result<()> {
    let folder = kit_dir(root, kit);
    let mut cmd = std::process::Command::new(folder.join("app").join(APP_EXE));
    cmd.args(options::installer_args(&folder.display().to_string(), kit.fast, false));
    #[cfg(feature = "test-hooks")]
    cmd.args(Source::installer_args());
    cmd.current_dir(sys::system32(""));
    hud(root, &json!({ "stage": 5, "pct": 98 }));
    let mut installer = cmd
        .spawn()
        .map_err(|e| io::Error::other(format!("the kit's installer did not start: {e}")))?;
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until {
        match installer.try_wait()? {
            None => std::thread::sleep(Duration::from_millis(100)),
            Some(status) if status.success() => break,
            Some(status) => {
                return Err(io::Error::other(format!(
                    "the kit's installer stopped at once (code {})",
                    status.code().unwrap_or(-1)
                )));
            }
        }
    }
    hud(root, &json!({ "close": true, "done": true }));
    console::line("the kit's installer runs now: its log is install-live.log");
    Ok(())
}

/// After an install from the updater's folder: the unpacked kit (up to 14 GB) is not needed again. This installer's own
/// exe is in it, and goes at the next restart.
pub fn forget(kit: &Path) {
    let root = root();
    let kits = root.join("kit");
    let in_kits = |p: &Path| folder::is_within(&p.display().to_string(), &kits.display().to_string());
    if !in_kits(kit) {
        return;
    }
    let _ = std::fs::remove_file(mark_file(&root));
    if let Ok(me) = std::env::current_exe()
        && in_kits(&me)
    {
        run::set_aside(&me);
    }
    let _ = sys::remove_tree(&kits);
}

/// Everything the updater keeps, with the uninstall.
pub fn remove_all() {
    let _ = sys::remove_tree(&root());
}

// ---- GitHub -----------------------------------------------------------------------------------------------

/// Where kits come from: GitHub, always. Only a test build can be told of a stand-in for it (`KAFKA_APP_TEST_GITHUB`,
/// an `http://127.0.0.1` address: tools/tests/mock_release.py).
struct Source {
    stand_in: Option<String>,
}

impl Source {
    fn get() -> Source {
        #[cfg(feature = "test-hooks")]
        let stand_in = std::env::var("KAFKA_APP_TEST_GITHUB").ok();
        #[cfg(not(feature = "test-hooks"))]
        let stand_in = None;
        Source { stand_in }
    }

    fn releases(&self) -> String {
        let host = format!("https://{}", crate::update::RELEASES_HOST);
        let base = self.stand_in.as_deref().unwrap_or(&host);
        format!("{base}{}", crate::update::RELEASES_PATH)
    }

    fn ours(&self, tag: &str, url: &str) -> bool {
        match &self.stand_in {
            Some(base) => url.starts_with(&format!("{base}/dl/{tag}/")),
            None => fetch::own_repo(tag, url),
        }
    }

    fn proto(&self) -> &'static str {
        if self.stand_in.is_some() { "=http" } else { "=https" }
    }

    /// More arguments for the installer (`KAFKA_APP_TEST_INSTALL_ARGS`: `--yes --no-launch`...).
    #[cfg(feature = "test-hooks")]
    fn installer_args() -> Vec<String> {
        std::env::var("KAFKA_APP_TEST_INSTALL_ARGS")
            .map(|a| a.split_whitespace().map(str::to_string).collect())
            .unwrap_or_default()
    }
}

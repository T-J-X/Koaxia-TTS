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

use super::{console, python, run, sys};
use crate::install::fetch::{self, Asset, HashSource, Hashes, Plan, Unpacked};
use crate::install::names::{APP_EXE, PIPER_VOICE, SETTINGS_KEY, UPDATE_DIR, UPDATE_LOG};
use crate::install::options::{self, EXIT_BUSY, EXIT_CANCELLED, EXIT_FAILED, EXIT_OK, UpdateOptions};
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
    let dir = HSTRING::from(exe.parent().map(Path::as_os_str).unwrap_or_default());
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
    let root = root();
    // Without administrator rights these folders cannot be made admin-only, and nothing may be downloaded elsewhere
    if !run::is_admin() || !root.parent().is_some_and(sys::admin_data_folder) || !sys::admin_data_folder(&root) {
        return EXIT_FAILED;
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

/// Writes the progress the banner's bar reads (`Set-DownloadHud`).
fn hud(root: &Path, data: &Value) {
    let dir = root.join("ui");
    let _ = std::fs::create_dir_all(&dir);
    let tmp = dir.join("progress.json.tmp");
    if std::fs::write(&tmp, data.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, dir.join("progress.json"));
    }
}

/// Runs one of Windows' own programs without a window and in the clean environment, until it ends or the app has
/// closed; its exit code and what it printed (a line at most is asked of it).
fn run_tool(exe: &str, args: &[&str], stop: &Stop) -> io::Result<(i32, String)> {
    let job = Job::kill_on_close()?;
    let mut cmd = python::hardened(&sys::system32(exe));
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::null());
    let (mut child, _) = job.spawn(&mut cmd, CREATE_NO_WINDOW)?;
    loop {
        if let Some(status) = child.try_wait()? {
            let mut said = String::new();
            if let Some(mut out) = child.stdout.take() {
                let _ = out.read_to_string(&mut said);
            }
            return Ok((status.code().unwrap_or(-1), said));
        }
        if let Err(e) = stop.check() {
            let _ = job.terminate();
            let _ = child.wait();
            return Err(e);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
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
    let (code, said) = run_tool("curl.exe", &args, stop)?;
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

/// Downloads `asset` into `file`, carrying on from a `.partial` left by a stop, and checks its SHA-256. A file from
/// an earlier try is used only once its SHA-256 has been checked again.
fn download(asset: &Asset, file: &Path, sha: &str, at: &Progress<'_>, stop: &Stop) -> io::Result<()> {
    let want = sha.to_ascii_uppercase();
    if file.is_file() {
        if length(file) == asset.size && run::file_sha256(file)? == want {
            console::line(&format!("{} is here already", asset.name));
            return Ok(());
        }
        std::fs::remove_file(file)?;
    }
    let partial = partial_of(file);
    for attempt in 1..=2 {
        hud(
            at.root,
            &json!({ "stage": 2, "doneBytes": at.done, "totalBytes": at.total, "partialPath": partial.display().to_string() }),
        );
        if length(&partial) > asset.size {
            std::fs::remove_file(&partial)?;
        }
        let mut have = length(&partial);
        let mut last = String::new();
        // -C - carries on from the end of the file; tried again while it gets further
        for _ in 0..6 {
            if have == asset.size {
                break;
            }
            let resume = [
                "--retry",
                "5",
                "--retry-delay",
                "5",
                "--speed-limit",
                "1024",
                "--speed-time",
                "60",
                "-C",
                "-",
            ];
            let got = curl(&asset.url, &partial, &resume, stop)?;
            last = format!("HTTP {}, curl {} {}", got.status, got.code, got.words);
            let now = length(&partial);
            if now <= have {
                break;
            }
            have = now;
        }
        if have != asset.size {
            console::line(&format!("{}: {last}", asset.name));
            return Err(io::Error::other(format!(
                "the download stopped at {have} of {} bytes: check the internet connection and try again, it carries on where it stopped",
                asset.size
            )));
        }
        hud(at.root, &json!({ "stage": 4, "pct": 82 }));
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

/// Unpacks a zip with Windows' `tar.exe` into a fresh folder.
fn unpack(zip: &Path, into: &Path, stop: &Stop) -> io::Result<()> {
    sys::remove_tree(into)?;
    std::fs::create_dir_all(into)?;
    let (from, to) = (zip.display().to_string(), into.display().to_string());
    let (code, _) = run_tool("tar.exe", &["-xf", &from, "-C", &to], stop)?;
    if code != 0 {
        return Err(io::Error::other(format!(
            "unpacking {} failed (tar {code}): make room on the disk and try again",
            zip.file_name().unwrap_or_default().to_string_lossy()
        )));
    }
    Ok(())
}

/// Whether this PC can take the fast update (`$canFastUpdate`): a whole venv with the kit's pins, the voice
/// model and the Piper voice in the install folder.
fn can_fast_update(install_dir: &Path) -> bool {
    let venv = install_dir.join("venv");
    let venv_whole = venv.join(".kafka-ok").is_file()
        && venv.join(r"Scripts\python.exe").is_file()
        && std::fs::read_to_string(venv.join("pyvenv.cfg"))
            .ok()
            .and_then(|c| rules::venv_home(&c))
            .is_some_and(|h| Path::new(&h).join("python.exe").is_file());
    // The packages from the venv's own folders (as the installer reads them), without running its Python
    let pins_ok = venv_whole
        && rules::pin_mismatch(
            &python::installed_packages(&venv.join(r"Lib\site-packages")),
            rules::kit_pins(),
        )
        .is_none();
    fetch::can_fast_update(
        venv_whole,
        pins_ok,
        install_dir
            .join(r"models\Qwen--Qwen3-TTS-12Hz-1.7B-Base\model.safetensors")
            .is_file(),
        install_dir.join("piper").join(PIPER_VOICE).is_file(),
    )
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
    let fast = can_fast_update(&install_dir);
    let plan = fetch::plan(release, fast, |tag, url| source.ours(tag, url)).map_err(io::Error::other)?;
    let kind = if matches!(plan, Plan::Fast { .. }) {
        "fast"
    } else {
        "full"
    };
    console::line(&format!(
        "{installed} -> {tag} ({kind} update, {} channel)",
        channel.as_str()
    ));
    clear_others(root, &tag);
    let kit = match unpacked_before(root, &tag, fast) {
        Some(kit) => {
            console::line("this kit was downloaded, checked and unpacked before: nothing to download");
            kit
        }
        None => get_kit(root, &tag, plan, &install_dir, stop)?,
    };
    stop.check()?;
    start_installer(root, &kit)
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
    std::fs::rename(&staging, &at)?;
    std::fs::write(mark_file(root), kit.text())?;
    let _ = sys::remove_tree(&downloads);
    console::line(&format!("unpacked to {}", kit_dir(root, &kit).display()));
    Ok(kit)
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
    cmd.arg(options::INSTALL_ARG).arg("--kit").arg(&folder);
    if kit.fast {
        cmd.arg("--fast-update");
    }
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

/// After an install from the updater's folder: the unpacked kit (up to 14 GB) is not needed again. What is in use (this
/// installer's own exe, in it) goes at the next restart, or with the next update.
pub fn forget(kit: &Path) {
    let root = root();
    let kits = root.join("kit");
    if !folder::is_within(&kit.display().to_string(), &kits.display().to_string()) {
        return;
    }
    let _ = std::fs::remove_file(mark_file(&root));
    let me = std::env::current_exe().unwrap_or_default();
    run::remove_all_but(&kits, &me);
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

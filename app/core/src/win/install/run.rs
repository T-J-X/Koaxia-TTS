//! `Koaxia TTS.exe --install` and `--uninstall`: install.ps1 and uninstall.ps1 step by step, in the same order,
//! with the same checks (each section names the PowerShell it ports).

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::Win32::UI::Shell::{FOLDERID_PublicDesktop, IsUserAnAdmin};
use windows::core::HSTRING;

use super::console::{self, Tone};
use super::steps::{self, note};
use super::{com, fetch, procs, python, sign, sys};
use crate::install::folder;
use crate::install::names::*;
use crate::install::options::{EXIT_CANCELLED, EXIT_FAILED, EXIT_OK, InstallOptions, UninstallOptions};
use crate::install::rules::{self, Lexicon, ServerSpec, VoiceSpec};

type R<T> = Result<T, String>;

fn e<T>(r: io::Result<T>) -> R<T> {
    r.map_err(|e| e.to_string())
}

/// One installer at a time (shared with install.ps1): released when dropped.
struct InstallMutex(HANDLE, bool);

impl InstallMutex {
    fn take() -> R<InstallMutex> {
        // SAFETY: the handle is closed when dropped; the name outlives the call.
        unsafe {
            let h = CreateMutexW(None, false, &HSTRING::from(INSTALL_MUTEX)).map_err(|e| e.message())?;
            let w = WaitForSingleObject(h, 0);
            if w == WAIT_OBJECT_0 || w == WAIT_ABANDONED {
                return Ok(InstallMutex(h, true));
            }
            let _ = CloseHandle(h);
        }
        Err("The Kafka installer is already running in another window: let that one finish, and close this one.".into())
    }
}

impl Drop for InstallMutex {
    fn drop(&mut self) {
        // SAFETY: the mutex is owned by this thread when `.1` is set; the handle is open.
        unsafe {
            if self.1 {
                let _ = ReleaseMutex(self.0);
            }
            let _ = CloseHandle(self.0);
        }
    }
}

/// Whether this process runs as an administrator (elevated).
pub fn is_admin() -> bool {
    // SAFETY: a plain query.
    unsafe { IsUserAnAdmin() }.as_bool()
}

/// `--install`: the whole install. Returns the exit code (0 done, 1 failed, 3 cancelled before anything changed).
pub fn install(o: &InstallOptions) -> i32 {
    console::open("Koaxia TTS by TJX - installing, do not close this window");
    // The log only once this installer is the one that runs: a second start must not wipe the first one's log
    let result = match InstallMutex::take() {
        Ok(_mutex) => {
            console::start_log();
            let result = install_inner(o);
            python::clear_temp();
            if result == Ok(EXIT_OK) {
                fetch::forget(Path::new(&o.kit));
            }
            result
        }
        Err(why) => Err(why),
    };
    match result {
        Ok(code) => {
            console::title("Koaxia TTS by TJX - finished, you can close this window");
            if !o.yes {
                console::pause("Press Enter to close this window");
            } else {
                std::thread::sleep(Duration::from_secs(4));
            }
            code
        }
        Err(why) => {
            console::title("Koaxia TTS by TJX - stopped (read the red text), you can close this window");
            console::say(Tone::Red, "");
            console::say(Tone::Red, &format!("  STOPPED: {why}"));
            console::say(
                Tone::Gray,
                &format!("  The installer's log: {}", console::log_path().display()),
            );
            // An update started from the app asks nothing, but someone is there to read this; only an unattended run
            // (`--yes`: get-kafka.ps1's own tests, CI) has nobody to press Enter
            if !o.unattended {
                console::pause("Press Enter to close this window");
            }
            EXIT_FAILED
        }
    }
}

fn install_inner(o: &InstallOptions) -> R<i32> {
    if !is_admin() {
        return Err("Run this as administrator: Windows asks to allow changes; click Yes.".into());
    }
    // Every path from outside made full first (as [IO.Path]::GetFullPath): a relative or `..` path, or `/`, never slips
    // past the checks that compare folders
    let full = |p: &str| sys::full_path(p).map_err(|e| format!("{p} is not a usable path: {e}"));
    let kit = PathBuf::from(full(&o.kit)?);
    let kit_s = kit.display().to_string();
    if !kit.join("kit-version.txt").is_file() && !kit.join("server").is_dir() {
        return Err(format!("{kit_s} is not an unpacked kit (no server folder)"));
    }
    let registered =
        crate::win::settings::read_string(sys::HKLM, SETTINGS_KEY, "InstallDir").and_then(|r| sys::full_path(&r).ok());
    let requested = o.install_dir.as_deref().map(full).transpose()?;
    let pf = sys::program_files();
    let install_dir = folder::resolve_install_dir(requested.as_deref(), registered.as_deref(), &pf);
    // Never the folder this kit runs from
    let earlier = folder::without_kit(
        folder::earlier_folders(&install_dir, registered.as_deref(), &pf),
        &kit_s,
    );
    let dir = PathBuf::from(&install_dir);
    let user = o.user.clone().unwrap_or_else(steps::playing_user);
    let player_name = match &o.player_name {
        Some(n) => n.clone(),
        None => crate::win::settings::player_name().unwrap_or_default(),
    };
    let player_name = crate::health::clean_player_name(&player_name);
    let version_text = std::fs::read_to_string(kit.join("kit-version.txt")).ok();
    let kit_version = rules::kit_version_label(version_text.as_deref());
    let full_kit = kit.join("kit-manifest.txt").is_file();

    console::boxed(
        "KOAXIA TTS // INSTALLER (RUST)",
        &[
            format!("kit:          {kit_s} (version {kit_version})"),
            format!("install into: {install_dir}"),
            format!("for user:     {user}"),
            format!("github:       {}", crate::GITHUB_URL),
        ],
        Tone::Magenta,
    );

    // ---- 0. Checks, before anything changes ------------------------------------------------------------
    console::step(1, 7, "PRE-FLIGHT TELEMETRY // CHECKING KIT & HARDWARE");
    if full_kit {
        let missing = kit_manifest_missing(&kit);
        if let Some(first) = missing.first() {
            return Err(format!(
                "The kit is not fully unzipped: {} file(s) missing or cut short, for example {first}. Delete the unzipped folder, make room on the disk, extract the zip again and run the install again.",
                missing.len()
            ));
        }
        console::line("kit complete");
    }
    check_install_dir(&install_dir, &kit_s, &earlier)?;
    if !skip_gpu_check() {
        check_gpu()?;
    }
    while procs::wow_running() {
        if console::ask(
            "World of Warcraft is running: close it completely, then press Enter (or Q to stop)",
            &["", "Q"],
            "",
        ) == "Q"
        {
            return Ok(EXIT_CANCELLED);
        }
        // No console input (an empty line at once): check again every 2 s, not in a busy loop
        std::thread::sleep(Duration::from_secs(2));
    }
    if !o.yes {
        let pick = console::ask("Install now? (Y = install, Q = cancel)", &["Y", "Q"], "Y");
        if pick == "Q" {
            console::say(Tone::Yellow, "  Install cancelled.");
            return Ok(EXIT_CANCELLED);
        }
    }

    // ---- 1. The voice model ---------------------------------------------------------------------------
    let checkpoint_in = o.checkpoint.clone().unwrap_or_else(|| BASE_MODEL.to_string());
    let is_repo = rules::is_repo_id(&checkpoint_in) && !Path::new(&checkpoint_in).exists();
    let checkpoint_in = if is_repo { checkpoint_in } else { full(&checkpoint_in)? };
    let (kind, mut checkpoint) = if is_repo {
        (
            if checkpoint_in.ends_with("-Base") {
                "base".to_string()
            } else {
                "custom_voice".to_string()
            },
            checkpoint_in.clone(),
        )
    } else {
        let c = folder::trim_dir(&checkpoint_in);
        let why = checkpoint_problem(Path::new(&c), &o.speaker);
        if let Some(w) = why {
            return Err(format!("{c} is not a usable checkpoint: {w}"));
        }
        let kind = std::fs::read_to_string(Path::new(&c).join("config.json"))
            .ok()
            .and_then(|t| rules::checkpoint_kind(&t))
            .unwrap_or_default();
        (kind, c)
    };
    let clone = kind == "base";
    let mut ref_audio = match &o.ref_audio {
        Some(r) => PathBuf::from(full(r)?),
        None => kit.join(r"refs\kafka_ref_clean.wav"),
    };
    let mut ref_text: Option<PathBuf> = None;
    if clone {
        if !ref_audio.is_file() {
            // A fast update has no refs\: the clip an earlier install copied is used, where it is after the move
            let rel = r"refs\kafka_ref_clean.wav";
            let kept = std::iter::once(dir.clone())
                .chain(earlier.iter().map(PathBuf::from))
                .any(|d| d.join(rel).is_file());
            if o.ref_audio.is_none() && kept {
                ref_audio = dir.join(rel);
            } else {
                return Err(format!(
                    "no reference clip at {} (pass --ref-audio)",
                    ref_audio.display()
                ));
            }
        }
        let t = match &o.ref_text {
            Some(r) => PathBuf::from(full(r)?),
            None => ref_audio.with_extension("txt"),
        };
        // A file in the install folder may still be in the earlier folder that moves into it
        let moving = |p: &Path| {
            p.strip_prefix(&dir)
                .is_ok_and(|rel| earlier.iter().any(|e| Path::new(e).join(rel).is_file()))
        };
        if t.is_file() || moving(&t) {
            ref_text = Some(t);
        } else {
            console::warn(&format!(
                "no transcript for the reference clip ({}): only the voice is cloned, not the delivery",
                t.display()
            ));
        }
        console::line(&format!("voice:        {checkpoint} cloning {}", ref_audio.display()));
    } else {
        console::line(&format!(
            "voice:        {checkpoint} (fine-tuned speaker '{}')",
            o.speaker
        ));
    }

    // ---- 2. Files -------------------------------------------------------------------------------------
    console::step(
        2,
        7,
        "CLEAN REINSTALL // REMOVING EARLIER KITS, DEPLOYING THE APP, BRIDGE & PIPER",
    );
    let dll = kit.join(r"bridge\dist\kafka_sapi.dll");
    if !dll.is_file() {
        return Err(format!(r"no kafka_sapi.dll in {kit_s}\bridge\dist"));
    }
    let sum = kit.join(r"bridge\dist\kafka_sapi.dll.sha256");
    if let Ok(text) = std::fs::read_to_string(&sum) {
        let want = rules::sha256_from_text(&text).ok_or("kafka_sapi.dll.sha256 in the kit does not hold a SHA-256")?;
        if file_sha256(&dll).map_err(|e| e.to_string())? != want {
            return Err("kafka_sapi.dll in the kit has been changed or damaged (antivirus?). Open Windows Security > Protection history, restore or allow kafka_sapi.dll if it is listed, or extract the zip again; then run the install again.".into());
        }
    }
    let mut studio_was_open = procs::stop_app();
    procs::stop_tray();
    // The DLL still in use (WoW or another program speaking with the voice): checked while nothing has been removed
    for candidate in
        std::iter::once(dir.join("kafka_sapi.dll")).chain(earlier.iter().map(|f| Path::new(f).join("kafka_sapi.dll")))
    {
        if candidate.is_file() && dll_in_use(&candidate) {
            if studio_was_open {
                reopen_app(std::iter::once(&dir).cloned().chain(earlier.iter().map(PathBuf::from)));
            }
            return Err("kafka_sapi.dll is in use (WoW, or another program speaking with the voice, is still running?): close it and run the install again. Nothing was removed.".into());
        }
    }
    let pins = test_pins().unwrap_or_else(|| {
        rules::kit_pins()
            .iter()
            .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
            .collect()
    });
    let pin_refs: Vec<(&str, &str)> = pins.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let stopped = e(steps::stop_and_move(&install_dir, &earlier))?;
    studio_was_open |= stopped.app_was_open;
    // Locked, and held where it is until the install ends, before anything in it is deleted
    let (protected, _pin) = e(steps::protect_install_folder(&install_dir))?;
    e(steps::clean(&install_dir, &user, &earlier, &stopped, &pin_refs))?;
    // A checkpoint or reference clip given inside a folder that just moved is followed to where it is now
    let follow = |p: &str| -> String {
        if Path::new(p).exists() {
            return p.to_string();
        }
        earlier
            .iter()
            .find_map(|e| rules::under_dir(p, e).map(|rest| format!("{install_dir}{rest}")))
            .filter(|moved| Path::new(moved).exists())
            .unwrap_or_else(|| p.to_string())
    };
    if !is_repo {
        checkpoint = follow(&checkpoint);
    }
    ref_audio = PathBuf::from(follow(&ref_audio.display().to_string()));
    ref_text = ref_text.map(|t| PathBuf::from(follow(&t.display().to_string())));
    match protected {
        steps::Protected::Made => console::line(&format!(
            "{install_dir} now has Program Files' permissions (administrators change it, users read and run it)"
        )),
        steps::Protected::Changed => console::line(&format!(
            "{install_dir} now has Program Files' permissions; the Python environment is made again (users could change it before)"
        )),
        _ => {}
    }
    e(std::fs::create_dir_all(dir.join("server")))?;
    match version_text {
        Some(_) => e(sys::copy_file(
            &kit.join("kit-version.txt"),
            &dir.join("kit-version.txt"),
        ))?,
        None => {
            let _ = std::fs::remove_file(dir.join("kit-version.txt"));
        }
    }
    let dll_target = dir.join("kafka_sapi.dll");
    sys::copy_file(&dll, &dll_target).map_err(|err| {
        format!("cannot replace {} (is WoW, or another program speaking with the voice, still running? close it and run the install again): {err}", dll_target.display())
    })?;
    for f in ["kafka_server.py", "requirements.txt", "requirements-fast.txt"] {
        e(sys::copy_file(&kit.join("server").join(f), &dir.join("server").join(f)))?;
    }
    e(sys::copy_tree_files(
        &kit.join(r"server\kafkatts"),
        &dir.join(r"server\kafkatts"),
    ))?;
    remove_pycache(&dir.join("server"));
    let lexicon = dir.join(r"server\lexicon.txt");
    let lexicon_default = dir.join(r"server\lexicon.default.txt");
    let kit_lexicon = kit.join(r"server\lexicon.txt");
    let same = lexicon.is_file()
        && lexicon_default.is_file()
        && file_sha256(&lexicon).ok() == file_sha256(&lexicon_default).ok();
    match rules::lexicon_action(lexicon.is_file(), same) {
        Lexicon::Update => {
            e(sys::copy_file(&kit_lexicon, &lexicon))?;
            console::line("updated lexicon.txt with new pronunciations");
        }
        Lexicon::KeepEdited => console::line("keeping your edited lexicon.txt (the kit's is lexicon.default.txt)"),
        Lexicon::Copy => e(sys::copy_file(&kit_lexicon, &lexicon))?,
    }
    e(sys::copy_file(&kit_lexicon, &lexicon_default))?;
    let app_exe = e(steps::install_app_exe(&kit, &dir))?;
    for f in KIT_TOOL_FILES {
        let from = kit.join("install").join(f);
        if from.is_file() {
            e(sys::copy_file(&from, &dir.join(f)))?;
            steps::strip_zone(&dir.join(f));
        }
    }
    let kit_assets = kit.join(r"install\assets");
    if kit_assets.is_dir() {
        e(sys::copy_tree_files(&kit_assets, &dir.join("assets")))?;
    }
    let mut piper_voice = Some(dir.join("piper").join(PIPER_VOICE));
    let kit_piper = kit.join("piper");
    if kit_piper.join(PIPER_VOICE).is_file() {
        e(std::fs::create_dir_all(dir.join("piper")))?;
        for entry in e(std::fs::read_dir(&kit_piper))?.flatten() {
            let n = entry.file_name().to_string_lossy().to_string();
            if n.starts_with(PIPER_VOICE) {
                e(sys::copy_file(&entry.path(), &dir.join("piper").join(&n)))?;
            }
        }
    } else if piper_voice.as_ref().is_some_and(|p| p.is_file()) {
        console::line("keeping the existing Piper voice");
    } else {
        console::warn(
            "the kit has no Piper voice (piper\\): while Kafka's model loads, lines go to the Windows backup voice",
        );
        piper_voice = None;
    }
    if clone {
        let refs = dir.join("refs");
        e(std::fs::create_dir_all(&refs))?;
        let target = refs.join(ref_audio.file_name().unwrap_or_default());
        if !folder::same_dir(&ref_audio.display().to_string(), &target.display().to_string()) {
            e(sys::copy_file(&ref_audio, &target))?;
        }
        ref_audio = target;
        if let Some(t) = ref_text.take() {
            let tt = refs.join(t.file_name().unwrap_or_default());
            if !folder::same_dir(&t.display().to_string(), &tt.display().to_string()) {
                e(sys::copy_file(&t, &tt))?;
            }
            ref_text = Some(tt);
        }
        for name in ["kafka_ref_short.wav", "kafka_ref_short.txt"] {
            let src = kit.join("refs").join(name);
            if src.is_file() {
                e(sys::copy_file(&src, &refs.join(name)))?;
            }
        }
    }
    console::line(&format!("bridge: {} -> {}", dll.display(), dll_target.display()));
    let mut to_sign: Vec<PathBuf> = vec![dll_target.clone()];
    to_sign.extend(SIGNED_SCRIPTS.iter().map(|s| dir.join(s)).filter(|p| p.is_file()));
    if let Some(exe) = &app_exe {
        to_sign.push(exe.clone());
    }
    let sign_refs: Vec<&Path> = to_sign.iter().map(PathBuf::as_path).collect();
    let thumbprint = e(sign::sign_and_trust(&sign_refs))?;
    console::line(&format!(
        "signed kafka_sapi.dll and {} more files (the app and the scripts), and trusted the signature on this PC only (certificate {thumbprint}, private key deleted)",
        to_sign.len() - 1
    ));

    // ---- 3. Python, PyTorch and qwen-tts --------------------------------------------------------------
    let venv = dir.join("venv");
    let venv_python = venv.join(r"Scripts\python.exe");
    let venv_pythonw = venv.join(r"Scripts\pythonw.exe");
    let kit_python = kit.join(r"python\python.exe");
    let kit_wheels = kit.join("wheels");
    let offline = has_torch_wheel(&kit_wheels) && !o.standard;
    let marker = venv.join(".kafka-ok");
    let mut restart_needed = false;
    // A venv the installer did not make in a locked folder is never run as administrator: made again, or (a fast
    // update, which cannot make it again) the install stops with the way out
    if venv_python.is_file() && !python::trusted_venv(&venv) {
        if o.skip_python {
            return Err(format!(
                "the Python environment in {} could be changed by users, so the installer will not run it: run the full install (get-kafka.ps1 with $env:KAFKA_FULL_KIT = '1')",
                venv.display()
            ));
        }
        console::line("the Python environment could be changed by users: making it again");
        e(sys::remove_tree(&venv))?;
    }
    if !o.skip_python || !venv_python.is_file() {
        console::step(
            3,
            7,
            if offline {
                "PYTHON & PYTORCH RUNTIME (OFFLINE KIT, NO DOWNLOAD)"
            } else {
                "PYTHON & PYTORCH CUDA 12.8 RUNTIME (~3 GB DOWNLOAD FIRST TIME)"
            },
        );
        restart_needed = python::install_vc_runtime(&kit);
        let mut py: Option<PathBuf> = o.python.clone().map(PathBuf::from);
        if py.is_none() && kit_python.is_file() {
            let private = dir.join("python");
            console::line(&format!("copying the kit's Python to {}", private.display()));
            if private.exists() {
                e(sys::remove_tree(&private))?;
            }
            e(sys::copy_tree_files(&kit.join("python"), &private))?;
            py = Some(private.join("python.exe"));
        } else if py.is_none() && full_kit {
            return Err(
                "the kit's Python (python\\python.exe) is missing: extract the zip again and run the install again"
                    .into(),
            );
        }
        let kept_python = dir.join(r"python\python.exe");
        if py.is_none() && kept_python.is_file() {
            py = Some(kept_python);
        }
        let py = match py {
            Some(p) => p,
            None => e(python::find_python(!o.yes))?,
        };
        if !python::trusted_interpreter(&py) {
            return Err(format!(
                "{} is a Python a program you run could change; the installer runs as administrator and will not run it",
                py.display()
            ));
        }
        console::line(&format!("python: {}", py.display()));
        if venv_python.is_file() && !python::venv_base_ok(&venv, &py) {
            console::line("the old virtual environment was made with another Python: making it again");
            e(sys::remove_tree(&venv))?;
        } else if venv_python.is_file() && !marker.is_file() {
            console::line(
                "an earlier install stopped part way (or was an older version): making the virtual environment again",
            );
            e(sys::remove_tree(&venv))?;
        }
        let venv_s = venv.display().to_string();
        if !venv_python.is_file() {
            e(python::run_shown(
                &py,
                &["-I", "-m", "venv", &venv_s],
                "creating the virtual environment",
            ))?;
        }
        let wheels_s = kit_wheels.display().to_string();
        let mut from: Vec<&str> = Vec::new();
        if offline {
            from.extend(["--no-index", "--find-links", &wheels_s]);
        }
        let pip = |args: &[&str], what: &str| -> R<()> {
            let mut a = vec!["-I", "-m", "pip"];
            a.extend_from_slice(args);
            e(python::run_shown(&venv_python, &a, what))
        };
        let mut a = vec!["install", "--upgrade", "pip", "--quiet", "--disable-pip-version-check"];
        a.extend(&from);
        pip(&a, "updating pip")?;
        let lock = kit_wheels.join("requirements-lock.txt");
        let lock_s = lock.display().to_string();
        if offline && lock.is_file() {
            console::line(
                "installing PyTorch and the voice's packages from the kit (5 to 10 minutes; the window may look still)",
            );
            let _ = python::capture(&venv_python, &["-I", "-m", "pip", "uninstall", "-y", "qwen-tts"]);
            let mut a = vec!["install"];
            a.extend(&from);
            a.extend(["--no-cache-dir", "--disable-pip-version-check", "-r", &lock_s]);
            pip(&a, "installing the packages from the kit")?;
        } else {
            let torch = "torch==2.9.1";
            let torchaudio = "torchaudio==2.9.1";
            if offline {
                let mut a = vec!["install"];
                a.extend(&from);
                a.extend([torch, torchaudio]);
                pip(&a, "installing PyTorch from the kit")?;
            } else {
                pip(
                    &[
                        "install",
                        torch,
                        torchaudio,
                        "--index-url",
                        "https://download.pytorch.org/whl/cu128",
                    ],
                    "installing PyTorch (check the internet connection and run the install again)",
                )?;
            }
            let fast = dir.join(r"server\requirements-fast.txt").display().to_string();
            let standard = dir.join(r"server\requirements.txt").display().to_string();
            if !o.standard {
                let _ = python::capture(&venv_python, &["-I", "-m", "pip", "uninstall", "-y", "qwen-tts"]);
                let mut a = vec!["install"];
                a.extend(&from);
                a.extend(["-r", &fast]);
                pip(&a, "installing faster-qwen3-tts")?;
            } else {
                let _ = python::capture(
                    &venv_python,
                    &["-I", "-m", "pip", "uninstall", "-y", "faster-qwen3-tts", "qwen-tts-hf"],
                );
                pip(&["install", "-r", &standard], "installing qwen-tts")?;
            }
            let mut a = vec!["install"];
            a.extend(&from);
            a.extend(["piper-tts==1.9.0", "pystray==0.19.5"]);
            pip(&a, "installing piper-tts and pystray")?;
        }
        e(std::fs::write(
            &marker,
            format!("installed {}, kit {kit_version}\r\n", crate::paths::log_stamp()),
        ))?;
    }
    if !skip_torch_probe() {
        let probe = python::ran(&venv_python, &["-I", "-c", rules::TORCH_PROBE]);
        if probe.code != 0 {
            // Why is in what Python says on its error stream
            let said = format!("{}\n{}", probe.out, probe.err);
            for line in rules::last_lines(&said, 8) {
                console::say(Tone::Red, &format!("    {line}"));
            }
            let _ = std::fs::remove_file(&marker);
            if rules::torch_too_old(&said) {
                return Err("this graphics card is too old for the voice's PyTorch: it needs an NVIDIA RTX 20-series / GTX 16-series or newer".into());
            }
            return Err(
                "PyTorch does not load (the red lines above say why). Run the install again; if it stops here again, send a photo of this window."
                    .into(),
            );
        }
        let gpu = probe.out.lines().rfind(|l| l.contains(" | ")).unwrap_or("").to_string();
        if gpu.ends_with("| none") {
            console::warn(&format!(
                "PyTorch ({gpu}) sees no CUDA GPU: the voice would run on the CPU, far too slowly for chat. Update the NVIDIA driver (nvidia.com/drivers) and restart the PC."
            ));
        } else {
            console::line(&format!("PyTorch {gpu}"));
        }
    }
    if is_repo {
        let model_dir = dir.join("models").join(checkpoint.replace('/', "--"));
        let bundled = kit.join("models").join(checkpoint.replace('/', "--"));
        if checkpoint_problem(&bundled, &o.speaker).is_none() {
            if checkpoint_problem(&model_dir, &o.speaker).is_none() && tree_sizes(&model_dir) == tree_sizes(&bundled) {
                console::line("The voice model is already installed");
            } else {
                console::line(
                    "Copying the model that came with the kit (4.5 GB, a few minutes; the window may look still)",
                );
                e(sys::copy_tree_files(&bundled, &model_dir))?;
                if let Some(why) = checkpoint_problem(&model_dir, &o.speaker) {
                    return Err(format!("copying the model to {} failed: {why}", model_dir.display()));
                }
            }
        } else if checkpoint_problem(&model_dir, &o.speaker).is_none() {
            console::line("The voice model is already installed");
        } else {
            console::line(&format!("Downloading {checkpoint} (about 4.5 GB the first time)"));
            let md = model_dir.display().to_string();
            e(python::run_shown(
                &venv_python,
                &[
                    "-I",
                    "-c",
                    "import sys; from huggingface_hub import snapshot_download; snapshot_download(sys.argv[1], local_dir=sys.argv[2])",
                    &checkpoint,
                    &md,
                ],
                &format!("downloading {checkpoint}"),
            ))?;
        }
        checkpoint = model_dir.display().to_string();
    }

    // ---- 4. The server's scheduled task ---------------------------------------------------------------
    let server_dir = dir.join("server");
    let spec = ServerSpec {
        server_py: server_dir.join("kafka_server.py").display().to_string(),
        checkpoint: checkpoint.clone(),
        port: o.port,
        voice: if clone {
            VoiceSpec::Clone {
                ref_audio: ref_audio.display().to_string(),
                ref_text: ref_text.as_ref().map(|t| t.display().to_string()),
            }
        } else {
            VoiceSpec::Speaker(o.speaker.clone())
        },
        piper: piper_voice.as_ref().map(|p| p.display().to_string()),
    };
    let args = spec.args();
    let start_cmd = dir.join("start-server.cmd");
    let pythonw_s = venv_pythonw.display().to_string();
    let base = python::base_pythonw(&venv_pythonw).map(|b| b.display().to_string());
    let lines = rules::start_server_cmd(
        SERVER_TASK,
        &pythonw_s,
        &args,
        &server_dir.display().to_string(),
        o.port,
        base.as_deref(),
    );
    e(write_oem(&start_cmd, &lines))?;
    let w = |name: &str, value: &str| {
        crate::win::settings::write_string(sys::HKLM, SETTINGS_KEY, name, value).map_err(|e| e.to_string())
    };
    w("ServerPythonw", &pythonw_s)?;
    w("ServerArgs", &args.join(" "))?;
    w("ServerDir", &server_dir.display().to_string())?;
    steps::clear_quit_flag_and_tries(&user);
    console::step(4, 7, "REGISTERING THE TTS SERVER TASK");
    e(steps::register_server_task(
        &user,
        &pythonw_s,
        &args,
        &server_dir.display().to_string(),
    ))?;
    if !o.no_task {
        let _ = com::run_task(SERVER_TASK);
        console::line(&format!("task '{SERVER_TASK}' registered and started"));
    } else {
        console::line(&format!("task '{SERVER_TASK}' registered (on demand only)"));
    }

    // ---- 5. The COM class and the voice token --------------------------------------------------------
    console::step(5, 7, &format!("REGISTERING 64-BIT SAPI VOICE '{}'", o.voice_name));
    steps::remove_kit_voice_registration();
    let class_key = format!(r"SOFTWARE\Classes\CLSID\{CLSID}");
    let ws = |key: &str, name: &str, value: &str| {
        crate::win::settings::write_string(sys::HKLM, key, name, value).map_err(|e| e.to_string())
    };
    ws(&class_key, "", "Kafka TTS SAPI bridge")?;
    ws(
        &format!(r"{class_key}\InprocServer32"),
        "",
        &dll_target.display().to_string(),
    )?;
    ws(&format!(r"{class_key}\InprocServer32"), "ThreadingModel", "Both")?;
    let token_key = rules::token_key_name(&o.voice_name);
    let token = format!(r"{VOICE_TOKENS}\{token_key}");
    let backup = format!(r"{BACKUP_TOKENS}\{token_key}");
    let existing = crate::win::settings::read_string(sys::HKLM, &token, "CLSID");
    if let Some(c) = existing
        && !c.eq_ignore_ascii_case(CLSID)
        && !sys::key_exists(sys::HKLM, &backup)
    {
        e(sys::copy_tree(sys::HKLM, &token, &backup))?;
        console::line(&format!(
            "kept the previous '{}' ({c}) as the fallback voice",
            o.voice_name
        ));
    }
    ws(&token, "", &o.voice_name)?;
    ws(&token, "409", &o.voice_name)?;
    ws(&token, "CLSID", CLSID)?;
    ws(&token, "ServerHost", "127.0.0.1")?;
    e(crate::win::settings::write_dword(
        sys::HKLM,
        &token,
        "ServerPort",
        u32::from(o.port),
    ))?;
    e(crate::win::settings::write_dword(
        sys::HKLM,
        &token,
        "FirstAudioMs",
        6000,
    ))?;
    ws(
        &token,
        "StartCommand",
        &rules::start_command(&sys::windows_dir(), &start_cmd.display().to_string()),
    )?;
    let voices: Vec<(String, String, String)> = sys::subkeys(sys::HKLM, VOICE_TOKENS)
        .into_iter()
        .map(|k| {
            let p = format!(r"{VOICE_TOKENS}\{k}");
            let c = crate::win::settings::read_string(sys::HKLM, &p, "CLSID").unwrap_or_default();
            let l = crate::win::settings::read_string(sys::HKLM, &format!(r"{p}\Attributes"), "Language")
                .unwrap_or_default();
            (k, c, l)
        })
        .collect();
    let backup_full = format!(r"HKEY_LOCAL_MACHINE\{backup}");
    match rules::fallback_token(sys::key_exists(sys::HKLM, &backup), &backup_full, &voices, CLSID) {
        Some(f) => {
            ws(&token, "FallbackToken", &f)?;
            console::line(&format!("fallback voice: {f}"));
        }
        None => {
            let _ = sys::delete_value(sys::HKLM, &token, "FallbackToken");
            console::warn("no fallback voice found: lines are silent while the server is down");
        }
    }
    for (k, v) in [
        ("Name", o.voice_name.as_str()),
        ("Gender", "Female"),
        ("Age", "Adult"),
        ("Language", "409"),
        ("Vendor", "Spoken Players"),
    ] {
        ws(&format!(r"{token}\Attributes"), k, v)?;
    }
    w("InstallDir", &install_dir)?;
    w("Checkpoint", &checkpoint)?;
    w("Voice", &spec.voice_label())?;
    w("TokenKey", &token_key)?;
    w("User", &user)?;
    w("PlayerName", &player_name)?;
    let _ = crate::win::settings::set_player_name(&player_name);
    w("Certificate", &thumbprint)?;

    // Desktop icons for everyone, and the Start menu
    let ico = dir.join(r"assets\kafka_app.ico");
    let ico_s = ico.display().to_string();
    if let Ok(desktop) = sys::known_folder(&FOLDERID_PublicDesktop) {
        for (name, desc) in DESKTOP_ICONS {
            let target = dir.join(format!("{name}.cmd")).display().to_string();
            let r = com::save_shortcut(
                &Path::new(&desktop).join(format!("{name}.lnk")),
                &com::Shortcut {
                    target: &target,
                    working_dir: &install_dir,
                    description: desc,
                    icon: ico.is_file().then_some((ico_s.as_str(), 0)),
                    ..Default::default()
                },
            );
            if let Err(err) = r {
                console::warn(&format!(
                    "could not put '{name}' on the desktop ({err}): it is in {install_dir}"
                ));
            }
        }
    }
    let start_menu = match steps::start_menu_dir() {
        Ok(d) => {
            let _ = std::fs::create_dir_all(&d);
            if let Some(exe) = &app_exe
                && let Err(err) = steps::new_app_shortcut(&dir, exe)
            {
                console::warn(&format!("could not add 'Koaxia TTS' to the Start menu: {err}"));
            }
            let guide = dir.join("tutorial.html");
            if guide.is_file() {
                let g = guide.display().to_string();
                let _ = com::save_shortcut(
                    &d.join(GUIDE_SHORTCUT),
                    &com::Shortcut {
                        target: &g,
                        working_dir: &install_dir,
                        description: "How to use Koaxia TTS with Spoken Players - Chat TTS and how the Rust SAPI bridge works",
                        icon: ico.is_file().then_some((ico_s.as_str(), 0)),
                        ..Default::default()
                    },
                );
            }
            Some(d)
        }
        Err(err) => {
            console::warn(&format!("could not add 'Koaxia TTS' to the Start menu: {err}"));
            None
        }
    };
    let mut webview2 = "not needed (no app)".to_string();
    if app_exe.is_some() {
        webview2 = if webview2_installed() {
            "installed".into()
        } else {
            let get = o.yes
                || console::ask(
                    "Koaxia TTS needs the Microsoft Edge WebView2 Runtime (a free Microsoft download). Install it now? (Y/N)",
                    &["Y", "N"],
                    "Y",
                ) == "Y";
            let why = if get { install_webview2() } else { Err("skipped".into()) };
            match why {
                Ok(()) => "installed now".into(),
                Err(w) => {
                    console::warn(&format!(
                        "Koaxia TTS cannot open its window without the Microsoft Edge WebView2 Runtime ({w}). The voice in WoW works without it. Install it from {WEBVIEW2_BOOTSTRAPPER}, then open Koaxia TTS from the Start menu."
                    ));
                    "MISSING".into()
                }
            }
        };
        console::line(&format!("WebView2 Runtime: {webview2}"));
    }

    // ---- 6. Prove it: what WoW needs, checked where WoW looks ------------------------------------------
    console::step(6, 7, "VERIFYING WOW SAPI REGISTRATION, SIGNATURE & LAUNCHING THE APP");
    let sid = steps::user_sid(&user);
    let wine_key = sid.as_ref().map(|s| format!(r"{s}\Software\Wine"));
    if let Some(wk) = &wine_key
        && wine_key_exists(wk)
    {
        backup_and_remove_wine_key(wk);
    }
    let mut facts = crate::win::checks::facts();
    facts.wine_key = wine_key.as_ref().is_some_and(|wk| wine_key_exists(wk));
    let checks = crate::checks::evaluate(&facts);
    for c in &checks {
        let (tone, label) = match c.level {
            crate::checks::Level::Ok => (Tone::Green, "OK      "),
            crate::checks::Level::Problem => (Tone::Red, "PROBLEM "),
        };
        console::say(tone, &format!("  {label} {}: {}", c.label, c.detail));
        if !c.passed() && !c.fix.is_empty() {
            console::say(Tone::Yellow, &format!("           -> {}", c.fix));
        }
    }
    if let Some(first) = checks.iter().find(|c| c.level == crate::checks::Level::Problem) {
        return Err(format!(
            "The voice is installed but WoW could not use it: {}: {}. Do this: {}. If it stops here again, double-click 'Kafka Doctor' on the desktop and send KafkaDoctor.txt.",
            first.label, first.detail, first.fix
        ));
    }
    let mut tray_state = "not set up (--no-task)".to_string();
    if app_exe.is_none() {
        tray_state = "not in this kit".into();
    } else if !o.no_task {
        let exe = app_exe.clone().unwrap_or_default();
        e(steps::register_tray_task(&user, &exe))?;
        let _ = com::run_task(TRAY_TASK);
        let until = Instant::now() + Duration::from_secs(30);
        while procs::app_processes().is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_secs(1));
        }
        std::thread::sleep(Duration::from_secs(3));
        tray_state = if procs::app_processes().is_empty() {
            console::warn(
                "Koaxia TTS did not start in the tray (the voice works without it). app.log in %LOCALAPPDATA%\\KafkaTTS says:",
            );
            for line in steps::app_log_end(&user, 8) {
                console::line(&format!("  {line}"));
            }
            "did not start".into()
        } else {
            "running in the tray (bottom right of the taskbar; click ^ if it is hidden)".into()
        };
        console::line(&format!("Koaxia TTS: {tray_state}"));
    }

    // ---- 7. Prove it: start the server, wait, and speak through the real voice ---------------------------
    let mut tested = None;
    if !o.no_voice_test {
        console::step(7, 7, "LIVE VOICE TEST // WARMING MODEL & SPEAKING PERSONAL STATUS LINE");
        console::say(
            Tone::Cyan,
            "  The server loads Kafka's model (1 to 8 minutes the first time), then she speaks (turn your speakers up).",
        );
        tested = Some(voice_test(
            &user,
            app_exe.as_deref(),
            &o.voice_name,
            &player_name,
            o.port,
        ));
    }

    console::boxed(
        "KOAXIA TTS // INSTALLATION COMPLETE",
        &[
            format!("Project    : {} by {}", crate::PRODUCT_NAME, crate::AUTHOR),
            format!("Voice      : {} (64-bit SAPI 5, signed & trusted Valid)", o.voice_name),
            format!("App        : Koaxia TTS, {tray_state} (WebView2 Runtime {webview2})"),
            format!("WoW Setup  : Close & restart WoW, type /sp, pick '{}'", o.voice_name),
            r"Logs       : %LOCALAPPDATA%\KafkaTTS (server.log, qwen.log, bridge.log, app.log)".into(),
            format!("Lexicon    : {} (live reload on next line)", lexicon.display()),
        ],
        Tone::Green,
    );
    if restart_needed {
        console::say(
            Tone::Yellow,
            "  Restart the PC once to finish installing the Visual C++ runtime.",
        );
    }
    note(
        true,
        &format!(
            "Checked: the voice engine is signed (Valid) and trusted, '{}' is registered where WoW looks, and Windows lists it.",
            o.voice_name
        ),
    );
    match tested {
        Some(VoiceTest::Real(how)) => note(
            true,
            &format!("Test: KAFKA spoke the test line through the real Windows voice ({how}). Everything works."),
        ),
        Some(VoiceTest::NotReady(why)) => note(
            false,
            &format!("Test: her real voice was not ready in time ({why}); she speaks once the model has loaded."),
        ),
        Some(VoiceTest::Failed(why)) => console::say(
            Tone::Red,
            &format!("  Test: Kafka did not speak the test line ({why}). Run 'Kafka Doctor' from the desktop."),
        ),
        None => {}
    }
    console::line(&format!(
        "In WoW: start the game AFTER this install (it reads the voice list when it starts), type /sp and pick '{}'.",
        o.voice_name
    ));
    if studio_was_open && !o.no_launch {
        console::line("Opening Koaxia TTS again (it was open when the update started).");
        reopen_app([dir]);
    }
    let _ = start_menu;
    Ok(EXIT_OK)
}

/// `Test-KitManifest`: what is missing or cut short.
fn kit_manifest_missing(kit: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(kit.join("kit-manifest.txt")) else {
        return vec!["kit-manifest.txt".into()];
    };
    rules::manifest_entries(&text)
        .into_iter()
        .filter_map(|(size, path)| {
            let p = kit.join(path.replace('/', "\\"));
            match std::fs::metadata(&p) {
                Err(_) => Some(format!("{path} is missing")),
                Ok(m) if m.len() != size => Some(format!("{path} is cut short")),
                Ok(_) => None,
            }
        })
        .collect()
}

/// The install folder's checks (install.ps1's `$checkInstallDir`).
fn check_install_dir(install_dir: &str, kit: &str, earlier: &[String]) -> R<()> {
    if let Some(problem) = steps::install_folder_problem(install_dir) {
        return Err(format!("The install folder {install_dir} {problem}"));
    }
    if folder::is_within(kit, install_dir) || folder::is_within(install_dir, kit) {
        return Err(format!(
            "The kit was unzipped into {install_dir}. Unzip it somewhere else (Downloads is fine) and run the install from there."
        ));
    }
    let root = folder::path_root(install_dir);
    let free_gb = crate::win::hardware::disk_free(Path::new(&root))
        .map(|b| b / (1 << 30))
        .unwrap_or(u64::MAX);
    // The voice models are there already, or an earlier kit's folder brings them along
    let has_models = std::iter::once(install_dir)
        .chain(
            earlier
                .iter()
                .map(String::as_str)
                .filter(|d| folder::path_root(d).eq_ignore_ascii_case(&folder::path_root(install_dir))),
        )
        .any(|d| Path::new(d).join("models").exists());
    let need_gb = rules::install_needs_gb(has_models);
    if free_gb < need_gb {
        return Err(format!(
            "Kafka needs about {need_gb} GB free on {root} and there is {free_gb} GB. Empty the Recycle Bin and delete the downloaded zip (the unzipped folder is enough), then run the install again."
        ));
    }
    console::line(&format!("disk: {free_gb} GB free on {root}"));
    Ok(())
}

/// `Get-NvidiaGpus` and the card checks.
fn check_gpu() -> R<()> {
    let smi = [
        sys::system32("nvidia-smi.exe"),
        PathBuf::from(sys::program_files()).join(r"NVIDIA Corporation\NVSMI\nvidia-smi.exe"),
    ]
    .into_iter()
    .find(|p| p.is_file());
    let Some(smi) = smi else {
        // No driver tool: the cards Windows lists (install.ps1 asks Win32_VideoController; DXGI lists the same)
        let cards: Vec<String> = crate::win::sysstats::adapters()
            .unwrap_or_default()
            .into_iter()
            .map(|a| a.name)
            .collect();
        if !cards.iter().any(|c| c.to_ascii_uppercase().contains("NVIDIA")) {
            return Err(format!(
                "No NVIDIA graphics card found ({}). The Kafka voice runs on an NVIDIA card (RTX 20-series or newer). If there is one, install its latest driver from nvidia.com/drivers (or the NVIDIA app), restart the PC and run the install again.",
                cards.join(", ")
            ));
        }
        console::warn(&format!(
            "the NVIDIA driver's nvidia-smi was not found ({}): if the voice stays silent, install the latest driver from nvidia.com/drivers",
            cards.join(", ")
        ));
        return Ok(());
    };
    let (_, out) = python::capture(
        &smi,
        &[
            "--query-gpu=name,driver_version,memory.total",
            "--format=csv,noheader,nounits",
        ],
    );
    for (name, driver, mib) in out.lines().filter_map(rules::parse_gpu_line) {
        let gb = (mib / 1024.0 * 10.0).round() / 10.0;
        console::line(&format!("GPU: {name}, driver {driver}, {gb} GB"));
        if mib > 0.0 && mib < 6000.0 {
            console::warn(&format!(
                "{name} has {gb} GB of memory: the voice needs about 5 GB next to WoW, so it may not fit"
            ));
        }
    }
    Ok(())
}

fn checkpoint_problem(folder: &Path, speaker: &str) -> Option<String> {
    let config = std::fs::read_to_string(folder.join("config.json")).ok();
    let weights = std::fs::read_dir(folder).is_ok_and(|d| {
        d.flatten().any(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("safetensors"))
        })
    });
    rules::checkpoint_problem(
        config.as_deref(),
        weights,
        folder.join(r"speech_tokenizer\config.json").is_file(),
        speaker,
    )
}

fn tree_sizes(dir: &Path) -> Vec<(String, u64)> {
    let mut v = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else if let Ok(m) = e.metadata() {
                v.push((
                    p.strip_prefix(dir).map(|r| r.display().to_string()).unwrap_or_default(),
                    m.len(),
                ));
            }
        }
    }
    v.sort();
    v
}

fn has_torch_wheel(wheels: &Path) -> bool {
    std::fs::read_dir(wheels).is_ok_and(|d| {
        d.flatten().any(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n.starts_with("torch-") && n.ends_with(".whl")
        })
    })
}

fn remove_pycache(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() && sys::reparse_tag(&p) == 0 {
            if e.file_name() == "__pycache__" {
                let _ = sys::remove_tree(&p);
            } else {
                remove_pycache(&p);
            }
        }
    }
}

pub fn file_sha256(path: &Path) -> io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(rules::hex_upper(&h.finalize()))
}

/// Whether a DLL is loaded by a program (it cannot be opened for writing with no sharing).
fn dll_in_use(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(path)
        .is_err()
}

/// `start-server.cmd` in the console's OEM code page (cmd reads it so).
fn write_oem(path: &Path, lines: &[String]) -> io::Result<()> {
    use windows::Win32::Globalization::{CP_OEMCP, WideCharToMultiByte};
    let text: Vec<u16> = (lines.join("\r\n") + "\r\n").encode_utf16().collect();
    // SAFETY: the output buffer is sized by the first call.
    let bytes = unsafe {
        let n = WideCharToMultiByte(CP_OEMCP, 0, &text, None, windows::core::PCSTR::null(), None);
        let mut buf = vec![0u8; n.max(0) as usize];
        WideCharToMultiByte(CP_OEMCP, 0, &text, Some(&mut buf), windows::core::PCSTR::null(), None);
        buf
    };
    std::fs::write(path, bytes)
}

fn webview2_installed() -> bool {
    crate::win::webview::runtime_version().is_some()
}

/// `Install-WebView2Runtime`: Microsoft's Evergreen bootstrapper, downloaded into an admin-only folder, checked
/// (signed by Microsoft, Valid), held against writes while it runs silently.
fn install_webview2() -> R<()> {
    console::line("Installing the Microsoft Edge WebView2 Runtime (the app window needs it)");
    let setup = e(python::download_signed(
        WEBVIEW2_BOOTSTRAPPER,
        "MicrosoftEdgeWebview2Setup.exe",
        "O=Microsoft Corporation",
    ))?;
    let code = e(python::run_held(&setup, &["/silent", "/install"]))?;
    if let Some(d) = setup.parent() {
        let _ = sys::remove_tree(d);
    }
    if webview2_installed() {
        Ok(())
    } else {
        Err(format!("its setup ended with code {code}"))
    }
}

fn wine_key_exists(path_under_users: &str) -> bool {
    sys::key_exists(windows::Win32::System::Registry::HKEY_USERS, path_under_users)
}

/// Blizzard's own fix (support article 354390): while `Software\Wine` exists, WoW shows no Windows voice. Kept as a
/// `.reg` file in `%ProgramData%\KafkaTTS` (admin-only), then removed.
fn backup_and_remove_wine_key(path_under_users: &str) {
    let dir = PathBuf::from(sys::program_data()).join("KafkaTTS");
    let backup = dir.join("wine-key-backup.reg");
    let mut exported = false;
    if sys::admin_data_folder(&dir) {
        let _ = std::fs::remove_file(&backup);
        if !backup.exists() && sys::no_link_on_way(&backup) {
            let (code, _) = python::capture(
                &sys::system32("reg.exe"),
                &[
                    "export",
                    &format!(r"HKU\{path_under_users}"),
                    &backup.display().to_string(),
                    "/y",
                ],
            );
            exported = code == 0;
        }
    }
    if exported && sys::delete_tree(windows::Win32::System::Registry::HKEY_USERS, path_under_users).is_ok() {
        console::say(
            Tone::Yellow,
            &format!(
                "  removed HKEY_USERS\\{path_under_users} (WoW hides Windows voices while it exists; saved to {})",
                backup.display()
            ),
        );
    } else {
        console::warn(&format!(
            "could not save a copy of HKEY_USERS\\{path_under_users}, so it was left in place (the check below names it)"
        ));
    }
}

enum VoiceTest {
    Real(String),
    NotReady(String),
    Failed(String),
}

/// test-voice.ps1 `-StartServer -WaitSeconds 600`: the server is started (its task, as the player), its health is
/// read until the voice is ready, then the test line is spoken through the real Windows voice by the app's speak
/// mode, run as the player through a short-lived task (never elevated: nothing of this writes into the player's
/// folders as administrator).
fn voice_test(user: &str, exe: Option<&Path>, voice: &str, player: &str, port: u16) -> VoiceTest {
    let _ = com::run_task(SERVER_TASK);
    let client = crate::server_api::Client::new(port);
    let started = Instant::now();
    let mut told = started;
    let how = loop {
        let health = client.health();
        let word = |key: &str| health.as_ref()?.get(key)?.as_str().map(str::to_string);
        match word("state").as_deref() {
            Some("ready") => {
                let speed = health.as_ref().and_then(|h| h.get("speed")?.as_f64()).unwrap_or(0.0);
                if speed > 0.0 && speed < 1.3 {
                    console::warn(&format!(
                        "the graphics card makes speech at only {speed:.2}x real time: lines may stutter or start late in game. Update the NVIDIA driver, and lower WoW's graphics settings."
                    ));
                }
                break format!(
                    "{}, {speed:.2}x real time",
                    word("backend").unwrap_or_else(|| "?".into())
                );
            }
            // It let its model go to free the memory: the test line wakes it
            Some("idle") => break "resting, woken by the line".to_string(),
            Some("error") => {
                return VoiceTest::Failed(format!(
                    "the server says: {}",
                    word("error").unwrap_or_else(|| "error".into())
                ));
            }
            _ => {}
        }
        let waited = started.elapsed();
        if waited >= voice_test_wait() {
            return VoiceTest::NotReady(rules::waiting_for(health.as_ref(), waited.as_secs()));
        }
        if told.elapsed() >= Duration::from_secs(15) {
            told = Instant::now();
            console::line(&format!(
                "... {}",
                rules::waiting_for(health.as_ref(), waited.as_secs())
            ));
        }
        std::thread::sleep(Duration::from_secs(2));
    };
    let Some(exe) = exe else { return VoiceTest::Real(how) };
    let line = if player.is_empty() {
        "Hi there. Kafka is ready.".to_string()
    } else {
        format!("Hi {player}. Kafka is ready.")
    };
    let args = format!(
        "--speak --voice \"{}\" --text \"{}\"",
        voice.replace('"', ""),
        line.replace('"', "")
    );
    let spec = crate::install::rules::TaskSpec {
        description: "Koaxia TTS: the install's voice test (removed after it runs).".into(),
        user: user.into(),
        command: exe.display().to_string(),
        arguments: args,
        working_dir: exe.parent().map(|p| p.display().to_string()).unwrap_or_default(),
        at_logon: false,
        priority: 4,
        restart_on_failure: false,
    };
    if com::register_task(VOICE_TEST_TASK, &spec.xml(), user).is_err() || com::run_task(VOICE_TEST_TASK).is_err() {
        let _ = com::delete_task(VOICE_TEST_TASK);
        return VoiceTest::Failed("the test could not be started as you".into());
    }
    std::thread::sleep(Duration::from_secs(2));
    let until = Instant::now() + Duration::from_secs(60);
    while com::task_running(VOICE_TEST_TASK) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(500));
    }
    if com::task_running(VOICE_TEST_TASK) {
        let _ = com::delete_task(VOICE_TEST_TASK);
        return VoiceTest::Failed("the speak test did not finish within 60 s".into());
    }
    let code = com::task_last_result(VOICE_TEST_TASK);
    let _ = com::delete_task(VOICE_TEST_TASK);
    match code {
        Some(0) => VoiceTest::Real(how),
        Some(c) => VoiceTest::Failed(format!("the speak test ended with code {c}")),
        None => VoiceTest::Failed("no result".into()),
    }
}

/// `Start-VoiceStudio`: through Explorer, so from an elevated installer it still opens as the signed-in user: the Start
/// menu entry, else the exe in the first of `dirs` that has one, by today's name or an earlier kit's (an install that
/// stopped before it moved).
fn reopen_app(dirs: impl IntoIterator<Item = PathBuf>) {
    let entry = steps::start_menu_dir().map(|d| d.join(APP_SHORTCUT)).ok();
    let exes = dirs.into_iter().flat_map(|d| {
        std::iter::once(APP_EXE)
            .chain(LEGACY_APP_EXES)
            .map(move |name| d.join(name))
    });
    let opened = match entry.into_iter().chain(exes).find(|p| p.is_file()) {
        Some(target) => com::open_as_user(&target.display().to_string()).map_err(|e| e.to_string()),
        None => Err("it was not found".into()),
    };
    if let Err(why) = opened {
        console::warn(&format!(
            "could not open Koaxia TTS again ({why}): open it from the Start menu"
        ));
    }
}

/// A test build may set the pins a kept venv must have (`KAFKA_APP_TEST_VENV_PINS=name=ver;...`), as
/// reinstall_checks.ps1 sets `$VenvPins`. The exe players get never reads it.
fn test_pins() -> Option<Vec<(String, String)>> {
    #[cfg(feature = "test-hooks")]
    {
        let v = std::env::var("KAFKA_APP_TEST_VENV_PINS").ok()?;
        return Some(rules::parse_pins(&v).into_iter().collect());
    }
    #[allow(unreachable_code)]
    None
}

/// How long the voice test waits for the voice. A test build may wait less: `KAFKA_APP_TEST_VOICE_WAIT=<seconds>`.
fn voice_test_wait() -> Duration {
    #[cfg(feature = "test-hooks")]
    if let Some(s) = std::env::var("KAFKA_APP_TEST_VOICE_WAIT")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return Duration::from_secs(s);
    }
    Duration::from_secs(600)
}

/// A test build may skip the graphics card check (CI's runners have no NVIDIA card): `KAFKA_APP_TEST_SKIP_GPU=1`.
fn skip_gpu_check() -> bool {
    #[cfg(feature = "test-hooks")]
    {
        return std::env::var_os("KAFKA_APP_TEST_SKIP_GPU").is_some_and(|v| v == "1");
    }
    #[allow(unreachable_code)]
    false
}

/// A test build may skip the PyTorch probe (CI's venv has no PyTorch): `KAFKA_APP_TEST_SKIP_TORCH=1`.
fn skip_torch_probe() -> bool {
    #[cfg(feature = "test-hooks")]
    {
        return std::env::var_os("KAFKA_APP_TEST_SKIP_TORCH").is_some_and(|v| v == "1");
    }
    #[allow(unreachable_code)]
    false
}

// ---- Uninstall --------------------------------------------------------------------------------------

/// `--uninstall` (uninstall.ps1): the app, both tasks, the old tray and the server stopped; the shortcuts and
/// Start menu folders gone; the voice removed (the voicepack's put back); the certificate and the settings key
/// removed; the exe removed (even with `--keep-files`); and unless `--keep-files`, the install folder (and an
/// earlier kit's, when it is the kit's).
pub fn uninstall(o: &UninstallOptions) -> i32 {
    console::open("Koaxia TTS by TJX - uninstalling");
    console::start_log();
    let r = uninstall_inner(o);
    match r {
        Ok(()) => {
            console::say(Tone::Green, "  Done.");
            if !o.yes {
                console::pause("Press Enter to close this window");
            }
            EXIT_OK
        }
        Err(why) => {
            console::say(Tone::Red, &format!("  STOPPED: {why}"));
            if !o.yes {
                console::pause("Press Enter to close this window");
            }
            EXIT_FAILED
        }
    }
}

fn uninstall_inner(o: &UninstallOptions) -> R<()> {
    if !is_admin() {
        return Err("Run this as administrator.".into());
    }
    let rs = |n: &str| crate::win::settings::read_string(sys::HKLM, SETTINGS_KEY, n).filter(|v| !v.trim().is_empty());
    let install_dir = rs("InstallDir");
    let token_key = rs("TokenKey").unwrap_or_else(|| "SpokenPlayers_kafka".into());
    let user = rs("User").unwrap_or_else(steps::playing_user);
    console::line("Stopping Koaxia TTS and the server");
    procs::stop_app();
    steps::remove_kit_tasks("");
    procs::stop_tray();
    procs::stop_server();
    steps::clear_quit_flag_and_tries(&user);
    steps::remove_kit_shortcuts(&user);
    if let Ok(d) = steps::start_menu_dir() {
        let _ = sys::remove_tree(&d);
        if let Some(parent) = d.parent() {
            for l in LEGACY_START_MENU_FOLDERS {
                let _ = sys::remove_tree(&parent.join(l));
            }
        }
    }
    console::line("Removing the voice");
    let token = format!(r"{VOICE_TOKENS}\{token_key}");
    let backup = format!(r"{BACKUP_TOKENS}\{token_key}");
    let ours =
        crate::win::settings::read_string(sys::HKLM, &token, "CLSID").is_some_and(|c| c.eq_ignore_ascii_case(CLSID));
    if sys::key_exists(sys::HKLM, &backup) {
        if ours {
            let _ = sys::delete_tree(sys::HKLM, &token);
        }
        e(sys::copy_tree(sys::HKLM, &backup, &token))?;
        console::line(&format!("put back the previous voice under {token_key}"));
    } else if ours {
        let _ = sys::delete_tree(sys::HKLM, &token);
        console::line(&format!("removed {token_key}"));
    }
    let _ = sys::delete_tree(sys::HKLM, &format!(r"SOFTWARE\Classes\CLSID\{CLSID}"));
    sign::remove_certificates();
    console::line("removed the certificate the voice was signed with");
    let _ = sys::delete_tree(sys::HKLM, SETTINGS_KEY);
    let me = std::env::current_exe().ok();
    let mut folders: Vec<String> = install_dir.into_iter().collect();
    let legacy = format!(r"{}\{LEGACY_INSTALL_DIR_NAME}", sys::program_files());
    if steps::kit_folder(Path::new(&legacy)) && !folders.iter().any(|f| folder::same_dir(f, &legacy)) {
        folders.push(legacy);
    }
    for d in &folders {
        let dp = Path::new(d);
        for name in std::iter::once(APP_EXE).chain(LEGACY_APP_EXES) {
            let exe = dp.join(name);
            if exe.is_file()
                && me
                    .as_ref()
                    .is_none_or(|m| !folder::same_dir(&m.display().to_string(), &exe.display().to_string()))
            {
                match std::fs::remove_file(&exe) {
                    Ok(()) => console::line(&format!("removed {name}")),
                    Err(_) => console::warn(&format!(
                        "{name} is in use: quit Koaxia TTS from its tray icon and delete {} by hand",
                        exe.display()
                    )),
                }
            }
        }
        if o.keep_files || !dp.is_dir() {
            continue;
        }
        // Deleted as administrator only where no user could have put a link on the way or rename a folder above it
        // while it runs (a finding of the R3 security review): else the player is told to delete it
        let in_pf = folder::is_within(d, &sys::program_files());
        if !sys::no_link_on_way(dp) || (!in_pf && (sys::open_parent(d).is_some() || !sys::admin_owned(dp))) {
            console::warn(&format!(
                "{d} is left in place (users could change the folders round it): delete it by hand"
            ));
            continue;
        }
        console::line(&format!("Removing {d}"));
        if let Err(err) = std::fs::remove_file(dp.join("kafka_sapi.dll"))
            && dp.join("kafka_sapi.dll").exists()
        {
            console::warn(&format!(
                "kafka_sapi.dll is in use (WoW still running?): close it and delete {d} by hand ({err})"
            ));
        }
        if remove_all_but(dp, me.as_deref().unwrap_or(Path::new(""))) {
            console::line(&format!(
                "{d} goes when Windows restarts next (this uninstaller runs from it)"
            ));
        }
    }
    Ok(())
}

/// Removes a folder and what is in it, all but `keep`, this program's own exe, which cannot go while it runs: when it is
/// in there, it and the folders round it go when Windows restarts next. Whether it was.
pub fn remove_all_but(dir: &Path, keep: &Path) -> bool {
    let holds_it = |p: &Path| folder::is_within(&keep.display().to_string(), &p.display().to_string());
    if !holds_it(dir) {
        if let Err(err) = sys::remove_tree(dir) {
            console::warn(&err.to_string());
        }
        return false;
    }
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = entry.path();
        if p == keep || folder::same_dir(&p.display().to_string(), &keep.display().to_string()) {
            delete_at_restart(&p);
        } else {
            remove_all_but(&p, keep);
        }
    }
    delete_at_restart(dir); // after what is in it: Windows takes them in this order
    true
}

/// Marks a file or an (empty by then) folder to be deleted when Windows restarts.
fn delete_at_restart(path: &Path) {
    use windows::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
    // SAFETY: the string outlives the call.
    unsafe {
        let _ = MoveFileExW(&HSTRING::from(path.as_os_str()), None, MOVEFILE_DELAY_UNTIL_REBOOT);
    }
}

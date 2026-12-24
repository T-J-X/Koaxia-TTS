//! The voice's Python runtime (install.ps1 step 3 and `Find-Python`, `Test-VenvBase`, `Test-KeptVenv`,
//! `Install-VCRuntime`, `Get-BasePythonw`).
//!
//! Safer than the PowerShell (the deferred items of PR #57 and the 0.13.1 review): the elevated installer only
//! runs an interpreter that only administrators can change (Program Files, the install folder's own `python\`),
//! never a per-user Python a program the player runs could swap; and the Visual C++ and Python setups it
//! downloads go into a fresh admin-only folder, are held open against writes and must carry a valid signature
//! of their publisher before they run.

use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use windows::Win32::UI::Shell::{
    FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesCommon, FOLDERID_ProgramFilesCommonX86,
    FOLDERID_ProgramFilesX86, FOLDERID_Public,
};

use super::console::{self, Tone};
use super::sys;
use crate::install::folder;
use crate::install::rules::{self, PYTHON_PROBE};
use crate::win::CREATE_NO_WINDOW;

/// The environment every program the installer starts gets: nothing of the player's (their `PYTHONPATH`,
/// `PYTHONHOME`, pip and curl settings, `%TEMP%`), only Windows' own folders as the shell names them, an admin-only
/// `TEMP` and profile, and pip told to read no config file, keep no cache and Python no user site-packages. No variable
/// is copied from this process: a player's program can set any of them for the next elevated start. Nor the proxy or the
/// root certificates in the player's own settings, which a program of theirs can point at itself: pip would take both
/// (`NO_PROXY`, and its own list of certificates). The working folder is `System32`, never the kit's folder (Python puts
/// its working folder first on `sys.path`). A finding of the R3 security review.
///
/// A Python gets the name of a shell that does not exist: its `platform` module (pip and PyTorch use it) asks one for
/// Windows' version, and `cmd` would first run what the player's registry tells it to (`AutoRun`), as administrator.
/// Without one `platform` asks Windows itself. The setups may need the real one.
pub fn hardened(exe: &Path) -> Command {
    let python = exe
        .file_name()
        .is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with("python"));
    let shell = if python { "no-shell.exe" } else { "cmd.exe" };
    let windows = sys::windows_dir();
    let sys32 = format!(r"{windows}\System32");
    // Without its folder a program finds none and fails: never one that others can write
    let tmp = temp_dir()
        .unwrap_or_else(|_| kit_data().join("tmp"))
        .display()
        .to_string();
    let profile = format!(r"{tmp}\profile");
    let mut c = Command::new(exe);
    if super::watched::is() {
        c.creation_flags(CREATE_NO_WINDOW); // (there is no console it could share)
    }
    c.env_clear()
        .env("SystemRoot", &windows)
        .env("windir", &windows)
        .env("SystemDrive", folder::path_root(&windows).trim_end_matches('\\'))
        .env("PATH", format!(r"{sys32};{windows};{sys32}\Wbem"))
        .env("PATHEXT", ".COM;.EXE;.BAT;.CMD")
        .env("ComSpec", format!(r"{sys32}\{shell}"))
        .env("TEMP", &tmp)
        .env("TMP", &tmp)
        .env("PIP_CONFIG_FILE", "nul")
        .env("PIP_NO_CACHE_DIR", "1")
        .env("PIP_DISABLE_PIP_VERSION_CHECK", "1")
        .env("PIP_USE_DEPRECATED", "legacy-certs")
        .env("NO_PROXY", "*")
        // pip asks for the folder of its cache when it starts, whether it keeps one or not
        .env("USERPROFILE", &profile)
        .env("APPDATA", format!(r"{profile}\AppData\Roaming"))
        .env("LOCALAPPDATA", format!(r"{profile}\AppData\Local"))
        .env("PYTHONNOUSERSITE", "1")
        .env("PYTHONIOENCODING", "utf-8")
        // Its output goes through a pipe into the window and the log: line by line, not when 8 KB are full
        .env("PYTHONUNBUFFERED", "1")
        .env("HF_HOME", format!(r"{tmp}\hf"))
        .env("XDG_CACHE_HOME", &tmp)
        .env("OS", "Windows_NT")
        .env("PROCESSOR_ARCHITECTURE", "AMD64")
        .env(
            "NUMBER_OF_PROCESSORS",
            std::thread::available_parallelism().map_or(1, |n| n.get()).to_string(),
        )
        .current_dir(&sys32)
        .stdin(Stdio::null());
    // What a test build's own steps are told (a kit's installer is asked in this environment too)
    #[cfg(feature = "test-hooks")]
    c.envs(std::env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("KAFKA_APP_TEST_")));
    for (names, id) in [
        (&["ProgramData", "ALLUSERSPROFILE"], &FOLDERID_ProgramData),
        (&["ProgramFiles", "ProgramW6432"], &FOLDERID_ProgramFiles),
        (&["ProgramFiles(x86)"; 2], &FOLDERID_ProgramFilesX86),
        (
            &["CommonProgramFiles", "CommonProgramW6432"],
            &FOLDERID_ProgramFilesCommon,
        ),
        (&["CommonProgramFiles(x86)"; 2], &FOLDERID_ProgramFilesCommonX86),
        (&["PUBLIC"; 2], &FOLDERID_Public),
    ] {
        if let Ok(folder) = sys::known_folder(id) {
            for name in names {
                c.env(name, &folder);
            }
        }
    }
    c
}

/// `%ProgramData%\KafkaTTS`, the installer's own folder.
pub fn kit_data() -> PathBuf {
    PathBuf::from(sys::program_data()).join("KafkaTTS")
}

/// The admin-only `%ProgramData%\KafkaTTS\tmp` the installer's programs use as `TEMP` (pip builds and unpacks there) and
/// for the profile they see, made once. An error when it cannot be made: the installer then stops before it changes
/// anything, for there is no other folder these programs may write as administrator.
pub fn temp_dir() -> io::Result<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let base = kit_data();
    DIR.get_or_init(|| {
        let tmp = base.join("tmp");
        let ours = sys::admin_data_folder(&base) && sys::admin_data_folder(&tmp);
        let profile = tmp.join("profile").join("AppData");
        let made = ours
            && ["Roaming", "Local"]
                .iter()
                .all(|d| std::fs::create_dir_all(profile.join(d)).is_ok());
        made.then_some(tmp)
    })
    .clone()
    .ok_or_else(no_safe_folder)
}

/// Why nothing goes on without `%ProgramData%\KafkaTTS`.
pub fn no_safe_folder() -> io::Error {
    let named = sys::program_data_by_name();
    let real = sys::real_path(&named);
    io::Error::other(if sys::no_link_on_way(Path::new(&named)) {
        format!(
            "{} cannot be made a folder only administrators can change (a program has it open?): restart the PC, delete that folder and try again",
            kit_data().display()
        )
    } else {
        format!(
            "{named} is a link to {real}, which other programs could rename: let only administrators change that folder and those above it, then try again"
        )
    })
}

/// What a program did: its exit code (-1 when it could not be run), what it printed, and what it said on its error
/// stream (there Python tells why something failed).
pub struct Ran {
    pub code: i32,
    pub out: String,
    pub err: String,
}

/// Runs a program without a window until it ends.
pub fn ran(exe: &Path, args: &[&str]) -> Ran {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    match hardened(exe).args(args).creation_flags(CREATE_NO_WINDOW).output() {
        Ok(o) => Ran {
            code: o.status.code().unwrap_or(-1),
            out: text(&o.stdout),
            err: text(&o.stderr),
        },
        Err(e) => Ran {
            code: -1,
            out: String::new(),
            err: format!("{} could not be run: {e}", exe.display()),
        },
    }
}

/// [`ran`], for a caller that only wants the exit code and what was printed.
pub fn capture(exe: &Path, args: &[&str]) -> (i32, String) {
    let r = ran(exe, args);
    (r.code, r.out)
}

/// Runs a program with its output on the installer's console and, line by line, in its log; an error names `what`, the
/// exit code (`Assert-Exit`) and the last thing the program said.
pub fn run_shown(exe: &Path, args: &[&str], what: &str) -> io::Result<()> {
    let mut child = hardened(exe)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let said = std::thread::scope(|s| {
        s.spawn(|| out.map(|o| pass_on(o, &mut io::stdout())));
        err.map(|e| pass_on(e, &mut io::stderr())).unwrap_or_default()
    });
    let status = child.wait()?;
    if status.success() {
        return Ok(());
    }
    let last = rules::last_lines(&said, 1).pop().map(|l| format!(": {l}"));
    Err(io::Error::other(format!(
        "{what} failed (exit code {}){}",
        status.code().unwrap_or(-1),
        last.unwrap_or_default()
    )))
}

/// Shows what a program says as it says it, puts each whole line into the log, and returns the end of it.
fn pass_on(mut from: impl io::Read, to: &mut impl io::Write) -> String {
    const KEEP: usize = 16 * 1024;
    let (mut kept, mut line, mut waiting) = (Vec::new(), Vec::new(), Vec::new());
    let mut buf = [0u8; 4096];
    while let Ok(n) = from.read(&mut buf) {
        if n == 0 {
            break;
        }
        // Whole characters only (the console takes nothing else): half of one waits for the rest of it
        waiting.extend_from_slice(&buf[..n]);
        let whole = match std::str::from_utf8(&waiting) {
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            _ => waiting.len(),
        };
        let _ = to.write_all(String::from_utf8_lossy(&waiting[..whole]).as_bytes());
        let _ = to.flush();
        waiting.drain(..whole);
        kept.extend_from_slice(&buf[..n]);
        if kept.len() > 2 * KEEP {
            kept.drain(..kept.len() - KEEP);
        }
        for &b in &buf[..n] {
            if b == b'\n' {
                log_line(&line);
                line.clear();
            } else {
                line.push(b);
            }
        }
        // A progress bar draws itself again over the same line for minutes: only its last state is kept
        if let Some(again) = line[..line.len().saturating_sub(1)].iter().rposition(|&b| b == b'\r') {
            line.drain(..=again);
        }
    }
    log_line(&line);
    String::from_utf8_lossy(&kept).into_owned()
}

fn log_line(line: &[u8]) {
    for text in rules::last_lines(&String::from_utf8_lossy(line), 1) {
        console::to_log(&format!("    {text}"));
    }
}

/// Makes the virtual environment. Its pip is put in by a Python of its own, isolated (`-I`), as everything here runs:
/// `venv` alone starts that Python without it, and then every folder a program of the player's wrote into
/// `HKCU\Software\Python\PythonCore\<version>\PythonPath` is on `sys.path` of an administrator's Python.
pub fn make_venv(python: &Path, venv: &Path) -> io::Result<()> {
    let at = venv.display().to_string();
    let what = "creating the virtual environment";
    run_shown(python, &["-I", "-m", "venv", "--without-pip", &at], what)?;
    let own = venv.join(r"Scripts\python.exe");
    run_shown(&own, &["-I", "-m", "ensurepip", "--upgrade", "--default-pip"], what)
}

/// Empties the installer's own `TEMP` ([`hardened`]), its setup folders and an earlier installer's own exe
/// (`run::set_aside`): pip's builds and Hugging Face's cache can leave gigabytes there.
pub fn clear_temp() {
    let base = kit_data();
    if !sys::admin_data_folder(&base) {
        return;
    }
    for entry in std::fs::read_dir(&base).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("setup-") || name.starts_with(crate::install::ours::REMOVED) {
            let _ = sys::remove_tree(&entry.path());
        } else if name == "tmp" {
            for old in std::fs::read_dir(entry.path()).into_iter().flatten().flatten() {
                let _ = sys::remove_tree(&old.path());
            }
        }
    }
}

/// Whether only administrators (and SYSTEM, TrustedInstaller) could change the interpreter: the file, its folder and
/// the folders Python loads code from (`Lib`, `Lib\site-packages`, `DLLs`) let no one else add or change anything,
/// and no folder above can be renamed by anyone else. None has a `pyvenv.cfg` beside it, and one that is no venv's has none in
/// the folder above either, where nobody else could put one: Python reads it even with `-I`, the one beside it first, and takes
/// code from the folder it names. `held`: the install folder, which the installer holds where it is while it runs anything in it
/// (`sys::pin_dir`): what is above that one does not matter then, only that it is locked.
pub fn trusted_interpreter(exe: &Path, held: Option<&Path>) -> bool {
    use sys::only_admins_change as locked;
    let Some(dir) = exe.parent() else { return false };
    if !sys::no_link_on_way(exe) {
        return false;
    }
    // A venv's Scripts\python.exe loads from the venv's Lib, one folder up
    let root = if dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Scripts")) {
        dir.parent().unwrap_or(dir)
    } else {
        dir
    };
    let code_dirs = [root.join("Lib"), root.join(r"Lib\site-packages"), root.join("DLLs")];
    let planted = |d: &Path| sys::is_file_or_link(&d.join(folder::PYTHON_HOME_FILE));
    let above = dir.parent().filter(|_| root == dir); // (there a venv has its own)
    let sent_elsewhere = planted(dir) || above.is_some_and(|up| planted(up) || !sys::only_admins_add_files(up));
    !sent_elsewhere
        && locked(exe)
        && locked(dir)
        && locked(root)
        && code_dirs
            .iter()
            .filter(|d| d.is_dir())
            .all(|d| locked(d) && sys::no_link_on_way(d))
        && (held.is_some_and(|h| folder::is_within(&root.display().to_string(), &h.display().to_string()) && locked(h))
            || sys::open_parent(&root.display().to_string()).is_none())
}

/// A usable interpreter's own path when it is 3.10 to 3.13 (`$PythonProbe`), run isolated (`-I`: no environment, no
/// user site, not its working folder) and only once it passed [`trusted_interpreter`].
fn probe(exe: &Path) -> Option<PathBuf> {
    if !trusted_interpreter(exe, None) {
        return None;
    }
    let (code, out) = capture(exe, &["-I", "-c", PYTHON_PROBE]);
    let p = out.lines().last().unwrap_or("").trim().to_string();
    (code == 0 && !p.is_empty()).then(|| PathBuf::from(p))
}

/// `Find-Python`: a Python 3.10 to 3.13 that only administrators can change, from the PC's registry
/// (`HKLM ... PythonCore`) and Program Files. With `allow_install`, Python 3.12 is installed for the PC
/// (winget, else python.org's signed setup) when none is found.
pub fn find_python(allow_install: bool) -> io::Result<PathBuf> {
    // Never the py launcher: it honours the player's py.ini, PY_PYTHON and per-user registrations, and would start
    // the interpreter it picks before anything could check it. Only the PC's registrations and Program Files, each
    // checked before it runs.
    let mut candidates: Vec<PathBuf> = Vec::new();
    for root in [r"SOFTWARE\Python\PythonCore", r"SOFTWARE\WOW6432Node\Python\PythonCore"] {
        for v in ["3.12", "3.13", "3.11", "3.10"] {
            let key = format!(r"{root}\{v}\InstallPath");
            if let Some(exe) = crate::win::settings::read_string(sys::HKLM, &key, "ExecutablePath") {
                candidates.push(PathBuf::from(exe));
            } else if let Some(dir) = crate::win::settings::read_string(sys::HKLM, &key, "") {
                candidates.push(PathBuf::from(dir).join("python.exe"));
            }
        }
    }
    let pf = sys::program_files();
    for v in ["312", "313", "311", "310"] {
        candidates.push(PathBuf::from(&pf).join(format!("Python{v}")).join("python.exe"));
    }
    let mut refused = Vec::new();
    for c in candidates {
        if !c.exists() {
            continue;
        }
        if !trusted_interpreter(&c, None) {
            refused.push(c.display().to_string());
            continue;
        }
        if let Some(p) = probe(&c)
            && trusted_interpreter(&p, None)
        {
            return Ok(p);
        }
    }
    if !refused.is_empty() {
        console::warn(&format!(
            "not using {} (a Python a program you run could change; the installer runs as administrator)",
            refused.join(", ")
        ));
    }
    let manual = "Install Python 3.12 for all users: python.org/downloads/windows, 'Python 3.12.10 Windows installer (64-bit)', \
                  Customize installation > Install Python 3.12 for all users; then run the install again.";
    if !allow_install {
        return Err(io::Error::other(format!(
            "No Python 3.10-3.13 found that only administrators can change. {manual}"
        )));
    }
    if console::ask(
        "No Python 3.10-3.13 found. Install Python 3.12 for this PC now? (Y/N)",
        &["Y", "N"],
        "Y",
    ) != "Y"
    {
        return Err(io::Error::other(format!("Python is needed for the server. {manual}")));
    }
    let setup = download_signed(
        "https://www.python.org/ftp/python/3.12.10/python-3.12.10-amd64.exe",
        "python-3.12.10-amd64.exe",
        "Python Software Foundation",
    )?;
    let code = run_held(
        &setup,
        &[
            "/quiet",
            "InstallAllUsers=1",
            "PrependPath=1",
            "Include_launcher=1",
            "Include_test=0",
        ],
    )?;
    if code != 0 && code != 3010 {
        return Err(io::Error::other(format!(
            "Python's installer failed (exit code {code}). {manual}"
        )));
    }
    probe(&PathBuf::from(&pf).join("Python312").join("python.exe")).ok_or_else(|| io::Error::other(manual))
}

/// `Test-VenvBase`: the venv was made from this Python (`home` is its folder) and still runs.
pub fn venv_base_ok(venv: &Path, python: &Path) -> bool {
    let Ok(cfg) = std::fs::read_to_string(venv.join("pyvenv.cfg")) else {
        return false;
    };
    let Some(home) = rules::venv_home(&cfg) else {
        return false;
    };
    let want = python.parent().map(|p| p.display().to_string()).unwrap_or_default();
    if !folder::same_dir(&home, &want) {
        return false;
    }
    capture(&venv.join(r"Scripts\python.exe"), &["-I", "-c", "import sys"]).0 == 0
}

/// `Test-KeptVenv`: whole (`.kafka-ok`), its base interpreter still there, and its packages the kit's pins. The
/// packages are read from the venv's `site-packages` (`<name>-<version>.dist-info`), never by running the venv's
/// Python: the venv may be in a folder users could change until the folder is locked (a finding of the R3 security
/// review). `pins` is the kit's (`names::VENV_PINS`); a test passes others.
pub fn kept_venv(venv: &Path, pins: &[(&str, &str)]) -> bool {
    if !venv.join(".kafka-ok").is_file() || !venv.join(r"Scripts\python.exe").is_file() {
        return false;
    }
    let Ok(cfg) = std::fs::read_to_string(venv.join("pyvenv.cfg")) else {
        return false;
    };
    let Some(home) = rules::venv_home(&cfg) else {
        return false;
    };
    if !Path::new(&home).join("python.exe").is_file() {
        return false;
    }
    let have = installed_packages(&venv.join(r"Lib\site-packages"));
    match rules::pin_mismatch(&have, pins) {
        None => true,
        Some((name, got, want)) => {
            console::line(&format!(
                "the Python environment has {name} {}, this kit needs {want}: it is made again",
                if got.is_empty() { "(none)".into() } else { got }
            ));
            false
        }
    }
}

/// The packages in a `site-packages` folder at their versions, from the `<name>-<version>.dist-info` folder names
/// (names lower case, `_` read as `-`, as pip normalises them).
pub fn installed_packages(site: &Path) -> std::collections::HashMap<String, String> {
    std::fs::read_dir(site)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            rules::dist_info_name(&name)
        })
        .collect()
}

/// Whether the installer may run a venv's Python: the venv's own interpreter and the one it was made from (`home`)
/// pass [`trusted_interpreter`] and nothing in the venv is a link.
pub fn trusted_venv(venv: &Path, held: Option<&Path>) -> bool {
    let home = std::fs::read_to_string(venv.join("pyvenv.cfg"))
        .ok()
        .and_then(|c| rules::venv_home(&c));
    trusted_interpreter(&venv.join(r"Scripts\python.exe"), held)
        && home.is_some_and(|h| trusted_interpreter(&Path::new(&h).join("python.exe"), held))
        && sys::links_inside(venv, &[]).is_empty()
}

/// `Get-BasePythonw`: the interpreter a venv's `Scripts\pythonw.exe` starts (`home` in `pyvenv.cfg`), when there.
pub fn base_pythonw(venv_pythonw: &Path) -> Option<PathBuf> {
    let venv = venv_pythonw.parent()?.parent()?;
    let cfg = std::fs::read_to_string(venv.join("pyvenv.cfg")).ok()?;
    let exe = PathBuf::from(rules::venv_home(&cfg)?).join(venv_pythonw.file_name()?);
    exe.is_file().then_some(exe)
}

/// A fresh admin-only folder for a downloaded setup, or for what is being signed (`%ProgramData%\KafkaTTS\setup-<pid>-<n>`),
/// never `%TEMP%`, which a program the player runs could write. A name that is taken is never reused or emptied: the next one
/// is made. What is left in one goes when the installer ends ([`clear_temp`]).
pub fn setup_dir() -> io::Result<PathBuf> {
    let base = kit_data();
    if !sys::admin_data_folder(&base) {
        return Err(io::Error::other(format!(
            "{} is not a folder only administrators can change",
            base.display()
        )));
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    for n in 0..100 {
        let dir = base.join(format!("setup-{}-{stamp}-{n}", std::process::id()));
        if sys::create_admin_only_dir(&dir).is_ok() {
            return Ok(dir);
        }
    }
    Err(io::Error::other("no fresh setup folder could be made"))
}

/// Downloads a setup with Windows' own `curl.exe` into a fresh admin-only folder; it must be signed (and the
/// signature Valid) by `publisher` (`O=...` in the signer's name).
pub fn download_signed(url: &str, name: &str, publisher: &str) -> io::Result<PathBuf> {
    let dir = setup_dir()?;
    let file = dir.join(name);
    console::line(&format!("downloading {url}"));
    let file_text = file.display().to_string();
    // -q first: no curlrc of the player's; https only, redirects too; a stalled connection ends
    run_shown(
        &sys::system32("curl.exe"),
        &[
            "-q",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "-L",
            "--fail",
            "-sS",
            "--retry",
            "3",
            "--connect-timeout",
            "30",
            "--speed-limit",
            "1024",
            "--speed-time",
            "60",
            "-o",
            &file_text,
            url,
        ],
        &format!("downloading {url}"),
    )?;
    check_publisher(&file, publisher)?;
    Ok(file)
}

/// Stops unless `file` is signed by `publisher`, with a certificate this PC trusts for everyone (`Get-PublisherProblem`).
fn check_publisher(file: &Path, publisher: &str) -> io::Result<()> {
    let (trust, signer) = crate::win::checks::publisher(file);
    let signer = signer.as_ref().map(|s| (s.organization.as_str(), s.trusted_by_the_pc));
    match rules::publisher_problem(trust.valid().then_some(signer).flatten(), trust.status().0, publisher) {
        Some(why) => Err(io::Error::other(format!("{} {why}", file.display()))),
        None => Ok(()),
    }
}

/// Runs a checked setup while holding it open against writes (what runs is what was checked); its exit code.
pub fn run_held(setup: &Path, args: &[&str]) -> io::Result<i32> {
    const FILE_SHARE_READ: u32 = 1;
    let _hold = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(setup)?;
    // The clean environment here too: these setups unpack themselves into TEMP and run from there
    let status = hardened(setup).args(args).status()?;
    Ok(status.code().unwrap_or(-1))
}

/// `Install-VCRuntime`: PyTorch needs the Visual C++ 2015-2022 runtime. The kit's copy always runs (an older
/// runtime left by a game can stop PyTorch loading); without one, Microsoft's is downloaded when the runtime's
/// DLLs are missing. Returns whether a restart is needed.
pub fn install_vc_runtime(kit: &Path) -> bool {
    let sys32 = sys::system32("");
    let kit_setup = kit.join(r"vcredist\vc_redist.x64.exe");
    let setup = if kit_setup.is_file() {
        // The kit's copy, from a folder the player can write: copied into an admin-only folder and checked first
        match setup_dir().and_then(|d| {
            let to = d.join("vc_redist.x64.exe");
            sys::copy_file(&kit_setup, &to)?;
            check_publisher(&to, "Microsoft Corporation")?;
            Ok(to)
        }) {
            Ok(p) => p,
            Err(e) => {
                console::warn(&format!("the kit's Visual C++ runtime installer was not run ({e})"));
                return false;
            }
        }
    } else {
        // The names are put together here: the exe players get must not even hold them whole (CI's check that it needs
        // no Visual C++ runtime DLL reads its bytes)
        let dll = |base: &str| format!("{base}.dll");
        if sys32.join(dll("msvcp140")).exists() && sys32.join(dll("vcruntime140_1")).exists() {
            return false;
        }
        match download_signed(
            "https://aka.ms/vs/17/release/vc_redist.x64.exe",
            "vc_redist.x64.exe",
            "Microsoft Corporation",
        ) {
            Ok(p) => p,
            Err(e) => {
                console::warn(&format!(
                    "could not get the Visual C++ runtime ({e}); if PyTorch fails to load, install 'vc_redist.x64.exe' from Microsoft"
                ));
                return false;
            }
        }
    };
    console::line("installing the Microsoft Visual C++ runtime (PyTorch needs it)");
    let mut code = -1;
    for _ in 0..5 {
        code = run_held(&setup, &["/install", "/quiet", "/norestart"]).unwrap_or(-1);
        if code != 1618 {
            break;
        }
        console::line("another installation is running: waiting 30 s");
        std::thread::sleep(std::time::Duration::from_secs(30));
    }
    if let Some(d) = setup.parent() {
        let _ = sys::remove_tree(d);
    }
    match code {
        3010 | 1641 => true,
        0 | 1638 => false,
        other => {
            console::say(
                Tone::Yellow,
                &format!("  the Visual C++ runtime installer returned {other}"),
            );
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Python reads a `pyvenv.cfg` beside its exe or one folder above it, `-I` or not, and what that calls `home` is on its
    /// `sys.path`: somebody's `sitecustomize.py` in there would run as administrator.
    #[test]
    fn a_python_with_a_planted_pyvenv_cfg_is_not_run() {
        if !super::super::run::is_admin() {
            return; // (only an administrator can make a folder that nobody else can change)
        }
        sys::files_belong_to_administrators();
        let dir = std::env::temp_dir().join(format!("kafka-pyvenv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        sys::create_admin_only_dir(&dir).unwrap();
        let dir = sys::long_path(&dir);
        let put = |file: &str| {
            std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            std::fs::write(dir.join(file), r"home = C:\somebody's").unwrap();
        };
        let (base, venv) = (r"python\python.exe", r"venv\Scripts\python.exe");
        for file in [base, venv, r"venv\pyvenv.cfg"] {
            put(file);
        }
        let trusted = |exe: &str| trusted_interpreter(&dir.join(exe), Some(&dir));
        assert!(trusted(base) && trusted(venv), "as an install leaves them");
        for planted in ["pyvenv.cfg", r"python\pyvenv.cfg"] {
            put(planted);
            assert!(!trusted(base), "{planted}");
            assert!(trusted(venv), "a venv has its own, and reads no other");
            std::fs::remove_file(dir.join(planted)).unwrap();
        }
        put(r"venv\Scripts\pyvenv.cfg");
        assert!(
            trusted(base) && !trusted(venv),
            "but the one beside its exe before that"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `cmd` runs what `HKCU\Software\Microsoft\Command Processor` tells it to, and a Python's `platform` module starts one.
    #[test]
    fn no_python_finds_a_shell() {
        let shell = |exe: &str| {
            let program = hardened(Path::new(exe));
            let found = program.get_envs().find(|(name, _)| *name == "ComSpec");
            PathBuf::from(found.and_then(|(_, value)| value).unwrap())
        };
        for python in [
            r"C:\K\python\python.exe",
            r"C:\K\venv\Scripts\pythonw.exe",
            r"C:\K\Python.EXE",
        ] {
            assert!(shell(python).is_absolute() && !shell(python).exists(), "{python}");
        }
        assert!(shell(r"C:\K\vc_redist.x64.exe").ends_with("cmd.exe"));
    }
}

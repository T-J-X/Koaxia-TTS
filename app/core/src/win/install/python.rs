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

use super::console::{self, Tone};
use super::sys;
use crate::install::rules::{self, PINS_PROBE, PYTHON_PROBE};
use crate::win::CREATE_NO_WINDOW;

/// Runs a program and returns its exit code and what it printed (stderr dropped), without a window.
pub fn capture(exe: &Path, args: &[&str]) -> (i32, String) {
    match Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        ),
        Err(_) => (-1, String::new()),
    }
}

/// Runs a program with its output on the installer's console; an error names `what` and the exit code
/// (`Assert-Exit`).
pub fn run_shown(exe: &Path, args: &[&str], what: &str) -> io::Result<()> {
    let status = Command::new(exe).args(args).stdin(Stdio::null()).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{what} failed (exit code {})",
            status.code().unwrap_or(-1)
        )))
    }
}

/// Whether only administrators (and SYSTEM, TrustedInstaller) could change the interpreter: the file itself, its
/// folder and every folder above it.
pub fn trusted_interpreter(exe: &Path) -> bool {
    use crate::install::folder::{TRUSTED_SIDS, WRITE_RIGHTS, parent_is_safe};
    let Some(dir) = exe.parent() else { return false };
    if !sys::no_link_on_way(exe) {
        return false;
    }
    let file_ok = sys::security(exe).is_ok_and(|(owner, _, aces)| {
        TRUSTED_SIDS.contains(&owner.as_str())
            && !aces
                .iter()
                .any(|a| a.applies_here && a.mask & WRITE_RIGHTS != 0 && !TRUSTED_SIDS.contains(&a.sid.as_str()))
    });
    let dir_ok = sys::security(dir).is_ok_and(|(owner, _, aces)| parent_is_safe(&owner, &aces, false));
    file_ok && dir_ok && sys::open_parent(&dir.display().to_string()).is_none()
}

/// A usable interpreter's own path when it is 3.10 to 3.13 (`$PythonProbe`).
fn probe(exe: &Path) -> Option<PathBuf> {
    let (code, out) = capture(exe, &["-c", PYTHON_PROBE]);
    let p = out.lines().last().unwrap_or("").trim().to_string();
    (code == 0 && !p.is_empty()).then(|| PathBuf::from(p))
}

/// `Find-Python`: a Python 3.10 to 3.13 that only administrators can change, from the `py` launcher, the PC's
/// registry (`HKLM ... PythonCore`) and Program Files. With `allow_install`, Python 3.12 is installed for the PC
/// (winget, else python.org's signed setup) when none is found.
pub fn find_python(allow_install: bool) -> io::Result<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    // The launcher installed for the PC (C:\Windows\py.exe); a per-user one is never run elevated
    let py = PathBuf::from(sys::windows_dir()).join("py.exe");
    if py.exists() {
        for v in ["-3.12", "-3.13", "-3.11", "-3.10"] {
            let (code, out) = capture(&py, &[v, "-c", PYTHON_PROBE]);
            let p = out.lines().last().unwrap_or("").trim().to_string();
            if code == 0 && !p.is_empty() {
                candidates.push(PathBuf::from(p));
            }
        }
    }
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
        if !trusted_interpreter(&c) {
            refused.push(c.display().to_string());
            continue;
        }
        if let Some(p) = probe(&c)
            && trusted_interpreter(&p)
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
        "O=Python Software Foundation",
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
    if !crate::install::folder::same_dir(&home, &want) {
        return false;
    }
    capture(&venv.join(r"Scripts\python.exe"), &["-c", "import sys"]).0 == 0
}

/// `Test-KeptVenv`: whole (`.kafka-ok`), its base interpreter still there, and its packages the kit's pins.
/// `pins` is the kit's (`names::VENV_PINS`); a test passes others.
pub fn kept_venv(venv: &Path, pins: &[(&str, &str)]) -> bool {
    if !venv.join(".kafka-ok").is_file() {
        return false;
    }
    let python = venv.join(r"Scripts\python.exe");
    let Ok(cfg) = std::fs::read_to_string(venv.join("pyvenv.cfg")) else {
        return false;
    };
    if !python.is_file() {
        return false;
    }
    let Some(home) = rules::venv_home(&cfg) else {
        return false;
    };
    if !Path::new(&home).join("python.exe").is_file() {
        return false;
    }
    let mut args = vec!["-c", PINS_PROBE];
    args.extend(pins.iter().map(|(n, _)| *n));
    let (_, said) = capture(&python, &args);
    let have = rules::parse_pins(said.lines().last().unwrap_or(""));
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

/// `Get-BasePythonw`: the interpreter a venv's `Scripts\pythonw.exe` starts (`home` in `pyvenv.cfg`), when there.
pub fn base_pythonw(venv_pythonw: &Path) -> Option<PathBuf> {
    let venv = venv_pythonw.parent()?.parent()?;
    let cfg = std::fs::read_to_string(venv.join("pyvenv.cfg")).ok()?;
    let exe = PathBuf::from(rules::venv_home(&cfg)?).join(venv_pythonw.file_name()?);
    exe.is_file().then_some(exe)
}

/// A fresh admin-only folder for a downloaded setup (`%ProgramData%\KafkaTTS\setup-<pid>`), never `%TEMP%`, which
/// a program the player runs could write.
fn setup_dir() -> io::Result<PathBuf> {
    let base = PathBuf::from(sys::program_data()).join("KafkaTTS");
    if !sys::admin_data_folder(&base) {
        return Err(io::Error::other(format!(
            "{} is not a folder only administrators can change",
            base.display()
        )));
    }
    let dir = base.join(format!("setup-{}", std::process::id()));
    if dir.exists() {
        sys::remove_tree(&dir)?;
    }
    sys::create_admin_only_dir(&dir)?;
    Ok(dir)
}

/// Downloads a setup with Windows' own `curl.exe` into a fresh admin-only folder; it must be signed (and the
/// signature Valid) by `publisher` (`O=...` in the signer's name).
pub fn download_signed(url: &str, name: &str, publisher: &str) -> io::Result<PathBuf> {
    let dir = setup_dir()?;
    let file = dir.join(name);
    console::line(&format!("downloading {url}"));
    let file_text = file.display().to_string();
    run_shown(
        &sys::system32("curl.exe"),
        &[
            "-L",
            "--fail",
            "-sS",
            "--retry",
            "3",
            "--connect-timeout",
            "30",
            "-o",
            &file_text,
            url,
        ],
        &format!("downloading {url}"),
    )?;
    check_publisher(&file, publisher)?;
    Ok(file)
}

fn check_publisher(file: &Path, publisher: &str) -> io::Result<()> {
    let facts = crate::win::checks::signature(file);
    let signer = facts.signer.as_ref().map(|s| s.subject.clone()).unwrap_or_default();
    let org_ok = signer.split(", ").any(|part| part == publisher);
    if !facts.trust.valid() || !org_ok {
        return Err(io::Error::other(format!(
            "{} is not signed by {} ({})",
            file.display(),
            publisher.trim_start_matches("O="),
            facts.trust.status().0
        )));
    }
    Ok(())
}

/// Runs a checked setup while holding it open against writes (what runs is what was checked); its exit code.
pub fn run_held(setup: &Path, args: &[&str]) -> io::Result<i32> {
    const FILE_SHARE_READ: u32 = 1;
    let _hold = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(setup)?;
    let status = Command::new(setup).args(args).status()?;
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
            check_publisher(&to, "O=Microsoft Corporation")?;
            Ok(to)
        }) {
            Ok(p) => p,
            Err(e) => {
                console::warn(&format!("the kit's Visual C++ runtime installer was not run ({e})"));
                return false;
            }
        }
    } else {
        if sys32.join("msvcp140.dll").exists() && sys32.join("vcruntime140_1.dll").exists() {
            return false;
        }
        match download_signed(
            "https://aka.ms/vs/17/release/vc_redist.x64.exe",
            "vc_redist.x64.exe",
            "O=Microsoft Corporation",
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

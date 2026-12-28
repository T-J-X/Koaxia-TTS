//! Python support for legacy Alpha kits. The native install path uses only
//! the shared Windows setup tools and never calls an interpreter.

use std::io;
use std::path::{Path, PathBuf};

use super::setup::{capture, download_signed, run_held, run_shown};
use super::{console, sys};
use crate::install::rules::{self, PYTHON_PROBE};
use crate::install::{folder, ours};

/// Makes the virtual environment, with the mark that tells whose it is first (`ours::VENV_MADE`). Its pip is put in by a Python of
/// its own, isolated (`-I`), as everything here runs:
/// `venv` alone starts that Python without it, and then every folder a program of the player's wrote into
/// `HKCU\Software\Python\PythonCore\<version>\PythonPath` is on `sys.path` of an administrator's Python.
pub fn make_venv(python: &Path, venv: &Path) -> io::Result<()> {
    let at = venv.display().to_string();
    let what = "creating the virtual environment";
    std::fs::create_dir_all(venv)?;
    sys::write_file(&venv.join(ours::VENV_MADE), b"")?;
    run_shown(python, &["-I", "-m", "venv", "--without-pip", &at], what)?;
    let own = venv.join(r"Scripts\python.exe");
    run_shown(&own, &["-I", "-m", "ensurepip", "--upgrade", "--default-pip"], what)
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

/// `Test-KeptVenv`: whole ([`ours::whole_venv`]), and its packages the kit's pins. The packages are read from the venv's
/// `site-packages` (`<name>-<version>.dist-info`), never by running the venv's Python: the venv may be in a folder users could
/// change until the folder is locked (a finding of the R3 security review). `pins` is the kit's (`names::VENV_PINS`); a test passes
/// others.
pub fn kept_venv(venv: &Path, pins: &[(&str, &str)]) -> bool {
    if !ours::whole_venv(venv) {
        return false;
    }
    let have = installed_packages(&venv.join(r"Lib\site-packages"));
    if let Some(name) = rules::retired_package(&have) {
        console::line(&format!(
            "the Python environment has retired package {name}: it is made again"
        ));
        return false;
    }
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
            let program = super::super::setup::hardened(Path::new(exe));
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

//! Windows setup tools shared by both kit layouts. Keep signed downloads and
//! executable staging in freshly created administrator-only directories.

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
use crate::install::rules;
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

/// `Install-VCRuntime`: The inference runtime needs the Visual C++ 2015-2022 runtime. The kit's copy always runs (an older
/// runtime left by a game can stop a voice loading); without one, Microsoft's is downloaded when the runtime's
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
                    "could not get the Visual C++ runtime ({e}); if the voice fails to load, install 'vc_redist.x64.exe' from Microsoft"
                ));
                return false;
            }
        }
    };
    console::line("installing the Microsoft Visual C++ runtime for the voice");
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

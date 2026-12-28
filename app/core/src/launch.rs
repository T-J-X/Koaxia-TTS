//! How the server is started and found: a port of `Start-KafkaServerDirect`, `Get-BasePythonw` and
//! `Get-KafkaServerProcesses` in `install/common.ps1`, and of `direct_python` in `server/kafkatts/launch.py`.
//!
//! A kit without the Python server starts only its own exe with `--server` (B5.5).
//! In an Alpha install, `install.ps1` writes `ServerPythonw`, `ServerArgs` and `ServerDir` under
//! `HKLM\SOFTWARE\KafkaTTS`. The server is started on the base interpreter as the venv: a venv's
//! `Scripts\pythonw.exe` is a launcher that starts the base interpreter and waits for it, so started
//! through it the server is two processes; started on the base one with `__PYVENV_LAUNCHER__` naming the
//! venv's executable it is one, and runs as the venv. When the install does not say how, the voice's
//! `StartCommand` (`start-server.cmd`) starts it, else the server's scheduled task.
//!
//! The paths here are Windows paths held as text (the tests run on Linux too): both `\` and `/` separate.

use std::path::Path;
use std::time::Duration;

/// One app: the mutex a second start finds, the event it sets to show the first app's window, and the
/// event the installer sets to close it (`$AppMutexName`, `$AppShowEventName`, `$AppExitEventName` in
/// `install/common.ps1`).
pub const APP_MUTEX: &str = r"Local\KafkaTTS-App";
pub const SHOW_EVENT: &str = r"Local\KafkaTTS-App-Show";
pub const EXIT_EVENT: &str = r"Local\KafkaTTS-App-Exit";

/// The server's script: a process whose command line names it is the server (`Get-KafkaServerProcesses`).
pub const SERVER_SCRIPT: &str = "kafka_server.py";
/// The server's scheduled task (`$TaskName` in `common.ps1`).
pub const SERVER_TASK: &str = "KafkaTTS Server";
/// The voice's token key when the registry does not name one.
pub use crate::speech::DEFAULT_TOKEN_KEY;
/// `HKLM` and `HKCU` both keep the app's settings here.
pub const SETTINGS_KEY: &str = r"SOFTWARE\KafkaTTS";
/// The variable that tells the base interpreter which venv it runs as.
pub const PYVENV_LAUNCHER: &str = "__PYVENV_LAUNCHER__";

/// Microsoft's Evergreen WebView2 setup (`$WebView2Bootstrapper` in `common.ps1`): the window needs the runtime.
pub const WEBVIEW2_BOOTSTRAPPER: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

/// The Start menu folder the installer puts the app's shortcut in (`$StartMenuFolderName` in `common.ps1`).
pub const START_MENU_FOLDER: &str = "Koaxia TTS";

/// What the player is told when the window cannot be made (the WebView2 Runtime missing or broken), in the
/// installer's words. With a tray icon the app stays there; without one it closes. It names the Start menu
/// folder, not the shortcut: the installer names the shortcut, and kept its old name through the rename.
pub fn window_failed_text(stays_in_tray: bool) -> String {
    let name = crate::PRODUCT_NAME;
    let then = if stays_in_tray {
        "stays in the tray"
    } else {
        "closes now"
    };
    format!(
        "{name} cannot open its window: the Microsoft Edge WebView2 Runtime is missing or broken. \
         The voice in WoW works without it, and {name} {then}.\n\n\
         Install the runtime from {WEBVIEW2_BOOTSTRAPPER} (Microsoft's Evergreen setup), then open {name} again \
         from the Start menu ({START_MENU_FOLDER})."
    )
}

/// Test-only: the port, and the three values the install writes, from the environment instead of the
/// registry, so that Windows CI runs the exe against a stub server without an installed kit. With any of
/// the server values set, the registry is not read for them and nothing else (StartCommand, the task) is
/// tried.
pub const TEST_PORT_ENV: &str = "KAFKA_APP_TEST_PORT";
pub const TEST_PYTHONW_ENV: &str = "KAFKA_APP_TEST_SERVER_PYTHONW";
pub const TEST_ARGS_ENV: &str = "KAFKA_APP_TEST_SERVER_ARGS";
pub const TEST_DIR_ENV: &str = "KAFKA_APP_TEST_SERVER_DIR";
/// Test-only: WebView2 arguments added to the app's windows (Windows CI opens the DevTools port with it, to
/// call the page's commands as the page does).
pub const TEST_BROWSER_ARGS_ENV: &str = "KAFKA_APP_TEST_BROWSER_ARGS";

/// The arguments WebView2 starts with when the app does not set its own (wry's default: no mini menu over
/// selected text, no SmartScreen).
pub const DEFAULT_BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";

/// The WebView2 arguments for the app's windows: `None` (WebView2's and wry's defaults) unless a test adds its
/// own (see [`TEST_BROWSER_ARGS_ENV`]); then the defaults and the test's. Every window of the app gets the
/// same, since they share one WebView2 environment. Only the one flag the test needs is taken:
/// `--remote-debugging-port=<port>` (DevTools listens on 127.0.0.1 only); anything else is dropped. (The shell
/// reads the variable only when built with its `test-hooks` feature.)
pub fn browser_args(env: impl Fn(&str) -> Option<String>) -> Option<String> {
    let raw = env(TEST_BROWSER_ARGS_ENV)?;
    let allowed: Vec<&str> = raw
        .split_whitespace()
        .filter(|arg| {
            arg.strip_prefix("--remote-debugging-port=")
                .is_some_and(|port| port.parse::<u16>().is_ok_and(|p| p != 0))
        })
        .collect();
    (!allowed.is_empty()).then(|| format!("{DEFAULT_BROWSER_ARGS} {}", allowed.join(" ")))
}

/// What the install wrote about starting the server (any may be missing).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerSettings {
    /// The venv's `Scripts\pythonw.exe` (`ServerPythonw`).
    pub pythonw: Option<String>,
    /// The server's arguments, one command-line string (`ServerArgs`).
    pub args: Option<String>,
    /// The working folder (`ServerDir`).
    pub dir: Option<String>,
}

impl ServerSettings {
    /// The test values from the environment (see [`TEST_PYTHONW_ENV`]), when any is set.
    pub fn from_test_env(env: impl Fn(&str) -> Option<String>) -> Option<ServerSettings> {
        let get = |name: &str| env(name).filter(|v| !v.trim().is_empty());
        let s = ServerSettings {
            pythonw: get(TEST_PYTHONW_ENV),
            args: get(TEST_ARGS_ENV),
            dir: get(TEST_DIR_ENV),
        };
        (s != ServerSettings::default()).then_some(s)
    }
}

/// The test port from the environment, when it is set to a port.
pub fn test_port(env: impl Fn(&str) -> Option<String>) -> Option<u16> {
    env(TEST_PORT_ENV)
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|&p| p != 0)
}

/// One way to start the server, in the order they are tried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// `exe args` in `dir`, hidden; with `venv` set, `exe` is the base interpreter and
    /// `__PYVENV_LAUNCHER__=venv` goes in its environment.
    Direct {
        exe: String,
        args: String,
        dir: String,
        venv: Option<String>,
    },
    /// The voice's `StartCommand`: `exe args` hidden (`start-server.cmd` through `cmd.exe`).
    Command { exe: String, args: String },
    /// The server's scheduled task.
    Task,
}

impl Launch {
    /// Whether this starts the Rust supervisor (the app's exe with `--server`).
    pub fn is_rust_supervisor(&self) -> bool {
        matches!(self, Launch::Direct { args, .. } if args.split_whitespace().next() == Some(SERVER_ARG))
    }

    /// What `Start-KafkaServerDirect` says it did.
    pub fn how(&self) -> &'static str {
        match self {
            Launch::Direct { .. } => "direct",
            Launch::Command { .. } => "command",
            Launch::Task => "task",
        }
    }
}

/// Only the installed app switches on the absence of the server script. A build in
/// another folder still takes explicit development commands. An old venv can remain
/// throughout an update, including after the first successful native launch.
pub fn native_install(app_exe: &Path, install: &Path) -> bool {
    let expected = install.join(crate::install::names::APP_EXE);
    app_exe.is_absolute()
        && install.is_absolute()
        && app_exe
            .to_str()
            .zip(expected.to_str())
            .is_some_and(|(app, installed)| crate::install::rules::same_place(installed, app))
        && matches!(install.join("server").join(SERVER_SCRIPT).try_exists(), Ok(false))
}

/// The one start for a native install. Even on a quick failure there is no
/// fallback to an old command, task or interpreter.
pub fn native_plan(app_exe: &Path) -> Vec<Launch> {
    let Some(dir) = app_exe.parent().filter(|_| app_exe.is_absolute()) else {
        return Vec::new();
    };
    vec![Launch::Direct {
        exe: app_exe.display().to_string(),
        args: SERVER_ARG.into(),
        dir: dir.display().to_string(),
        venv: None,
    }]
}

/// The ways to start the server, in order (`Start-KafkaServerDirect`): direct when the install says how and
/// its `pythonw` is there, then the voice's StartCommand, then the scheduled task. In a test run
/// (`test_only`), only the direct way.
pub fn plan(settings: &ServerSettings, start_command: Option<&str>, test_only: bool, fs: &impl Files) -> Vec<Launch> {
    let mut ways = Vec::new();
    if let (Some(pythonw), Some(args), Some(dir)) = (&settings.pythonw, &settings.args, &settings.dir)
        && fs.exists(pythonw)
    {
        let base = base_pythonw(pythonw, fs);
        ways.push(Launch::Direct {
            exe: base.clone().unwrap_or_else(|| pythonw.clone()),
            args: args.clone(),
            dir: dir.clone(),
            venv: base.map(|_| pythonw.clone()),
        });
    }
    if test_only {
        return ways;
    }
    if let Some((exe, args)) = start_command.and_then(parse_start_command) {
        ways.push(Launch::Command { exe, args });
    }
    ways.push(Launch::Task);
    ways
}

/// The file system as [`plan`] sees it (a fake one in tests).
pub trait Files {
    fn exists(&self, path: &str) -> bool;
    fn read(&self, path: &str) -> Option<String>;
}

/// The real file system.
pub struct RealFiles;

impl Files for RealFiles {
    fn exists(&self, path: &str) -> bool {
        std::path::Path::new(path).is_file()
    }
    fn read(&self, path: &str) -> Option<String> {
        std::fs::read(path)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    }
}

/// `Get-BasePythonw`: the interpreter a venv's `Scripts\pythonw.exe` starts (`home` in the venv's
/// `pyvenv.cfg`, two folders up, with the same file name), when it is there.
pub fn base_pythonw(venv_pythonw: &str, fs: &impl Files) -> Option<String> {
    let scripts = parent(venv_pythonw)?;
    let venv = parent(scripts)?;
    let cfg = fs.read(&join(venv, "pyvenv.cfg"))?;
    // Every home line in turn, until one has the interpreter (as Get-BasePythonw tries them).
    pyvenv_homes(&cfg)
        .map(|home| join(home, leaf(venv_pythonw)))
        .find(|exe| fs.exists(exe))
}

/// The `home` lines of a `pyvenv.cfg` (`^\s*home\s*=\s*(.+?)\s*$`, any case), in order.
pub fn pyvenv_homes(cfg: &str) -> impl Iterator<Item = &str> {
    cfg.lines().filter_map(|line| {
        let (key, value) = line.split_once('=')?;
        let value = value.trim();
        (key.trim().eq_ignore_ascii_case("home") && !value.is_empty()).then_some(value)
    })
}

/// The voice token's `StartCommand`, `"exe" args` (`^"([^"]+)"\s*(.*)$`): the exe and the rest.
pub fn parse_start_command(command: &str) -> Option<(String, String)> {
    let rest = command.strip_prefix('"')?;
    let (exe, args) = rest.split_once('"')?;
    if exe.is_empty() {
        return None;
    }
    Some((exe.to_string(), args.trim_start().to_string()))
}

/// `Get-KafkaServerProcesses`: the server and what speaks for it, which may outlive it. A Python process (`python%`)
/// whose command line names `kafka_server.py` or its Piper voice, both without regard to case as WMI and `-like`
/// compare; the app's exe as the server, the voice worker or the backup voice; or the phoneme helper.
pub fn is_server_process(image_name: &str, command_line: &str) -> bool {
    use crate::install::rules::{Role, role};
    let image = image_name.to_ascii_lowercase();
    if image.starts_with("python") {
        let line = command_line.to_ascii_lowercase();
        return line.contains(SERVER_SCRIPT) || line.contains(PIPER_MODULE);
    }
    image == PHONEMES_IMAGE || (APP_IMAGES.contains(&image.as_str()) && role(command_line) == Role::Server)
}

/// Whether a process by this image name could be one of the server's (before its command line is read).
pub fn may_be_server(image_name: &str) -> bool {
    let image = image_name.to_ascii_lowercase();
    image.starts_with("python") || image == PHONEMES_IMAGE || APP_IMAGES.contains(&image.as_str())
}

/// The app's exe, as installed and as built.
pub const APP_IMAGES: [&str; 3] = ["koaxia tts.exe", "true kafka tts.exe", "true_kafka_tts.exe"];
/// The argument that runs the app's exe as the server (the supervisor in Rust), headless.
pub const SERVER_ARG: &str = "--server";
/// The first argument of the exe as the server's voice worker (`server::voice_worker`).
pub const VOICE_WORKER_ARG: &str = "--voice-worker";
/// The first argument of the exe as the backup voice (Beta 0.1.0, task B3.3).
pub const BACKUP_VOICE_ARG: &str = "--backup-voice";
/// The program that turns the backup voice's text into phonemes (task B3.1): it has no other use.
pub const PHONEMES_IMAGE: &str = "koaxia-phonemes.exe";
/// The backup voice in Python, which the supervisor in Rust starts (`server/kafkatts/piper_proc.py`).
const PIPER_MODULE: &str = "kafkatts.piper_proc";
/// Which supervisor runs: `ServerEngine` under `HKCU` or `HKLM\SOFTWARE\KafkaTTS`, `rust` (the default) or `python`.
pub const SERVER_ENGINE_VALUE: &str = "ServerEngine";

/// The supervisor the install runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    /// `kafka_server.py --piper ...` (server/kafkatts/supervisor.py): for a player who saved `python`, and what runs
    /// when the Rust one cannot ([`gives_way`]).
    Python,
    /// `Koaxia TTS.exe --server` (app/core/src/server): the default (task B2.12).
    Rust,
}

/// The engine when `ServerEngine` is not set, or says something else. The launcher (`kafka_server.py`) and the bridge
/// (`bridge/src/client.rs`) each have this default too, and must change with it: `server/tests/switch_vectors.txt`,
/// which all three test against, holds them equal.
pub const DEFAULT_ENGINE: Engine = Engine::Rust;

/// The value that counts: the player's (`HKCU`) unless it is empty, else the machine's (`HKLM`).
fn chosen<'a>(user: Option<&'a str>, machine: Option<&'a str>) -> &'a str {
    user.map(str::trim)
        .filter(|v| !v.is_empty())
        .or(machine.map(str::trim))
        .unwrap_or("")
}

/// The engine from the player's value and the machine's: `rust` or `python` (any case, spaces around allowed), else
/// [`DEFAULT_ENGINE`].
pub fn engine(user: Option<&str>, machine: Option<&str>) -> Engine {
    match chosen(user, machine) {
        v if v.eq_ignore_ascii_case("rust") => Engine::Rust,
        v if v.eq_ignore_ascii_case("python") => Engine::Python,
        _ => DEFAULT_ENGINE,
    }
}

/// Set to `python` for a server started because the Rust supervisor has just failed: `kafka_server.py` then runs its
/// own supervisor instead of handing over to the Rust one again (`SUPERVISOR_ENV` there).
pub const SUPERVISOR_ENV: &str = "KAFKA_TTS_SUPERVISOR";

/// A Rust supervisor that fails this soon after its start is taken to be unable to run on this PC
/// (`QUICK_FAILURE_S` in `kafka_server.py`).
pub const QUICK_FAILURE: Duration = Duration::from_secs(60);

/// What the Rust supervisor ends with when it has nothing to serve on: a server of this user runs already, or the port
/// is not to be had (Windows' "already exists"; `PLACE_TAKEN` in `kafka_server.py`).
pub const PLACE_TAKEN: i32 = 183;

/// Whether a Rust supervisor that ended by itself `lasted` after its start gives way to the Python one at once. One
/// that ran for longer is started again by the watchdog, as a Python one is (`supervise.rs`). Where its place is taken
/// the Python one could not serve either, or would load the model a second time.
pub fn gives_way(lasted: Duration, exit_code: Option<i32>) -> bool {
    lasted < QUICK_FAILURE && !matches!(exit_code, Some(0 | PLACE_TAKEN))
}

/// A process's exit code as people look it up: a Windows error status in hex (`0xC0000005`).
pub fn exit_code_text(code: Option<i32>) -> String {
    match code {
        Some(code) if (0..0x1_0000).contains(&code) => code.to_string(),
        Some(code) => format!("{:#010X}", code as u32).replacen("0X", "0x", 1),
        None => "unknown".into(),
    }
}

/// [`plan`], with the Rust supervisor first when the switch chooses it: the app's own exe, `--server`, which
/// then runs the install's command (`ServerPythonw` and `ServerArgs`) itself. Should that fail to start, the
/// Python ways follow (the voice's `start-server.cmd` and the task hand over to the Rust one themselves); should it
/// start and then fail, see [`gives_way`].
pub fn plan_with_engine(
    engine: Engine,
    app_exe: &str,
    settings: &ServerSettings,
    start_command: Option<&str>,
    test_only: bool,
    fs: &impl Files,
) -> Vec<Launch> {
    let mut ways = plan(settings, start_command, test_only, fs);
    if engine == Engine::Rust
        && let (Some(pythonw), Some(_), Some(dir)) = (&settings.pythonw, &settings.args, &settings.dir)
        && fs.exists(pythonw)
    {
        ways.insert(
            0,
            Launch::Direct {
                exe: app_exe.to_string(),
                args: SERVER_ARG.to_string(),
                dir: dir.clone(),
                venv: None,
            },
        );
    }
    ways
}

/// How the bridge and the app reach the server (R2): `Transport` under `HKCU` or `HKLM\SOFTWARE\KafkaTTS`.
pub const TRANSPORT_VALUE: &str = "Transport";
/// The named pipe the Rust supervisor serves with `Transport` pipe, up to the user's SID.
pub const PIPE_PREFIX: &str = r"\\.\pipe\KafkaTTS-";

/// The pipe of the account with this SID, which alone may open it. Pipe names are the whole PC's: with one name for
/// all, the second person signed in to a PC would have no server. The bridge makes the same name.
pub fn pipe_name(sid: &str) -> String {
    format!("{PIPE_PREFIX}{sid}")
}

/// How the bridge and the app reach the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    /// HTTP on 127.0.0.1:41729, a connection per line: as every install before R2, and always with the Python
    /// supervisor.
    Http,
    /// HTTP/1.1 over the user's pipe ([`pipe_name`]), kept open between lines; TCP then answers only `GET /health`.
    /// The default with the Rust supervisor (task B2.12).
    Pipe,
}

/// The transport when `Transport` is not set, or says something else (the bridge has it too: see [`DEFAULT_ENGINE`]).
pub const DEFAULT_TRANSPORT: Transport = Transport::Pipe;

/// The transport from the player's value and the machine's, as [`engine`] reads them: `pipe` or `http`, else
/// [`DEFAULT_TRANSPORT`]; the pipe only with the Rust supervisor, the one that serves it. The bridge reads the same
/// values by the same rule.
pub fn transport(user: Option<&str>, machine: Option<&str>, engine: Engine) -> Transport {
    let wanted = match chosen(user, machine) {
        v if v.eq_ignore_ascii_case("pipe") => Transport::Pipe,
        v if v.eq_ignore_ascii_case("http") => Transport::Http,
        _ => DEFAULT_TRANSPORT,
    };
    match engine {
        Engine::Rust => wanted,
        Engine::Python => Transport::Http,
    }
}

/// Speed work of the own voice (GPT-SoVITS) that changes a line's samples, to be tried before anyone gets it:
/// `SpeedTrial` under `HKCU` or `HKLM\SOFTWARE\KafkaTTS` (a proposal: `docs/PHASE2_DECISIONS.md`, 2026-12-24).
pub const SPEED_TRIAL_VALUE: &str = "SpeedTrial";

/// What of that speed work is tried. Nothing, until the owner has heard it and says otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpeedTrial {
    /// The decoder's inputs padded to fixed lengths, on a card through DirectML.
    pub padding: bool,
    /// A sentence's sound in pieces while the rest is made, on a card.
    pub chunks: bool,
}

/// The trial from the player's value and the machine's, as [`engine`] reads them: `padding`, `chunks` or `both`. Not
/// set, `off` or anything else is nothing: a value this build does not know never changes how a voice sounds.
pub fn speed_trial(user: Option<&str>, machine: Option<&str>) -> SpeedTrial {
    let (padding, chunks) = match chosen(user, machine) {
        v if v.eq_ignore_ascii_case("padding") => (true, false),
        v if v.eq_ignore_ascii_case("chunks") => (false, true),
        v if v.eq_ignore_ascii_case("both") => (true, true),
        _ => (false, false),
    };
    SpeedTrial { padding, chunks }
}

/// The voice token's registry key under `HKLM`.
pub fn voice_token_key(token_key: &str) -> String {
    format!(r"SOFTWARE\Microsoft\Speech\Voices\Tokens\{token_key}")
}

fn is_sep(c: char) -> bool {
    c == '\\' || c == '/'
}

fn parent(path: &str) -> Option<&str> {
    let trimmed = path.trim_end_matches(is_sep);
    let at = trimmed.rfind(is_sep)?;
    Some(&trimmed[..at])
}

fn leaf(path: &str) -> &str {
    let trimmed = path.trim_end_matches(is_sep);
    trimmed.rfind(is_sep).map_or(trimmed, |at| &trimmed[at + 1..])
}

fn join(dir: &str, name: &str) -> String {
    format!("{}\\{name}", dir.trim_end_matches(is_sep))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_installed_exe_without_a_server_script_starts_natively() {
        let root = std::env::temp_dir().join(format!("Koaxia server 音 {}", std::process::id()));
        let app = root.join(crate::install::names::APP_EXE);
        let script = root.join("server").join(SERVER_SCRIPT);
        let scripts = root.join("venv").join("Scripts");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(root.join("server")).unwrap();
        std::fs::write(&app, []).unwrap();
        std::fs::write(&script, []).unwrap();
        assert!(!native_install(&app, &root), "even if the old venv is missing");

        std::fs::remove_file(&script).unwrap();
        assert!(native_install(&app, &root));
        std::fs::create_dir_all(&scripts).unwrap();
        std::fs::write(scripts.join("pythonw.exe"), []).unwrap();
        assert!(native_install(&app, &root), "even if the old venv is present");
        assert!(!native_install(&root.join("true_kafka_tts.exe"), &root));
        assert!(!native_install(&app, &root.join("other")));
        assert!(!native_install(
            &root.join("app").join(crate::install::names::APP_EXE),
            &root
        ));
        assert_eq!(
            native_plan(&app),
            [Launch::Direct {
                exe: app.display().to_string(),
                args: "--server".into(),
                dir: root.display().to_string(),
                venv: None,
            }]
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_window_failure_names_webview2_and_where_to_get_it() {
        for tray in [true, false] {
            let text = window_failed_text(tray);
            assert!(text.contains("WebView2 Runtime"));
            assert!(text.contains(WEBVIEW2_BOOTSTRAPPER));
            assert!(text.contains("The voice in WoW works without it"));
            assert!(text.starts_with("Koaxia TTS cannot open its window"), "{text}");
            assert!(
                text.ends_with("then open Koaxia TTS again from the Start menu (Koaxia TTS)."),
                "{text}"
            );
        }
        assert!(window_failed_text(true).contains("and Koaxia TTS stays in the tray"));
        assert!(window_failed_text(false).contains("and Koaxia TTS closes now"));
    }
    use std::collections::BTreeMap;

    /// A file system in memory, for tests: path (with `\`) -> contents. `/` in a path asked for reads as `\`,
    /// as Windows reads it.
    #[derive(Default)]
    struct FakeFiles(BTreeMap<String, String>);

    impl Files for FakeFiles {
        fn exists(&self, path: &str) -> bool {
            self.0.contains_key(&path.replace('/', "\\"))
        }
        fn read(&self, path: &str) -> Option<String> {
            self.0.get(&path.replace('/', "\\")).cloned()
        }
    }

    const VENV_PYW: &str = r"C:\Kafka\venv\Scripts\pythonw.exe";
    const BASE_PYW: &str = r"C:\Python312\pythonw.exe";

    fn kit(with_base: bool) -> FakeFiles {
        let mut files = BTreeMap::new();
        files.insert(VENV_PYW.to_string(), String::new());
        files.insert(
            r"C:\Kafka\venv\pyvenv.cfg".to_string(),
            "home = C:\\Python312\r\ninclude-system-site-packages = false\r\nversion = 3.12.7\r\n".into(),
        );
        if with_base {
            files.insert(BASE_PYW.to_string(), String::new());
        }
        FakeFiles(files)
    }

    fn settings() -> ServerSettings {
        ServerSettings {
            pythonw: Some(VENV_PYW.into()),
            args: Some(r#""C:\Kafka\server\kafka_server.py" --port 41729"#.into()),
            dir: Some(r"C:\Kafka\server".into()),
        }
    }

    #[test]
    fn the_base_interpreter_comes_from_pyvenv_cfg() {
        assert_eq!(base_pythonw(VENV_PYW, &kit(true)).as_deref(), Some(BASE_PYW));
        // The file pyvenv.cfg names must be there.
        assert_eq!(base_pythonw(VENV_PYW, &kit(false)), None);
        // Any case and spacing, a trailing separator on home, and forward slashes.
        let mut fs = kit(true);
        fs.0.insert(
            r"C:\Kafka\venv\pyvenv.cfg".into(),
            "version = 3.12\n  HOME=C:\\Python312\\  \n".into(),
        );
        assert_eq!(base_pythonw(VENV_PYW, &fs).as_deref(), Some(BASE_PYW));
        assert_eq!(
            base_pythonw("C:/Kafka/venv/Scripts/pythonw.exe", &fs).as_deref(),
            Some(BASE_PYW)
        );
        // No pyvenv.cfg, no home line, or a path too short to have one.
        assert_eq!(base_pythonw(r"C:\Python312\pythonw.exe", &kit(true)), None);
        assert_eq!(pyvenv_homes("version = 3.12\nhome =\n").next(), None);
        // A first home without the interpreter: the next one.
        fs.0.insert(
            r"C:\Kafka\venv\pyvenv.cfg".into(),
            "home = D:\\Gone\nhome = C:\\Python312\n".into(),
        );
        assert_eq!(base_pythonw(VENV_PYW, &fs).as_deref(), Some(BASE_PYW));
        assert_eq!(base_pythonw("pythonw.exe", &kit(true)), None);
        // python.exe in the venv: python.exe from home.
        assert_eq!(
            join(
                pyvenv_homes("home = D:\\Py").next().unwrap(),
                leaf(r"C:\v\Scripts\python.exe")
            ),
            r"D:\Py\python.exe"
        );
    }

    #[test]
    fn started_on_the_base_interpreter_as_the_venv() {
        let ways = plan(&settings(), None, false, &kit(true));
        assert_eq!(
            ways[0],
            Launch::Direct {
                exe: BASE_PYW.into(),
                args: settings().args.unwrap(),
                dir: r"C:\Kafka\server".into(),
                venv: Some(VENV_PYW.into()),
            }
        );
        assert_eq!(ways[1], Launch::Task);
        // Without the base one: the venv's own pythonw, and no __PYVENV_LAUNCHER__.
        let ways = plan(&settings(), None, false, &kit(false));
        assert!(matches!(&ways[0], Launch::Direct { exe, venv: None, .. } if exe == VENV_PYW));
    }

    #[test]
    fn then_the_start_command_then_the_task() {
        let cmd = r#""C:\Windows\System32\cmd.exe" /d /s /c ""C:\Kafka\start-server.cmd"""#;
        // The install's pythonw is gone: not direct.
        let ways = plan(&settings(), Some(cmd), false, &FakeFiles::default());
        assert_eq!(
            ways,
            vec![
                Launch::Command {
                    exe: r"C:\Windows\System32\cmd.exe".into(),
                    args: r#"/d /s /c ""C:\Kafka\start-server.cmd"""#.into()
                },
                Launch::Task,
            ]
        );
        assert_eq!(ways.iter().map(Launch::how).collect::<Vec<_>>(), ["command", "task"]);
        // Any value missing: not direct.
        for missing in 0..3 {
            let mut s = settings();
            match missing {
                0 => s.pythonw = None,
                1 => s.args = None,
                _ => s.dir = None,
            }
            assert_eq!(plan(&s, None, false, &kit(true)), vec![Launch::Task]);
        }
        // A StartCommand that is not "exe" args is skipped.
        assert_eq!(
            plan(&ServerSettings::default(), Some("cmd.exe /c x"), false, &kit(true)),
            vec![Launch::Task]
        );
    }

    #[test]
    fn a_test_run_only_starts_directly() {
        assert!(matches!(
            plan(&settings(), Some(r#""cmd.exe" /c x"#), true, &kit(true)).as_slice(),
            [Launch::Direct { .. }]
        ));
        assert!(plan(&settings(), Some(r#""cmd.exe" /c x"#), true, &FakeFiles::default()).is_empty());
    }

    #[test]
    fn test_values_come_from_the_environment() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |name: &str| vars.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string())
        };
        assert_eq!(ServerSettings::from_test_env(env(&[])), None);
        assert_eq!(ServerSettings::from_test_env(env(&[(TEST_ARGS_ENV, "  ")])), None);
        let s = ServerSettings::from_test_env(env(&[
            (TEST_PYTHONW_ENV, "p.exe"),
            (TEST_ARGS_ENV, "a"),
            (TEST_DIR_ENV, "d"),
        ]));
        assert_eq!(
            s,
            Some(ServerSettings {
                pythonw: Some("p.exe".into()),
                args: Some("a".into()),
                dir: Some("d".into())
            })
        );
        assert_eq!(test_port(env(&[(TEST_PORT_ENV, " 41800 ")])), Some(41800));
        assert_eq!(test_port(env(&[(TEST_PORT_ENV, "0")])), None);
        assert_eq!(test_port(env(&[(TEST_PORT_ENV, "port")])), None);
        assert_eq!(test_port(env(&[])), None);
    }

    #[test]
    fn browser_args_only_for_a_test() {
        assert_eq!(browser_args(|_| None), None);
        assert_eq!(browser_args(|_| Some("  ".into())), None);
        let args =
            |value: &'static str| browser_args(move |name| (name == TEST_BROWSER_ARGS_ENV).then(|| value.into()));
        assert_eq!(
            args("--remote-debugging-port=9222"),
            Some(format!("{DEFAULT_BROWSER_ARGS} --remote-debugging-port=9222"))
        );
        // Only the port: nothing else the variable might carry reaches WebView2.
        assert_eq!(
            args(" --remote-debugging-port=9222  --force-prefers-reduced-motion "),
            Some(format!("{DEFAULT_BROWSER_ARGS} --remote-debugging-port=9222"))
        );
        assert_eq!(
            args("--remote-debugging-address=0.0.0.0 --load-extension=x --remote-debugging-port=9222"),
            Some(format!("{DEFAULT_BROWSER_ARGS} --remote-debugging-port=9222"))
        );
        assert_eq!(
            args("--remote-debugging-port=0 --remote-debugging-port=x --no-sandbox"),
            None
        );
    }

    #[test]
    fn start_commands() {
        assert_eq!(
            parse_start_command(r#""a b.exe"   x "y""#),
            Some(("a b.exe".into(), r#"x "y""#.into()))
        );
        assert_eq!(parse_start_command(r#""a.exe""#), Some(("a.exe".into(), String::new())));
        assert_eq!(parse_start_command(r#""" x"#), None);
        assert_eq!(parse_start_command(r#""unclosed"#), None);
        assert_eq!(parse_start_command("a.exe x"), None);
    }

    #[test]
    fn server_processes_by_name_and_command_line() {
        // PowerShell is held to the same table (install/tests/test_elevated_runs.py).
        let table = include_str!("../../../install/tests/process_vectors.txt");
        let mut seen = 0;
        for row in table.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
            let [what, image, line] = row.splitn(3, " | ").collect::<Vec<_>>()[..] else {
                panic!("{row}")
            };
            assert_eq!(is_server_process(image, line), what == "server", "{row}");
            assert!(what != "server" || may_be_server(image), "{row}");
            if APP_IMAGES.contains(&image.to_ascii_lowercase().as_str()) {
                use crate::install::rules::{Role, role};
                assert_eq!(role(line) == Role::App, what == "app", "{row}");
            }
            seen += 1;
        }
        assert!(seen > 20);
        assert_eq!(
            voice_token_key(DEFAULT_TOKEN_KEY),
            r"SOFTWARE\Microsoft\Speech\Voices\Tokens\SpokenPlayers_kafka"
        );
        assert!(may_be_server("pythonw.exe") && may_be_server("True Kafka TTS.exe") && !may_be_server("Wow.exe"));
    }

    #[test]
    fn a_rust_supervisor_that_fails_at_once_gives_way() {
        let soon = Duration::from_secs(3);
        assert!(gives_way(soon, Some(2)) && gives_way(soon, Some(-1073740791)) && gives_way(soon, None));
        assert!(!gives_way(soon, Some(0)), "it ended as asked");
        assert!(!gives_way(soon, Some(PLACE_TAKEN)), "another server runs");
        assert!(
            !gives_way(QUICK_FAILURE, Some(2)),
            "it ran: the watchdog starts it again"
        );
        // The launcher does the same for a server that the task or the voice started (line by line: a checkout on
        // Windows has other line ends)
        let says = |want: String| {
            include_str!("../../../server/kafka_server.py")
                .lines()
                .any(|line| line == want)
        };
        assert!(says(format!("QUICK_FAILURE_S = {:.1}", QUICK_FAILURE.as_secs_f64())));
        assert!(says(format!("PLACE_TAKEN = {PLACE_TAKEN}")));
        assert!(says(format!("SUPERVISOR_ENV = \"{SUPERVISOR_ENV}\"")));
        assert_eq!(
            [Some(0), Some(2), Some(-1073741819), Some(-1073740791), None].map(exit_code_text),
            ["0", "2", "0xC0000005", "0xC0000409", "unknown"]
        );
        assert_eq!(
            pipe_name("S-1-5-21-1-2-3-1001"),
            r"\\.\pipe\KafkaTTS-S-1-5-21-1-2-3-1001"
        );
    }

    /// The table the launcher's and the bridge's tests read as well, so that none of the three changes alone.
    #[test]
    fn the_switches_mean_what_they_mean_everywhere() {
        let mut cases = 0;
        for line in include_str!("../../../server/tests/switch_vectors.txt").lines() {
            if line.trim_start().starts_with('#') || line.trim().is_empty() {
                continue;
            }
            let cells: Vec<Option<&str>> = line
                .split('|')
                .map(str::trim)
                .map(|cell| (cell != "-").then(|| cell.trim_matches('"')))
                .collect();
            let [
                user_engine,
                engine_,
                user_transport,
                transport_,
                want_engine,
                want_transport,
            ] = cells[..]
            else {
                panic!("not six cells: {line}");
            };
            let got = engine(user_engine, engine_);
            let name = match got {
                Engine::Rust => "rust",
                Engine::Python => "python",
            };
            assert_eq!(Some(name), want_engine, "{line}");
            let name = match transport(user_transport, transport_, got) {
                Transport::Pipe => "pipe",
                Transport::Http => "http",
            };
            assert_eq!(Some(name), want_transport, "{line}");
            cases += 1;
        }
        assert!(cases >= 29, "{cases}");
    }

    #[test]
    fn no_speed_trial_unless_it_is_asked_for_by_name() {
        let trial = |padding, chunks| SpeedTrial { padding, chunks };
        assert_eq!(SpeedTrial::default(), trial(false, false));
        for nothing in [
            None,
            Some(""),
            Some("  "),
            Some("off"),
            Some("on"),
            Some("1"),
            Some("chunk"),
            Some("true"),
        ] {
            assert_eq!(speed_trial(nothing, None), trial(false, false), "{nothing:?}");
            assert_eq!(speed_trial(None, nothing), trial(false, false), "{nothing:?}");
        }
        assert_eq!(speed_trial(Some("padding"), None), trial(true, false));
        assert_eq!(speed_trial(Some(" Chunks "), None), trial(false, true));
        assert_eq!(speed_trial(None, Some("BOTH")), trial(true, true));
        // The player's value counts before the machine's, and an empty one of theirs leaves the machine's.
        assert_eq!(speed_trial(Some("off"), Some("both")), trial(false, false));
        assert_eq!(speed_trial(Some(""), Some("chunks")), trial(false, true));
    }

    #[test]
    fn the_rust_supervisor_is_started_first_when_chosen() {
        let fs = FakeFiles(BTreeMap::from([(
            r"C:\K\venv\Scripts\pythonw.exe".to_string(),
            String::new(),
        )]));
        let settings = ServerSettings {
            pythonw: Some(r"C:\K\venv\Scripts\pythonw.exe".into()),
            args: Some(r#""C:\K\server\kafka_server.py" --piper p.onnx"#.into()),
            dir: Some(r"C:\K\server".into()),
        };
        let app = r"C:\K\True Kafka TTS.exe";
        let rust = plan_with_engine(Engine::Rust, app, &settings, None, false, &fs);
        assert_eq!(
            rust[0],
            Launch::Direct {
                exe: app.into(),
                args: "--server".into(),
                dir: r"C:\K\server".into(),
                venv: None
            }
        );
        assert_eq!(rust[1..], plan(&settings, None, false, &fs)[..]);
        assert_eq!(
            rust.iter().map(Launch::is_rust_supervisor).collect::<Vec<_>>(),
            [true, false, false]
        );
        assert_eq!(
            plan_with_engine(Engine::Python, app, &settings, None, false, &fs),
            plan(&settings, None, false, &fs)
        );
        // Without the install's command there is nothing for --server to run: the Python ways only
        let none = ServerSettings::default();
        assert_eq!(
            plan_with_engine(Engine::Rust, app, &none, None, false, &fs),
            plan(&none, None, false, &fs)
        );
    }
}

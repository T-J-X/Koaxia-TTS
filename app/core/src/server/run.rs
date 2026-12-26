//! `Koaxia TTS.exe --server ...`: headless (no window, no tray), one server per port. A port of
//! `run_supervisor` in `kafka_server.py`.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::cli::{self, Args};
use super::log::{self, Log};
use super::models::ModelManager;
use super::piper::{Piper, Program};
use super::proc::Spawner;
use super::settings;
use super::supervisor::Supervisor;
use super::textnorm::LexiconFile;
use super::timings::Timings;
use super::voices::{OwnVoices, VoiceCheck};
use super::worker::{self, Worker};
use crate::PRODUCT_NAME;
use crate::launch::{PLACE_TAKEN, Transport};

/// The transport the server is to serve (R2): the `Transport` setting (the pipe only with a Rust supervisor),
/// or in a test build `KAFKA_TTS_TEST_TRANSPORT`; and the pipe's name, `KAFKA_TTS_TEST_PIPE` in a test build.
fn transport() -> (Transport, String) {
    #[cfg(windows)]
    let mine = crate::win::pipe::my_name();
    #[cfg(not(windows))]
    let mine = crate::launch::PIPE_PREFIX;
    let name = super::hooks::test_env("KAFKA_TTS_TEST_PIPE").unwrap_or_else(|| mine.to_string());
    if let Some(chosen) = super::hooks::test_env("KAFKA_TTS_TEST_TRANSPORT") {
        let pipe = chosen.trim().eq_ignore_ascii_case("pipe");
        return (if pipe { Transport::Pipe } else { Transport::Http }, name);
    }
    #[cfg(windows)]
    {
        (crate::win::settings::transport(), name)
    }
    #[cfg(not(windows))]
    {
        (Transport::Http, name)
    }
}

/// The marker Quit in the app leaves (`launch.py`'s `QUIT_FLAG_NAME`).
pub const QUIT_FLAG_NAME: &str = "app-quit.flag";

/// `%LOCALAPPDATA%\KafkaTTS\server.log` (`~/.local/state/KafkaTTS/server.log` elsewhere), as
/// `default_log_path` in kafka_server.py.
pub fn default_log_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".local")
                .join("state")
        });
    base.join("KafkaTTS").join("server.log")
}

/// The command an Alpha install wrote for the Python server (`ServerPythonw`, `ServerArgs`).
fn installed_command() -> Option<(String, Vec<String>)> {
    #[cfg(windows)]
    {
        let (settings, _) = crate::win::settings::installed_server();
        Some((settings.pythonw?, cli::split_command_line(&settings.args?)))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn default_python() -> String {
    if cfg!(windows) {
        "pythonw.exe".into()
    } else {
        "python3".into()
    }
}

#[cfg(any(windows, all(debug_assertions, feature = "test-hooks")))]
fn native_options(argv: &[String]) -> Option<Result<Args, String>> {
    // The stand-in supervisor exercises the installed layout without reading or
    // writing this PC's registry. Even a release build with test hooks excludes it.
    #[cfg(all(debug_assertions, feature = "test-hooks"))]
    if let Some(root) = super::hooks::test_env("KAFKA_TTS_TEST_INSTALL") {
        let Ok(exe) = std::env::current_exe() else {
            return Some(Err("cannot locate the test server".into()));
        };
        if !crate::launch::native_install(&exe, Path::new(&root)) {
            return Some(Err("expected the test server in a native install".into()));
        }
        let saved = super::hooks::test_env(crate::launch::TEST_ARGS_ENV);
        return Some(cli::native(exe, argv, saved.as_deref(), None));
    }
    #[cfg(windows)]
    if let Some(exe) = crate::win::settings::native_server_exe() {
        use crate::win::settings::{installed_port, server_args};
        return Some(cli::native(exe, argv, server_args().as_deref(), installed_port()));
    }
    None
}

/// Runs the supervisor until it is stopped. Returns the process's exit code: 0, or 2 for a bad option or a
/// port that cannot be had (as the Python server). `check` says whether a voice of the player's own can be spoken with.
pub fn main(argv: Vec<String>, check: VoiceCheck) -> i32 {
    #[cfg(any(windows, all(debug_assertions, feature = "test-hooks")))]
    if let Some(options) = native_options(&argv) {
        return match options {
            Ok(args) => run(&args, check),
            Err(reason) => {
                let text = format!("{PRODUCT_NAME} --server: {reason}");
                eprintln!("{text}");
                log::note_startup_failure(&default_log_path(), &text);
                2
            }
        };
    }
    let mut argv = argv;
    let mut python_from_install = None;
    if argv.is_empty() {
        match installed_command() {
            Some((python, args)) => {
                python_from_install = Some(python);
                argv = args;
            }
            None => {
                eprintln!("kafka_server.py: error: no server command given and none installed");
                log::note_startup_failure(&default_log_path(), "no server command given and none installed");
                return 2;
            }
        }
    }
    let port_env = std::env::var(cli::PORT_ENV).ok();
    let mut args = match cli::parse(&argv, port_env.as_deref()) {
        Ok(a) => a,
        Err(e) => {
            let text = format!("kafka_server.py: error: {e}");
            eprintln!("{text}");
            log::note_startup_failure(&default_log_path(), &text);
            return 2;
        }
    };
    if let cli::Server::Script { python, .. } = &mut args.server
        && python.is_none()
    {
        *python = python_from_install;
    }
    run(&args, check)
}

/// Choose the catalog and both child programs together. Only an Alpha server
/// looks in server/engines or has a Python command it could start.
fn voices(args: &Args, state_dir: &Path, log: Arc<Log>, own: OwnVoices) -> (ModelManager, cli::Programs, Program) {
    let dir = args.server_dir();
    match &args.server {
        cli::Server::Native(exe) => {
            log.info("This kit leaves server/engines untouched. It uses the installed voice and your own voices.");
            (
                ModelManager::native(state_dir, &dir.join("voices").join(cli::SOVITS), own),
                cli::Programs::Native(exe.display().to_string()),
                Program::Native(exe.clone()),
            )
        }
        cli::Server::Script { python, script } => {
            let python = python.clone().unwrap_or_else(default_python);
            let bundled = args.checkpoint.as_ref().map(PathBuf::from).filter(|p| p.is_dir());
            (
                ModelManager::new(state_dir, bundled.as_deref(), None)
                    .with_engines(&dir.join("engines"), log)
                    .with_voices(own),
                cli::Programs::Alpha {
                    python: python.clone(),
                    script: script.display().to_string(),
                    own: std::env::current_exe()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default(),
                },
                Program::Python(python),
            )
        }
    }
}

fn run(args: &Args, check: VoiceCheck) -> i32 {
    let log_path = args.log.clone().unwrap_or_else(default_log_path);
    log::note_panics(&log_path);
    #[cfg(windows)]
    crate::win::no_crash_boxes();
    let log = Arc::new(Log::open(&log_path, args.verbose));
    let state_dir = log_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let flag = state_dir.join(QUIT_FLAG_NAME);
    if flag.is_file() {
        // Quit in the app: nothing starts the voice again until the app is opened (it removes the marker)
        log.info(&format!(
            "not starting: {PRODUCT_NAME} was quit ({}); opening the app starts the server",
            flag.display()
        ));
        return 0;
    }
    let saved = settings::load(&state_dir);
    let consistency = args.consistency.clone().unwrap_or(saved.consistency);
    let seed = args.seed.unwrap_or(saved.seed);
    // The supervisor loads no model: with nothing chosen, automatic, so the worker picks by its own model.
    let idle = args.idle_unload_minutes.or(saved.idle_unload_minutes);
    let (models, programs, backup) = voices(args, &state_dir, log.clone(), OwnVoices::of_this_user(check));
    let models = Arc::new(models);
    let worker_log = log_path.with_file_name("qwen.log");
    let mut command = cli::worker_command(&args.raw, &programs);
    command.extend(["--log".into(), worker_log.display().to_string()]);
    if args.consistency.is_none() {
        command.extend(["--consistency".into(), consistency.clone()]);
    }
    if args.seed.is_none() {
        command.extend(["--seed".into(), seed.to_string()]);
    }
    if args.idle_unload_minutes.is_none()
        && let Some(v) = idle.filter(|v| *v != 0.0)
    {
        command.extend(["--idle-unload-minutes".into(), super::pyjson::float_repr(v)]);
    }
    if !args.stub {
        let (checkpoint, backend) = models.active_checkpoint_and_backend();
        command = cli::replace_worker_model_args(&command, &checkpoint, &backend, &programs);
    }
    let t = Timings::from_env();
    let (spawner, no_job) = Spawner::new();
    if let Some(why) = no_job {
        log.error(&why);
    }
    let spawner = Arc::new(spawner);
    let server_dir = args.server_dir();
    let (transport, pipe_name) = transport();
    // Every account on the PC can reach the model worker's port as well as the server's. In pipe mode it answers only
    // calls with this start's key.
    let key = match transport {
        Transport::Http => None,
        Transport::Pipe => match worker::fresh_key() {
            Ok(key) => Some(key),
            Err(e) => {
                log.error(&format!("cannot make a key for the model worker: {e}"));
                return 2;
            }
        },
    };
    let worker = Worker::new(
        command,
        Some(server_dir.clone()),
        Some(log_path.with_file_name("qwen_console.log")),
        Some(state_dir.join("restarts.txt")),
        t.clone(),
        log.clone(),
        spawner.clone(),
    );
    let worker = Arc::new(worker.with_key(key));
    let piper = Arc::new(Piper::new(
        args.piper.clone(),
        backup,
        server_dir,
        Some(log_path.with_file_name("piper_console.log")),
        log.clone(),
        spawner,
        &t,
    ));
    let lex_log = log.clone();
    let lexicon = LexiconFile::new(
        Some(args.lexicon.clone()),
        Box::new(move |p: &Path| {
            lex_log.warning(&format!(
                "{} is not UTF-8: read as Windows-1252 (save it as UTF-8)",
                p.display()
            ))
        }),
    );
    let active_id = models.active_id();
    let sup = Arc::new(Supervisor::new(
        worker,
        programs,
        piper,
        lexicon,
        Some(models),
        Some(state_dir.clone()),
        &consistency,
        seed,
        idle,
        log.clone(),
        t,
    ));
    let host = if args.host == "localhost" {
        "127.0.0.1"
    } else {
        args.host.as_str()
    };
    // The pipe before the port: a client that finds no pipe tries the port, and must find the pipe there by then.
    #[cfg(windows)]
    let pipe = if transport == Transport::Pipe {
        match crate::win::pipe::Listener::bind(&pipe_name) {
            Ok(p) => {
                let note_log = log.clone();
                Some(p.with_note(move |text| note_log.error(text)))
            }
            Err(e) => {
                log.error(&format!("cannot serve the pipe {pipe_name}: {e}"));
                // Anything but a server of this user: the Python one can still serve the port instead
                return if e.kind() == std::io::ErrorKind::AlreadyExists {
                    PLACE_TAKEN
                } else {
                    2
                };
            }
        }
    } else {
        None
    };
    #[cfg(not(windows))]
    if transport == Transport::Pipe {
        log.error(&format!(
            "cannot serve the pipe {pipe_name}: named pipes are Windows only"
        ));
        return 2;
    }
    let listener = match TcpListener::bind((host, args.port)) {
        Ok(l) => Some(l),
        Err(e) => {
            #[cfg(windows)]
            let (held, mine) = {
                use crate::win::owner;
                (owner::port_is_held(args.port), owner::port_is_mine(args.port))
            };
            #[cfg(not(windows))]
            let (held, mine) = (true, true);
            let (why, over_the_pipe) = without_port(&e, held, mine, transport);
            let text = format!("cannot listen on {}:{} ({e}): {why}", args.host, args.port);
            if !over_the_pipe {
                log.error(&text);
                return PLACE_TAKEN;
            }
            log.warning(&format!("{text}. The TTS server runs without it, over its pipe"));
            None
        }
    };
    let place = match &listener {
        Some(l) => format!(
            "listening on http://{}:{}",
            args.host,
            l.local_addr().map_or(args.port, |a| a.port())
        ),
        None => format!("serving {pipe_name}"),
    };
    log.info(&format!(
        "{place} (Piper fallback {}; active model {active_id} in a child process, log {}; supervisor in Rust, pid {})",
        args.piper.as_ref().map_or("None".into(), |p| p.display().to_string()),
        worker_log.display(),
        std::process::id()
    ));
    let handler = sup.clone();
    let handle: super::http::Handler = Arc::new(move |conn: &mut super::http::Conn| handler.handle(conn));
    #[cfg(windows)]
    let pipe_thread = if let Some(pipe) = pipe {
        // R2: every route over the pipe, only GET /health over TCP (the Setup Guide's)
        sup.set_pipe_only(true);
        log.info(&format!(
            "serving {pipe_name} for this user; {}",
            if listener.is_some() {
                "TCP answers only GET /health"
            } else {
                "without the port"
            }
        ));
        let h = handle.clone();
        match super::proc::start_thread("kafkatts-pipe", move || crate::win::pipe::serve(pipe, h)) {
            Ok(thread) => Some(thread),
            Err(e) => {
                log.error(&format!("cannot serve the voice pipe: {e}"));
                return 2;
            }
        }
    } else {
        None
    };
    // The pipe, primary worker and Quit watch cannot recover by polling. A
    // partial startup would leave a process answering health but unable to serve.
    if let Err(e) = sup.start().and_then(|()| watch(sup.clone(), flag)) {
        log.error(&format!("cannot start the voice server: {e}"));
        sup.worker.stop();
        sup.piper.stop();
        return 2;
    }
    if let Some(listener) = listener {
        super::http::serve(listener, handle, Arc::new(AtomicBool::new(false)));
    }
    // Without the port the pipe alone is served, until this process is ended
    #[cfg(windows)]
    if let Some(thread) = pipe_thread {
        let _ = thread.join();
    }
    sup.worker.stop();
    sup.piper.stop();
    0
}

/// What a port that is not to be had means: why, and whether the server runs without it. The port is the whole PC's,
/// and in pipe mode all it does is answer `GET /health`: so there the server runs over its pipe, unless it is another
/// server of this user that has the port. `held`: a program listens on it; `mine`: one of this user's.
fn without_port(e: &std::io::Error, held: bool, mine: bool, transport: Transport) -> (&'static str, bool) {
    let over_the_pipe = transport == Transport::Pipe && !mine;
    // Windows says the same (10013) of a port it keeps for itself and of one that another account holds alone
    let why = if e.raw_os_error() == Some(10013) && !held {
        "Windows has reserved the port (Hyper-V, WSL or Docker): restart the PC, which may free it. If not, install again with a port outside the ranges that netsh interface ipv4 show excludedportrange protocol=tcp lists (install\\Install.cmd -Port NUMBER in the kit)"
    } else if over_the_pipe {
        "another account has it"
    } else {
        "is the server already running?"
    };
    (why, over_the_pipe)
}

/// Once a second, whether anybody asks the server anything or not. Quit in the app leaves the marker and ends the
/// server's processes; should this one be missed, it sees the marker and ends itself (its worker and Piper with it).
/// And a Piper that ended, or did not load, is started again when it is due: with the app closed nobody asks
/// `/health`, and the first line to need Piper would find it down.
fn watch(sup: Arc<Supervisor>, flag: PathBuf) -> std::io::Result<()> {
    super::proc::start_thread("kafkatts-watch", move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            sup.restart_piper_if_needed();
            if flag.is_file() {
                sup.log.info(&format!(
                    "{PRODUCT_NAME} was quit ({}): the server stops",
                    flag.display()
                ));
                sup.worker.stop();
                sup.piper.stop();
                std::process::exit(0);
            }
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_native_install_uses_the_installed_voice_and_the_same_exe_for_both_workers() {
        let root = std::env::temp_dir().join(format!("Koaxia launch 音 {}", std::process::id()));
        let exe = root.join(crate::install::names::APP_EXE);
        let public = root.join("voices").join(cli::SOVITS);
        let engines = root.join("server").join("engines");
        let state = root.join("state");
        let log = state.join("server.log");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir_all(&engines).unwrap();
        std::fs::write(engines.join("old.py"), b"leave alone").unwrap();
        std::fs::create_dir_all(&public).unwrap();
        for file in ["voice.json", "sovits-onnx.json"] {
            std::fs::write(public.join(file), "{}").unwrap();
        }
        let args = cli::native(exe.clone(), &[], None, None).unwrap();
        let own = OwnVoices::in_folder(&root.join("own"), |_| true);
        let (models, programs, backup) = voices(&args, &state, Arc::new(Log::open(&log, false)), own);
        let (checkpoint, backend) = models.active_checkpoint_and_backend();
        assert_eq!(checkpoint, public.to_string_lossy());
        assert_eq!(backend, cli::SOVITS);
        let start = cli::worker_command(&args.raw, &programs);
        let cmd = cli::replace_worker_model_args(&start, &checkpoint, &backend, &programs);
        assert_eq!(
            cmd,
            [
                exe.to_str().unwrap(),
                "--voice-worker",
                "--checkpoint",
                &checkpoint,
                "--backend",
                cli::SOVITS,
            ]
        );
        assert!(matches!(backup, Program::Native(path) if path == exe));
        assert_eq!(std::fs::read(engines.join("old.py")).unwrap(), b"leave alone");
        assert!(std::fs::read_to_string(log).unwrap().contains("server/engines"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_explicit_script_keeps_the_alpha_workers() {
        let root = std::env::temp_dir().join(format!("Koaxia alpha {}", std::process::id()));
        let script = root.join("server").join(crate::launch::SERVER_SCRIPT);
        let argv = [
            "--python".into(),
            "py.exe".into(),
            script.display().to_string(),
            "--stub".into(),
        ];
        let args = cli::parse(&argv, None).unwrap();
        let (_, programs, backup) = voices(&args, &root, Arc::new(Log::none()), OwnVoices::none());
        assert_eq!(
            cli::worker_command(&args.raw, &programs),
            ["py.exe", script.to_str().unwrap(), "--worker", "--stub"]
        );
        assert!(matches!(backup, Program::Python(python) if python == "py.exe"));
    }

    #[test]
    fn a_port_that_is_not_to_be_had_is_explained_by_who_has_it() {
        let (in_use, refused) = (10048, 10013);
        let why = |code, held, mine, transport| {
            let (why, over_the_pipe) = without_port(&std::io::Error::from_raw_os_error(code), held, mine, transport);
            (why.split_whitespace().next().unwrap(), over_the_pipe)
        };
        // (what Windows says, a program listens there, it is this user's)
        assert_eq!(why(in_use, true, true, Transport::Http), ("is", false));
        assert_eq!(why(in_use, true, false, Transport::Http), ("is", false));
        assert_eq!(why(refused, false, false, Transport::Http), ("Windows", false));
        assert_eq!(why(in_use, true, true, Transport::Pipe), ("is", false));
        assert_eq!(why(in_use, true, false, Transport::Pipe), ("another", true));
        assert_eq!(why(refused, true, false, Transport::Pipe), ("another", true));
        assert_eq!(why(refused, false, false, Transport::Pipe), ("Windows", true));
    }
}

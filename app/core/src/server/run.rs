//! `True Kafka TTS.exe --server ...`: headless (no window, no tray), one server per port. A port of
//! `run_supervisor` in `kafka_server.py`.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::cli::{self, Args};
use super::log::{self, Log};
use super::models::ModelManager;
use super::piper::Piper;
use super::proc::Spawner;
use super::settings;
use super::supervisor::Supervisor;
use super::textnorm::LexiconFile;
use super::timings::Timings;
use super::worker::{self, Worker};
use crate::launch::{PIPE_NAME, Transport};

/// The transport the server is to serve (R2): the `Transport` setting (the pipe only with `ServerEngine` rust),
/// or in a test build `KAFKA_TTS_TEST_TRANSPORT`; and the pipe's name, `KAFKA_TTS_TEST_PIPE` in a test build.
fn transport() -> (Transport, String) {
    let name = super::hooks::test_env("KAFKA_TTS_TEST_PIPE").unwrap_or_else(|| PIPE_NAME.to_string());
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

/// The interpreter and arguments the install wrote for the Python server (`ServerPythonw`, `ServerArgs`), used
/// when `--server` comes alone.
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

/// Runs the supervisor until it is stopped. Returns the process's exit code: 0, or 2 for a bad option or a
/// port that cannot be had (as the Python server).
pub fn main(argv: Vec<String>) -> i32 {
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
    let args = match cli::parse(&argv, port_env.as_deref()) {
        Ok(a) => a,
        Err(e) => {
            let text = format!("kafka_server.py: error: {e}");
            eprintln!("{text}");
            log::note_startup_failure(&default_log_path(), &text);
            return 2;
        }
    };
    let python = args
        .python
        .clone()
        .or(python_from_install)
        .unwrap_or_else(default_python);
    run(&args, &python)
}

fn run(args: &Args, python: &str) -> i32 {
    let log_path = args.log.clone().unwrap_or_else(default_log_path);
    let log = Arc::new(Log::open(&log_path, args.verbose));
    let state_dir = log_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let flag = state_dir.join(QUIT_FLAG_NAME);
    if flag.is_file() {
        // Quit in the app: nothing starts the voice again until the app is opened (it removes the marker)
        log.info(&format!(
            "not starting: True Kafka TTS was quit ({}); opening the app starts the server",
            flag.display()
        ));
        return 0;
    }
    let saved = settings::load(&state_dir);
    let consistency = args.consistency.clone().unwrap_or(saved.consistency);
    let seed = args.seed.unwrap_or(saved.seed);
    // The supervisor loads no model: with nothing chosen, automatic, so the worker picks by its own model.
    let idle = args.idle_unload_minutes.or(saved.idle_unload_minutes);
    let bundled = args.checkpoint.as_ref().map(PathBuf::from).filter(|p| p.is_dir());
    let models = Arc::new(
        ModelManager::new(&state_dir, bundled.as_deref(), None)
            .with_engines(&args.server_dir().join("engines"), log.clone()),
    );
    let worker_log = log_path.with_file_name("qwen.log");
    let mut command = cli::worker_command(&args.raw, &args.script.display().to_string(), python);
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
        command = cli::replace_worker_model_args(&command, &checkpoint, &backend);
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
        python.to_string(),
        server_dir,
        Some(log_path.with_file_name("piper_console.log")),
        log.clone(),
        spawner,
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
    let listener = match TcpListener::bind((host, args.port)) {
        Ok(l) => l,
        Err(e) => {
            let why = if e.raw_os_error() == Some(10013) {
                "Windows has reserved the port (Hyper-V, WSL or Docker): see netsh interface ipv4 show excludedportrange protocol=tcp, and reinstall with another -Port"
            } else {
                "is the server already running?"
            };
            log.error(&format!("cannot listen on {}:{} ({e}): {why}", args.host, args.port));
            return 2;
        }
    };
    #[cfg(windows)]
    let pipe = if transport == Transport::Pipe {
        match crate::win::pipe::Listener::bind(&pipe_name) {
            Ok(p) => {
                let note_log = log.clone();
                Some(p.with_note(move |text| note_log.error(text)))
            }
            Err(e) => {
                log.error(&format!(
                    "cannot serve the pipe {pipe_name} ({e}): is the server already running, or has another program taken the name?"
                ));
                return 2;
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
    let port = listener.local_addr().map_or(args.port, |a| a.port());
    log.info(&format!(
        "listening on http://{}:{port} (Piper fallback {}; active model {active_id} in a child process, log {}; supervisor in Rust, pid {})",
        args.host,
        args.piper.as_ref().map_or("None".into(), |p| p.display().to_string()),
        worker_log.display(),
        std::process::id()
    ));
    let handler = sup.clone();
    let handle: super::http::Handler = Arc::new(move |conn: &mut super::http::Conn| handler.handle(conn));
    #[cfg(windows)]
    if let Some(pipe) = pipe {
        // R2: every route over the pipe, only GET /health over TCP (the Setup Guide's)
        sup.set_pipe_only(true);
        log.info(&format!(
            "serving {pipe_name} for this user; TCP answers only GET /health"
        ));
        let h = handle.clone();
        let _ = std::thread::Builder::new()
            .name("kafkatts-pipe".into())
            .spawn(move || crate::win::pipe::serve(pipe, h));
    }
    sup.start();
    watch_quit_flag(sup.clone(), flag);
    super::http::serve(listener, handle, Arc::new(AtomicBool::new(false)));
    sup.worker.stop();
    sup.piper.stop();
    0
}

/// Quit in the app leaves the marker and ends the server's processes; should this one be missed, it sees the
/// marker and ends itself (its worker and Piper with it).
fn watch_quit_flag(sup: Arc<Supervisor>, flag: PathBuf) {
    let _ = std::thread::Builder::new().name("kafkatts-quit".into()).spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if flag.is_file() {
                sup.log.info(&format!(
                    "True Kafka TTS was quit ({}): the server stops",
                    flag.display()
                ));
                sup.worker.stop();
                sup.piper.stop();
                std::process::exit(0);
            }
        }
    });
}

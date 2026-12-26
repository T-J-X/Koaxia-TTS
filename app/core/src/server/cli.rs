//! `Koaxia TTS.exe --server [--python <interpreter>] <kafka_server.py> <the server's options>`: the options
//! of `kafka_server.py` (`parse_args`), the checks it makes, and the worker's command line built from them
//! (`worker_command`, `replace_worker_model_args`, `replace_worker_voice_args` in supervisor.py). Which program the
//! worker is follows its model: see [`Programs`].
//!
//! With `--server` alone an Alpha install uses its `ServerPythonw` and `ServerArgs`.
//! For a native install only a port is configurable. Both voices live beside the exe.

use std::path::{Path, PathBuf};

use crate::launch::VOICE_WORKER_ARG;

/// GPT-SoVITS v2 Pro, the model this exe speaks with itself: its id, and its `--backend`.
pub const SOVITS: &str = "sovits-v2pro";
/// What makes `kafka_server.py` the worker.
const PYTHON_WORKER_ARG: &str = "--worker";
pub const DEFAULT_PORT: u16 = 41729;
pub const PORT_ENV: &str = "KAFKA_TTS_PORT";

/// The options that take a value (everything `parse_args` declares but the flags below).
const WITH_VALUE: &[&str] = &[
    "--checkpoint",
    "--stub-speed",
    "--stub-load-s",
    "--piper",
    "--parent-pid",
    "--speaker",
    "--ref-audio",
    "--ref-text",
    "--sentence-pause-ms",
    "--comma-pause-ms",
    "--tempo",
    "--tempo-min-chars",
    "--air-db",
    "--air-hz",
    "--seed",
    "--consistency",
    "--temperature",
    "--top-k",
    "--top-p",
    "--repetition-penalty",
    "--host",
    "--port",
    "--device",
    "--dtype",
    "--attn",
    "--backend",
    "--engine",
    "--first-frames",
    "--chunk-frames",
    "--idle-unload-minutes",
    "--cache-mb",
    "--lexicon",
    "--log",
    // This one's own: the interpreter that runs kafka_server.py
    "--python",
];
const FLAGS: &[&str] = &["--stub", "--stub-fail", "--worker", "--no-stream", "--verbose"];

/// The file whose folder the worker runs in.
#[derive(Debug, Clone, PartialEq)]
pub enum Server {
    Script { python: Option<String>, script: PathBuf },
    Native(PathBuf),
}

/// What the supervisor needs from its command line. `raw` is the server's own arguments (without
/// `--python` and the script), from which the worker's are made.
#[derive(Debug, Clone, PartialEq)]
pub struct Args {
    pub server: Server,
    pub raw: Vec<String>,
    pub checkpoint: Option<String>,
    pub stub: bool,
    pub piper: Option<PathBuf>,
    pub host: String,
    pub port: u16,
    pub log: Option<PathBuf>,
    pub verbose: bool,
    pub lexicon: PathBuf,
    /// The value, when given on the command line (it then wins over voice-settings.json).
    pub consistency: Option<String>,
    pub seed: Option<i64>,
    pub idle_unload_minutes: Option<f64>,
}

impl Args {
    /// An Alpha server runs its workers by the script. A native one runs them by the exe.
    pub fn server_dir(&self) -> PathBuf {
        let file = match &self.server {
            Server::Script { script, .. } => script,
            Server::Native(exe) => exe,
        };
        file.parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

/// The installed native server accepts only a port. Read a saved command as a
/// whole, so a leftover Alpha command can supply neither paths nor options.
pub fn native(exe: PathBuf, argv: &[String], saved: Option<&str>, installed_port: Option<u16>) -> Result<Args, String> {
    fn port(args: &[String]) -> Option<u16> {
        let value = match args {
            [name, value] if name == "--port" => value.as_str(),
            [one] => one.strip_prefix("--port=")?,
            _ => return None,
        };
        value.parse::<u16>().ok().filter(|p| *p != 0)
    }
    let port = if argv.is_empty() {
        saved
            .and_then(|line| port(&split_command_line(line)))
            .or(installed_port.filter(|p| *p != 0))
            .unwrap_or(DEFAULT_PORT)
    } else {
        port(argv).ok_or("expected --port and a port from 1 to 65535")?
    };
    let root = exe
        .parent()
        .filter(|_| exe.is_absolute())
        .ok_or("missing installed exe path")?;
    Ok(Args {
        piper: Some(root.join("piper").join(crate::install::names::PIPER_VOICE)),
        lexicon: root.join("server").join(crate::paths::LEXICON),
        server: Server::Native(exe),
        raw: Vec::new(),
        checkpoint: None,
        stub: false,
        host: "127.0.0.1".into(),
        port,
        log: None,
        verbose: false,
        consistency: None,
        seed: None,
        idle_unload_minutes: None,
    })
}

/// Reads the options as argparse does for these (`--name value` or `--name=value`); an error is argparse's
/// "error:" text. `env_port` is `KAFKA_TTS_PORT`.
pub fn parse(args: &[String], env_port: Option<&str>) -> Result<Args, String> {
    let mut values: Vec<(String, String)> = Vec::new();
    let mut flags: Vec<String> = Vec::new();
    let mut positional: Vec<String> = Vec::new();
    let mut raw = Vec::new();
    let mut python = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        if !arg.starts_with("--") || arg == "--" {
            positional.push(arg.clone());
            continue;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) => (n.to_string(), Some(v.to_string())),
            None => (arg.clone(), None),
        };
        if FLAGS.contains(&name.as_str()) {
            if inline.is_some() {
                return Err(format!(
                    "argument {name}: ignored explicit argument '{}'",
                    inline.unwrap_or_default()
                ));
            }
            flags.push(name);
            raw.push(arg.clone());
            continue;
        }
        if !WITH_VALUE.contains(&name.as_str()) {
            return Err(format!("unrecognized arguments: {arg}"));
        }
        let value = match inline {
            Some(v) => v,
            None => {
                let Some(v) = args.get(i).filter(|v| !v.starts_with("--")) else {
                    return Err(format!("argument {name}: expected one argument"));
                };
                i += 1;
                v.clone()
            }
        };
        if name == "--python" {
            python = Some(value);
            continue;
        }
        raw.push(name.clone());
        raw.push(value.clone());
        values.push((name, value));
    }
    let [script] = positional.as_slice() else {
        return Err(if positional.is_empty() {
            "the server's script (kafka_server.py) is missing".into()
        } else {
            format!("unrecognized arguments: {}", positional[1..].join(" "))
        });
    };
    // The last one given wins, as argparse stores it.
    let get = |name: &str| values.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v.clone());
    let flag = |name: &str| flags.iter().any(|f| f == name);
    let float = |name: &str| -> Result<Option<f64>, String> {
        get(name)
            .map(|v| {
                v.trim()
                    .parse::<f64>()
                    .map_err(|_| format!("argument {name}: invalid float value: '{v}'"))
            })
            .transpose()
    };
    let int = |name: &str| -> Result<Option<i64>, String> {
        get(name)
            .map(|v| {
                v.trim()
                    .parse::<i64>()
                    .map_err(|_| format!("argument {name}: invalid int value: '{v}'"))
            })
            .transpose()
    };
    let script = PathBuf::from(script);
    let stub = flag("--stub");
    let checkpoint = get("--checkpoint");
    if !stub && checkpoint.is_none() {
        return Err("--checkpoint is required (or --stub)".into());
    }
    let consistency = get("--consistency");
    if let Some(c) = &consistency
        && !["consistent", "deterministic", "expressive"].contains(&c.as_str())
    {
        return Err(format!(
            "argument --consistency: invalid choice: '{c}' (choose from 'consistent', 'deterministic', 'expressive')"
        ));
    }
    let seed = int("--seed")?;
    let idle = float("--idle-unload-minutes")?;
    if let Some(v) = idle
        && (v.is_nan() || v < 0.0)
    {
        return Err(format!("argument --idle-unload-minutes: {v} is negative"));
    }
    if let Some(t) = float("--temperature")?
        && (t.is_nan() || t <= 0.0)
    {
        return Err("--temperature must be positive".into());
    }
    if let Some(k) = int("--top-k")?
        && k < 0
    {
        return Err("--top-k must be >= 0".into());
    }
    if let Some(p) = float("--top-p")?
        && !(p > 0.0 && p <= 1.0)
    {
        return Err("--top-p must be in (0, 1]".into());
    }
    if let Some(r) = float("--repetition-penalty")?
        && (r.is_nan() || r <= 0.0)
    {
        return Err("--repetition-penalty must be positive".into());
    }
    for name in [
        "--stub-speed",
        "--stub-load-s",
        "--tempo",
        "--air-db",
        "--air-hz",
        "--sentence-pause-ms",
        "--comma-pause-ms",
    ] {
        float(name)?;
    }
    for name in [
        "--parent-pid",
        "--tempo-min-chars",
        "--first-frames",
        "--chunk-frames",
        "--cache-mb",
    ] {
        int(name)?;
    }
    if let Some(r) = get("--ref-audio")
        && !Path::new(&r).is_file()
    {
        return Err(format!("--ref-audio: no such file {r}"));
    }
    if let Some(t) = get("--ref-text") {
        let p = Path::new(&t);
        let looks_like_path = !t.contains(' ') && (t.contains('/') || t.contains('\\'));
        let is_txt = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"));
        if !p.is_file() && (is_txt || looks_like_path) {
            return Err(format!("--ref-text: no such file {t}"));
        }
    }
    let piper = get("--piper").map(PathBuf::from);
    if let Some(p) = &piper
        && !p.is_file()
    {
        return Err(format!("--piper: no such file {}", p.display()));
    }
    let host = get("--host").unwrap_or_else(|| "127.0.0.1".into());
    if !["127.0.0.1", "localhost", "::1"].contains(&host.as_str()) {
        return Err("the server only listens on this PC (127.0.0.1)".into());
    }
    let port = match get("--port").or_else(|| env_port.map(str::to_string)) {
        Some(p) => p
            .trim()
            .parse::<u16>()
            .map_err(|_| format!("argument --port: invalid int value: '{p}'"))?,
        None => DEFAULT_PORT,
    };
    let lexicon = get("--lexicon").map(PathBuf::from).unwrap_or_else(|| {
        script
            .parent()
            .map(|d| d.join("lexicon.txt"))
            .unwrap_or_else(|| PathBuf::from("lexicon.txt"))
    });
    Ok(Args {
        server: Server::Script { python, script },
        raw,
        checkpoint,
        stub,
        piper,
        host,
        port,
        log: get("--log").map(PathBuf::from),
        verbose: flag("--verbose"),
        lexicon,
        consistency,
        seed,
        idle_unload_minutes: idle,
    })
}

/// The options of a worker's command line, read by name: their order changes with the player's settings, and those meant
/// for another model are there too.
pub struct Options(Vec<(String, String)>);

impl Options {
    pub fn read(args: &[String]) -> Options {
        let mut out = Vec::new();
        let mut args = args.iter().peekable();
        while let Some(arg) = args.next() {
            if !arg.starts_with("--") {
                continue;
            }
            out.push(match arg.split_once('=') {
                Some((name, value)) => (name.to_string(), value.to_string()),
                None => {
                    let value = args.next_if(|v| !v.starts_with("--"));
                    (arg.clone(), value.cloned().unwrap_or_default())
                }
            });
        }
        Options(out)
    }

    /// The value of `name`, the last one given; `None` when it is not there or has none.
    pub fn get(&self, name: &str) -> Option<&str> {
        let (_, value) = self.0.iter().rev().find(|(n, _)| n == name)?;
        (!value.is_empty()).then_some(value)
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.iter().any(|(n, _)| n == name)
    }

    /// The value of `name` as a number, `None` for anything else.
    pub fn number<T: std::str::FromStr>(&self, name: &str) -> Option<T> {
        self.get(name)?.trim().parse().ok()
    }
}

/// Drops `names` (with their values, unless given as `--name=value`) from `argv`.
fn drop_options(argv: &[String], names: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip = false;
    for arg in argv {
        if skip {
            skip = false;
            continue;
        }
        let name = arg.split('=').next().unwrap_or(arg);
        if names.contains(&name) {
            skip = !arg.contains('=');
            continue;
        }
        out.push(arg.clone());
    }
    out
}

/// An Alpha install can switch between workers. A native install can only run this exe,
/// including when the user changes the active voice and the worker is restarted.
#[derive(Debug, Clone)]
pub enum Programs {
    Alpha {
        python: String,
        script: String,
        own: String,
    },
    Native(String),
}

impl Programs {
    /// The command line's start for `backend`, up to the argument that makes it a worker.
    fn worker(&self, backend: &str) -> Vec<String> {
        match self {
            Self::Alpha { python, script, .. } if backend != SOVITS => {
                vec![python.clone(), script.clone(), PYTHON_WORKER_ARG.into()]
            }
            Self::Alpha { own, .. } | Self::Native(own) => vec![own.clone(), VOICE_WORKER_ARG.into()],
        }
    }
}

/// `worker_command`: the worker's command line, this server's own options without those that are the
/// supervisor's.
pub fn worker_command(argv: &[String], programs: &Programs) -> Vec<String> {
    let kept = drop_options(argv, &["--piper", "--port", "--log", "--parent-pid", "--host"]);
    let mut out = programs.worker("qwen");
    out.extend(
        kept.into_iter()
            .filter(|a| a.split('=').next() != Some(PYTHON_WORKER_ARG)),
    );
    out
}

/// `replace_worker_model_args`: `--checkpoint` and `--backend` replaced, at the end, and the program that speaks for
/// that backend at the start. The other options stay, those the new program has no use for too: the next model may.
pub fn replace_worker_model_args(argv: &[String], checkpoint: &str, backend: &str, programs: &Programs) -> Vec<String> {
    let options = argv
        .iter()
        .position(|a| a == PYTHON_WORKER_ARG || a == VOICE_WORKER_ARG)
        .map_or(argv, |at| &argv[at + 1..]);
    let mut out = programs.worker(backend);
    out.extend(drop_options(options, &["--checkpoint", "--backend"]));
    out.extend([
        "--checkpoint".into(),
        checkpoint.into(),
        "--backend".into(),
        backend.into(),
    ]);
    out
}

/// `replace_worker_voice_args`: consistency, seed and (when given) the idle unload replaced, at the end;
/// without `preserve_sampling` the sampling overrides go too.
pub fn replace_worker_voice_args(
    argv: &[String],
    consistency: &str,
    seed: i64,
    idle_unload_minutes: Option<f64>,
    preserve_sampling: bool,
) -> Vec<String> {
    let mut drop = vec!["--consistency", "--seed"];
    if idle_unload_minutes.is_some() {
        drop.push("--idle-unload-minutes");
    }
    if !preserve_sampling {
        drop.extend(["--temperature", "--top-k", "--top-p", "--repetition-penalty"]);
    }
    let mut out = drop_options(argv, &drop);
    out.extend([
        "--consistency".into(),
        consistency.into(),
        "--seed".into(),
        seed.to_string(),
    ]);
    if let Some(v) = idle_unload_minutes {
        out.extend(["--idle-unload-minutes".into(), super::pyjson::float_repr(v)]);
    }
    out
}

/// The worker's `--backend` (what `replace_worker_model_args` last set), `"qwen"` when it has none.
pub fn active_backend(argv: &[String]) -> String {
    let mut backend = "qwen".to_string();
    for (i, arg) in argv.iter().enumerate() {
        if arg == "--backend" {
            if let Some(v) = argv.get(i + 1) {
                backend = v.clone();
            }
        } else if let Some(v) = arg.strip_prefix("--backend=") {
            backend = v.to_string();
        }
    }
    backend
}

/// A Windows command line split as `CommandLineToArgvW` splits it (the registry's `ServerArgs`).
pub fn split_command_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    loop {
        while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') {
            i += 1;
        }
        if i >= chars.len() {
            return out;
        }
        let mut arg = String::new();
        let mut quoted = false;
        while i < chars.len() {
            let c = chars[i];
            if c == '\\' {
                let mut n = 0;
                while i < chars.len() && chars[i] == '\\' {
                    n += 1;
                    i += 1;
                }
                if i < chars.len() && chars[i] == '"' {
                    arg.extend(std::iter::repeat_n('\\', n / 2));
                    if n % 2 == 1 {
                        arg.push('"');
                        i += 1;
                    }
                } else {
                    arg.extend(std::iter::repeat_n('\\', n));
                }
                continue;
            }
            if c == '"' {
                if quoted && chars.get(i + 1) == Some(&'"') {
                    arg.push('"');
                    i += 2;
                    continue;
                }
                quoted = !quoted;
                i += 1;
                continue;
            }
            if !quoted && (c == ' ' || c == '\t') {
                break;
            }
            arg.push(c);
            i += 1;
        }
        out.push(arg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn programs() -> Programs {
        Programs::Alpha {
            python: "pythonw.exe".into(),
            script: "kafka_server.py".into(),
            own: "Koaxia TTS.exe".into(),
        }
    }

    #[test]
    fn native_server_reads_only_the_port_and_keeps_both_voices_beside_the_exe() {
        let root = std::env::temp_dir().join("Koaxia TTS 音");
        let exe = root.join(crate::install::names::APP_EXE);
        let read = |argv: &[&str], saved, fallback| native(exe.clone(), &s(argv), saved, fallback);
        let a = read(&[], None, None).unwrap();
        assert_eq!(a.server, Server::Native(exe.clone()));
        assert_eq!(a.server_dir(), root);
        assert_eq!(a.piper, Some(root.join("piper").join("en_US-kafka-medium.onnx")));
        assert_eq!(a.lexicon, root.join("server").join("lexicon.txt"));
        assert_eq!(a.host, "127.0.0.1");
        assert_eq!(a.port, 41729);
        assert_eq!(read(&[], Some("--port 46812"), Some(5555)).unwrap().port, 46812);
        assert_eq!(read(&["--port=41730"], Some("--port 1"), None).unwrap().port, 41730);
        let alpha = r#""D:\Old kit\server\kafka_server.py" --checkpoint models --port 1 --piper stale"#;
        for stale in [alpha, "--port 0", "--port 5 --backend qwen", "--port 65536", "--stub"] {
            let old = read(&[], Some(stale), Some(51111)).unwrap();
            assert_eq!(old.port, 51111);
            assert!(old.raw.is_empty());
            assert!(!old.stub);
            assert_eq!(old.piper, a.piper);
            assert!(read(&[stale], None, None).is_err());
        }
        assert!(read(&["--python", "python.exe"], None, None).is_err());
        assert!(read(&["--port", "0"], None, None).is_err());
        assert!(read(&["--port", "1", "--host", "localhost"], None, None).is_err());
        assert!(native("relative.exe".into(), &[], None, None).is_err());
    }

    #[test]
    fn a_native_voice_change_stays_in_the_exe() {
        let own = r"D:\Koaxia TTS\Koaxia TTS.exe";
        let installed = Programs::Native(own.into());
        let start = worker_command(&[], &installed);
        assert_eq!(start, [own, VOICE_WORKER_ARG]);
        let first = replace_worker_model_args(&start, "installed", SOVITS, &installed);
        let picked = replace_worker_model_args(&first, "own", SOVITS, &installed);
        assert_eq!(
            picked,
            [own, VOICE_WORKER_ARG, "--checkpoint", "own", "--backend", SOVITS]
        );
        let stale = replace_worker_model_args(&picked, "old", "qwen", &installed);
        assert_eq!(&stale[..2], [own, VOICE_WORKER_ARG]);
    }

    #[test]
    fn worker_command_drops_the_supervisors_options() {
        let argv = s(&[
            "--checkpoint",
            "C:\\m",
            "--piper",
            "p.onnx",
            "--port",
            "41729",
            "--log=x.log",
            "--ref-audio",
            "r.wav",
        ]);
        assert_eq!(
            worker_command(&argv, &programs()),
            s(&[
                "pythonw.exe",
                "kafka_server.py",
                "--worker",
                "--checkpoint",
                "C:\\m",
                "--ref-audio",
                "r.wav"
            ])
        );
    }

    #[test]
    fn model_and_voice_args_are_replaced() {
        let argv = s(&[
            "python",
            "kafka_server.py",
            "--worker",
            "--checkpoint",
            "old_dir",
            "--backend=qwen",
            "--port",
            "0",
        ]);
        let out = replace_worker_model_args(&argv, "new_lux", "luxtts", &programs());
        assert!(!out.contains(&"old_dir".to_string()) && !out.contains(&"--backend=qwen".to_string()));
        assert_eq!(
            out[out.len() - 4..],
            s(&["--checkpoint", "new_lux", "--backend", "luxtts"])
        );
        assert_eq!(active_backend(&out), "luxtts");
        assert_eq!(active_backend(&s(&["x", "--backend=luxtts"])), "luxtts");
        assert_eq!(active_backend(&s(&["x"])), "qwen");

        let argv = s(&[
            "py",
            "--seed",
            "1",
            "--temperature",
            "0.5",
            "--idle-unload-minutes",
            "3",
            "--consistency=expressive",
        ]);
        assert_eq!(
            replace_worker_voice_args(&argv, "deterministic", 7, None, false),
            s(&[
                "py",
                "--idle-unload-minutes",
                "3",
                "--consistency",
                "deterministic",
                "--seed",
                "7"
            ])
        );
        assert_eq!(
            replace_worker_voice_args(&argv, "consistent", 7, Some(2.5), true),
            s(&[
                "py",
                "--temperature",
                "0.5",
                "--consistency",
                "consistent",
                "--seed",
                "7",
                "--idle-unload-minutes",
                "2.5"
            ])
        );
        assert_eq!(
            replace_worker_voice_args(&s(&["py"]), "consistent", 1, Some(10.0), true)[5..],
            s(&["--idle-unload-minutes", "10.0"])
        );
    }

    #[test]
    fn the_program_follows_the_model_and_the_other_options_stay() {
        let options = ["--ref-audio", "k.wav", "--seed", "7", "--log", "qwen.log"];
        let mut python = s(&["pythonw.exe", "kafka_server.py", "--worker", "--checkpoint", "C:\\q"]);
        python.extend(s(&options));
        let with = |program: &[&str], checkpoint: &str, backend: &str| {
            let model = ["--checkpoint", checkpoint, "--backend", backend];
            s(&[program, &options, &model].concat())
        };
        let own = replace_worker_model_args(&python, "C:\\v", SOVITS, &programs());
        assert_eq!(own, with(&["Koaxia TTS.exe", "--voice-worker"], "C:\\v", SOVITS));
        // A voice setting changed meanwhile keeps the program.
        assert_eq!(
            replace_worker_voice_args(&own, "consistent", 7, None, true)[..2],
            own[..2]
        );
        let again = replace_worker_model_args(&own, "C:\\w", SOVITS, &programs());
        assert_eq!(again, with(&["Koaxia TTS.exe", "--voice-worker"], "C:\\w", SOVITS));
        let back = replace_worker_model_args(&own, "C:\\q", "qwen", &programs());
        assert_eq!(
            back,
            with(&["pythonw.exe", "kafka_server.py", "--worker"], "C:\\q", "qwen")
        );
    }

    #[test]
    fn a_workers_options_are_read_by_name() {
        let o = Options::read(&s(&[
            "--seed",
            "1",
            "--stub",
            "--unheard-of=x",
            "--air-db",
            "-2.5",
            "--seed=9",
            "--port",
            "5",
            "--log",
        ]));
        assert_eq!((o.get("--seed"), o.number::<u16>("--port")), (Some("9"), Some(5)));
        assert_eq!(o.number::<f64>("--air-db"), Some(-2.5));
        assert!(o.has("--stub") && o.get("--stub").is_none() && o.get("--log").is_none());
        assert!(!o.has("--piper") && o.number::<u16>("--unheard-of").is_none());
    }

    #[test]
    fn options_are_read_and_checked() {
        let a = parse(
            &s(&[
                "--python",
                "py.exe",
                "srv/kafka_server.py",
                "--stub",
                "--port=0",
                "--seed",
                "9",
            ]),
            None,
        )
        .unwrap();
        assert_eq!(
            a.server,
            Server::Script {
                python: Some("py.exe".into()),
                script: PathBuf::from("srv/kafka_server.py"),
            }
        );
        assert_eq!(a.raw, s(&["--stub", "--port", "0", "--seed", "9"]));
        assert_eq!((a.port, a.seed, a.stub), (0, Some(9), true));
        assert_eq!(a.lexicon, PathBuf::from("srv/lexicon.txt"));
        assert_eq!(parse(&s(&["k.py", "--stub"]), Some("5000")).unwrap().port, 5000);
        assert_eq!(parse(&s(&["k.py", "--stub"]), None).unwrap().port, DEFAULT_PORT);
        for (bad, why) in [
            (vec!["k.py"], "--checkpoint is required"),
            (vec!["k.py", "--stub", "--host", "0.0.0.0"], "only listens on this PC"),
            (
                vec!["k.py", "--stub", "--piper", "/no/such.onnx"],
                "--piper: no such file",
            ),
            (vec!["k.py", "--stub", "--top-p", "1.5"], "--top-p"),
            (vec!["k.py", "--stub", "--temperature", "0"], "--temperature"),
            (vec!["k.py", "--stub", "--seed", "x"], "invalid int value"),
            (vec!["k.py", "--stub", "--consistency", "wild"], "invalid choice"),
            (vec!["k.py", "--stub", "--idle-unload-minutes", "-1"], "negative"),
            (vec!["k.py", "--stub", "--frobnicate"], "unrecognized"),
            (vec!["k.py", "--stub", "--port"], "expected one argument"),
            (
                vec!["k.py", "--stub", "--ref-text", "missing.txt"],
                "--ref-text: no such file",
            ),
            (vec!["--stub"], "script"),
        ] {
            let err = parse(&s(&bad), None).unwrap_err();
            assert!(err.contains(why), "{bad:?}: {err}");
        }
        // A transcript given as text is not a file
        assert!(parse(&s(&["k.py", "--stub", "--ref-text", "Hello there."]), None).is_ok());
    }

    #[test]
    fn command_lines_split_as_windows_splits_them() {
        assert_eq!(
            split_command_line(r#""C:\Kafka TTS\server\kafka_server.py" --checkpoint "C:\m x" --port 41729"#),
            s(&[
                r"C:\Kafka TTS\server\kafka_server.py",
                "--checkpoint",
                r"C:\m x",
                "--port",
                "41729"
            ])
        );
        assert_eq!(
            split_command_line(r#"a\\"b c" d\e "x\"y""#),
            s(&[r#"a\b c"#, r"d\e", r#"x"y"#])
        );
        assert_eq!(split_command_line("   "), Vec::<String>::new());
        assert_eq!(split_command_line(r#""" x"#), s(&["", "x"]));
    }
}

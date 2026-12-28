//! Native counterparts of install/{doctor,test-voice,simulate-wow}.ps1. Only the Windows runner
//! touches SAPI, the server or the disk. Keep reports free of chat, folder names and driver errors.

use std::path::PathBuf;

use serde_json::Value;

use super::Tool;
use crate::health::{self, Runs};
use crate::install::rules;
use crate::speech::{self, SpeakExit};

pub const USAGE: &str =
    "Use --doctor, --test-voice [--text <line>] or --simulate-wow. Add --no-ui to skip the window and prompts.";

/// The installed parts the server and the Windows voice use. No vendor-specific GPU probes.
pub fn files() -> Vec<PathBuf> {
    use crate::install::names;
    let public = PathBuf::from("voices").join(crate::server::cli::SOVITS);
    let piper = PathBuf::from("piper").join(names::PIPER_VOICE);
    let mut files = vec![
        PathBuf::from(names::BRIDGE),
        PathBuf::from("start-server.cmd"),
        public.join("sovits-onnx.json"),
        public.join("voice.json"),
        PathBuf::from("phonemes").join(crate::launch::PHONEMES_IMAGE),
        piper.with_extension("onnx.json"),
        piper,
    ];
    files.extend(names::RUNTIME_DLLS.map(PathBuf::from));
    files
}

/// One tool runs before the app window or the single-instance check.
#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub tool: Tool,
    pub no_ui: bool,
    pub text: Option<String>,
}

pub fn parse(args: &[String]) -> Option<Result<Request, &'static str>> {
    let (first, mut tail) = args.split_first()?;
    let tool = [Tool::Doctor, Tool::Console, Tool::Simulate]
        .into_iter()
        .find(|tool| tool.native_arg() == Some(first.as_str()))?;
    let mut request = Request {
        tool,
        no_ui: false,
        text: None,
    };
    while !tail.is_empty() {
        match tail {
            [flag, rest @ ..] if flag == "--no-ui" && !request.no_ui => {
                request.no_ui = true;
                tail = rest;
            }
            [flag, line, rest @ ..] if flag == "--text" && tool == Tool::Console && request.text.is_none() => {
                let Some(line) = speech::speakable(line) else {
                    return Some(Err("Give --text a line to say."));
                };
                request.text = Some(line);
                tail = rest;
            }
            _ => return Some(Err(USAGE)),
        }
    }
    Some(Ok(request))
}

/// As in the installer's voice test, wake a resting model and give a retry time to run.
#[derive(Debug, PartialEq, Eq)]
pub enum State {
    Start,
    Wake,
    Wait,
    Ready,
    Failed,
}

pub fn state(health: Option<&Value>) -> State {
    let Some(h) = health else {
        return State::Start;
    };
    if !health::speaks_with_sovits(h) {
        return State::Failed;
    }
    match h.get("state").and_then(Value::as_str) {
        Some("ready") => State::Ready,
        Some("idle") => State::Wake,
        Some("loading") => State::Wait,
        Some("error") if !rules::gave_up(h) => State::Wait,
        _ => State::Failed,
    }
}

/// The same device and reason as the Health tab. A worker's raw status can hold private paths.
pub fn device(health: &Value) -> Option<String> {
    if state(Some(health)) != State::Ready {
        return None;
    }
    Some(match health::runs(Some(health)) {
        Runs::Processor => format!("Kafka (CPU). {}", health::on_the_processor(Some(health))),
        Runs::Card if health.get("backend")?.as_str()?.ends_with("(DirectML)") => {
            "Kafka uses the graphics card (DirectML).".into()
        }
        Runs::Card => "Kafka uses the graphics card.".into(),
        Runs::Unknown => return None,
    })
}

/// Test Kafka Voice exit codes. Even a silent fallback can return SAPI success.
/// A restart, a concurrent chat line or missing counters cannot establish who spoke.
pub fn result(exit: Option<SpeakExit>, before: &Value, after: Option<&Value>) -> (i32, &'static str) {
    const UNKNOWN: (i32, &str) = (
        5,
        "The voice could not be identified. Test again with no other chat playing.",
    );
    match exit {
        Some(SpeakExit::Spoken) => {}
        Some(SpeakExit::DefaultVoice) => return (3, "Windows used its default voice. Reinstall Koaxia TTS."),
        _ => {
            return (
                4,
                "Windows could not finish the speech test. Check the sound output and try again.",
            );
        }
    }
    let Some(after) = after else {
        return UNKNOWN;
    };
    let pid = |h: &Value| h.pointer("/supervisor/pid").and_then(Value::as_u64);
    if pid(before).is_none() || pid(before) != pid(after) {
        return UNKNOWN;
    }
    let delta = |key: &str| {
        after
            .pointer(key)?
            .as_u64()?
            .checked_sub(before.pointer(key)?.as_u64()?)
    };
    match (delta("/lines_by_voice/qwen"), delta("/lines_by_voice/piper")) {
        (Some(1), Some(0)) => (0, "Kafka spoke through Windows."),
        (Some(0), Some(1)) => (2, "Piper spoke instead. Wait for Kafka to load and try again."),
        (Some(0), Some(0)) => (
            3,
            "The voice server received no line. Check the Windows voice in Health.",
        ),
        _ => UNKNOWN,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn command(args: &[&str]) -> Option<Result<Request, &'static str>> {
        parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn the_installed_exe_is_the_only_native_tool_and_the_check_has_no_driver_requirement() {
        let dir = PathBuf::from("A kit & voices");
        let app = dir.join(crate::install::names::APP_EXE);
        for tool in [Tool::Doctor, Tool::Console, Tool::Simulate] {
            let launch = tool.native_launch(&app).unwrap();
            assert_eq!(launch.program, app);
            assert_eq!(launch.dir.as_ref(), Some(&dir));
            assert!(!launch.console && !launch.quote_args);
            let request = parse(&launch.args).unwrap().unwrap();
            assert_eq!(request.tool, tool);
            assert!(!request.no_ui);
        }
        let files = files();
        assert!(files.contains(&PathBuf::from("voices").join("sovits-v2pro").join("voice.json")));
        assert!(files.contains(&PathBuf::from("piper").join("en_US-kafka-medium.onnx.json")));
        for file in files {
            let file = file.to_string_lossy().to_lowercase();
            assert!(
                !["nvidia", "cuda", "torch", "python", ".py", ".ps1", "qwen"]
                    .iter()
                    .any(|name| file.contains(name))
            );
        }
    }

    #[test]
    fn commands_are_exact_and_text_is_one_argument() {
        assert_eq!(command(&["--server"]), None);
        assert_eq!(command(&["--speak"]), None);
        for tool in [Tool::Doctor, Tool::Console, Tool::Simulate] {
            let arg = tool.native_arg().unwrap();
            assert_eq!(
                command(&[arg, "--no-ui"]),
                Some(Ok(Request {
                    tool,
                    no_ui: true,
                    text: None
                }))
            );
            assert!(command(&[arg, "--no-ui", "--no-ui"]).unwrap().is_err());
        }
        assert!(Tool::Logs.native_arg().is_none());
        assert!(command(&["--doctor", "--text", "hello"]).unwrap().is_err());
        assert!(command(&["--test-voice", "--text", " "]).unwrap().is_err());
        let request = command(&["--test-voice", "--text", "--no-ui"]).unwrap().unwrap();
        assert!(!request.no_ui);
        assert_eq!(request.text.as_deref(), Some("--no-ui"));
    }

    #[test]
    fn a_processor_is_a_working_device_and_its_reason_is_safe_to_share() {
        let mut h = json!({"state":"ready", "backend":"sovits-v2pro (CPU)",
            "worker":{"status":"DirectML too slow on a private path"}});
        let line = device(&h).unwrap();
        assert!(line.contains("CPU") && line.contains("too slow"));
        assert!(!line.contains("private"));
        h["backend"] = json!("sovits-v2pro (DirectML)");
        assert!(device(&h).unwrap().contains("DirectML"));
        h["state"] = json!("idle");
        assert_eq!(state(Some(&h)), State::Wake);
        assert!(device(&h).is_none());
        h["state"] = json!("error");
        h["error"] = json!("starting it again in 10 seconds");
        assert_eq!(state(Some(&h)), State::Wait);
        h["worker"]["starts"] = json!(3);
        assert_eq!(state(Some(&h)), State::Failed);
        assert_eq!(state(None), State::Start);
        assert_eq!(device(&json!({"state":"ready","backend":"other"})), None);
    }

    #[test]
    fn only_a_single_counted_kafka_line_is_a_pass() {
        let read = |pid: i32, main: i32, backup: i32| json!({"supervisor":{"pid":pid}, "lines_by_voice":{"qwen":main,"piper":backup}});
        let before = read(4, 3, 2);
        let next = |after: &Value| result(Some(SpeakExit::Spoken), &before, Some(after)).0;
        assert_eq!(next(&read(4, 4, 2)), 0);
        assert_eq!(next(&read(4, 3, 3)), 2);
        assert_eq!(next(&before), 3);
        for h in [read(4, 4, 3), read(5, 4, 2), read(4, 5, 2), read(4, 2, 2), json!({})] {
            assert_eq!(next(&h), 5);
        }
        assert_eq!(result(Some(SpeakExit::Spoken), &before, None).0, 5);
        assert_eq!(result(Some(SpeakExit::Failed), &before, Some(&read(4, 4, 2))).0, 4);
    }
}

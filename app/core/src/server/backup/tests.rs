use std::io::Cursor;

use super::*;

#[test]
fn the_private_model_argument_cannot_choose_another_voice() {
    use std::fs;

    let root = std::env::temp_dir().join(format!("Koaxia backup 音 {}", std::process::id()));
    let exe = root.join(crate::install::names::APP_EXE);
    let folder = root.join("piper");
    let model = folder.join(crate::install::names::PIPER_VOICE);
    let config = model.with_extension("onnx.json");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(&model, []).unwrap();
    assert!(installed_model(&exe, &model).is_err(), "missing settings");
    fs::write(&config, "{}").unwrap();
    assert_eq!(installed_model(&exe, &model).unwrap(), model);
    assert!(installed_model(&exe, model.strip_prefix(&root).unwrap()).is_err());
    assert!(installed_model(&exe, &root.join("other").join(crate::install::names::PIPER_VOICE)).is_err());
    assert!(installed_model(&exe, &folder.join("../piper").join(crate::install::names::PIPER_VOICE)).is_err());
    assert!(installed_model(Path::new("relative.exe"), &model).is_err());
    #[cfg(unix)]
    {
        fs::remove_file(&config).unwrap();
        std::os::unix::fs::symlink(&model, &config).unwrap();
        assert!(installed_model(&exe, &model).is_err(), "linked settings");
        fs::remove_file(&config).unwrap();
        fs::write(&config, "{}").unwrap();
        fs::remove_file(&model).unwrap();
        std::os::unix::fs::symlink(&config, &model).unwrap();
        assert!(installed_model(&exe, &model).is_err(), "linked model");
        fs::remove_file(&model).unwrap();
        fs::write(&model, []).unwrap();
        let moved = root.join("elsewhere");
        fs::rename(&folder, &moved).unwrap();
        std::os::unix::fs::symlink(moved, &folder).unwrap();
        assert!(installed_model(&exe, &model).is_err(), "linked model folder");
    }
    fs::remove_dir_all(root).unwrap();
}

struct TestVoice {
    ready: bool,
    fail_warmup: bool,
    warm_sample: f32,
}

fn voice() -> Result<TestVoice, String> {
    Ok(TestVoice {
        ready: false,
        fail_warmup: false,
        warm_sample: 0.1,
    })
}

impl Speaker for TestVoice {
    fn sentences(&mut self, text: &str) -> Result<Vec<String>, String> {
        if self.fail_warmup || text == "error" {
            return Err("helper stopped".into());
        }
        if !self.ready {
            assert_eq!(text, "Ready.");
        }
        // As in phonemes/tests/data/pairs.jsonl, even digits can yield no phonemes.
        if matches!(text, "١٢٣٤٥" | "...") {
            return Ok(vec![String::new()]);
        }
        Ok(text.split('|').map(str::to_owned).collect())
    }

    fn say(&mut self, phones: &str, speed: f64) -> Result<Vec<f32>, String> {
        self.ready = true;
        Ok(match phones {
            "Ready." => vec![self.warm_sample; 123],
            "quiet" => vec![0.0, 1e-10, -1e-10],
            "pause" => vec![0.0; MAX_FRAME_SAMPLES],
            "many" => vec![0.25; MAX_FRAME_SAMPLES + 1],
            "failed" => return Err("model stopped".into()),
            "speed" => vec![speed as f32 / 2.5],
            _ => vec![-1.0, 1.0],
        })
    }
}

fn read<'a>(input: &mut &'a [u8]) -> &'a [u8] {
    let (n, rest) = input.split_at(4);
    let (bytes, left) = rest.split_at(u32::from_le_bytes(n.try_into().unwrap()) as usize);
    *input = left;
    bytes
}

fn response(input: &mut &[u8]) -> Value {
    serde_json::from_slice(read(input)).unwrap()
}

#[test]
fn only_actual_speech_goes_between_ready_and_the_end_frames() {
    let lines = r#"
not json
{"id":1,"text":"test|many||speed","speed":2.5}
{"id":2,"text":""}
{"id":3,"text":"test|failed"}
{"id":4,"text":"error"}
{"id":5,"text":"next"}
"#;
    let mut buffer = Vec::new();
    serve(Cursor::new(lines), &mut buffer, voice).unwrap();
    let mut out = buffer.as_slice();
    assert_eq!(response(&mut out), json!({"state":"ready"}));
    let expected = [1, 128, 255, 127];
    assert_eq!(read(&mut out), expected);
    assert_eq!(read(&mut out).len(), MAX_FRAME_SAMPLES * 2);
    assert_eq!(read(&mut out), [255, 31]);
    assert_eq!(read(&mut out), [255, 127]);
    assert!(read(&mut out).is_empty());
    assert_eq!(response(&mut out), json!({"ok":true, "samples":MAX_FRAME_SAMPLES + 4}));
    assert!(read(&mut out).is_empty());
    assert_eq!(response(&mut out), json!({"ok":true, "samples":0}));
    assert_eq!(read(&mut out), expected);
    for reason in ["model stopped", "helper stopped"] {
        assert!(read(&mut out).is_empty());
        assert_eq!(response(&mut out), json!({"ok":false,"error":reason}));
    }
    assert_eq!(read(&mut out), expected);
    assert!(read(&mut out).is_empty());
    assert_eq!(response(&mut out), json!({"ok":true,"samples":2}));
    assert!(out.is_empty());
}

#[test]
fn a_failed_warmup_never_announces_ready() {
    let mut buffer = Vec::new();
    let load = || {
        Ok(TestVoice {
            fail_warmup: true,
            ..voice().unwrap()
        })
    };
    assert!(serve(io::empty(), &mut buffer, load).is_err());
    let mut out = buffer.as_slice();
    assert_eq!(response(&mut out), json!({"state":"error","error":"helper stopped"}));
    assert!(out.is_empty());
}

#[test]
fn a_silent_warmup_never_announces_ready() {
    let mut out = Vec::new();
    let mut silent = voice().unwrap();
    silent.warm_sample = 1e-10; // nonzero in f32, silent in the bridge's PCM
    assert!(serve(io::empty(), &mut out, || Ok(silent)).is_err());
    let mut out = out.as_slice();
    assert_eq!(response(&mut out)["state"], "error");
    assert!(out.is_empty());
}

#[test]
fn silence_cannot_commit_the_bridge_or_spill_into_the_next_line() {
    let lines = r#"{"id":1,"text":"١٢٣٤٥"}
{"id":2,"text":"quiet"}
{"id":3,"text":"quiet|failed"}
{"id":4,"text":"next"}
{"id":5,"text":"..."}
"#;
    let mut buffer = Vec::new();
    serve(Cursor::new(lines), &mut buffer, voice).unwrap();
    let mut out = buffer.as_slice();
    assert_eq!(response(&mut out), json!({"state":"ready"}));
    for _ in 0..3 {
        assert!(read(&mut out).is_empty(), "no PCM before the failed status");
        let status = response(&mut out);
        assert_eq!(status["ok"], false);
        assert!(!status["error"].as_str().unwrap().is_empty());
    }
    assert_eq!(read(&mut out), [1, 128, 255, 127]);
    assert!(read(&mut out).is_empty());
    assert_eq!(response(&mut out), json!({"ok":true,"samples":2}));
    assert!(read(&mut out).is_empty());
    assert_eq!(response(&mut out), json!({"ok":true,"samples":0}));
    assert!(out.is_empty());
}

#[test]
fn a_spoken_line_keeps_every_pause_and_frame_boundary() {
    let mut speaker = voice().unwrap();
    warm(&mut speaker).unwrap();
    let mut line = Line {
        text: "pause|quiet|next|quiet".into(),
        speed: 1.0,
        hurry: false,
        cancelled: Arc::default(),
    };
    let mut out = Vec::new();
    let samples = speak(&mut speaker, &line, &mut out).ok();
    assert_eq!(samples, Some(MAX_FRAME_SAMPLES as u64 + 8));
    let expected = [
        frames(&[0; MAX_FRAME_SAMPLES]),
        frames(&[0; 3]),
        frames(&[-32767, 32767]),
        frames(&[0; 3]),
    ];
    assert_eq!(out, expected.concat());

    // The bound counts samples, so several short pauses remain intact.
    line.text = "pause|".repeat(12) + "next";
    out.clear();
    assert_eq!(speak(&mut speaker, &line, &mut out).ok(), Some(MAX_LEADING_SILENCE + 2));
    line.text = "pause|".repeat(12) + "quiet|next";
    out.clear();
    assert!(matches!(speak(&mut speaker, &line, &mut out), Err(Failure::Voice(_))));
    assert!(out.is_empty());
}

#[test]
fn a_cancellation_can_arrive_before_the_model_starts_a_line() {
    let (send, lines) = mpsc::sync_channel(2);
    let lines_in = r#"{"id":8,"text":"many"}
{"cancel":8}
{"id":9,"text":"ok"}
{"cancel":8}
"#;
    receive(Cursor::new(lines_in), send).unwrap();
    let first = lines.recv().unwrap();
    let second = lines.recv().unwrap();
    let mut voice = TestVoice {
        ready: true,
        ..voice().unwrap()
    };
    let mut output = Vec::new();
    assert!(matches!(
        speak(&mut voice, &first, &mut output),
        Err(Failure::Cancelled)
    ));
    assert!(output.is_empty());
    assert!(matches!(speak(&mut voice, &second, &mut output), Ok(2)));
}

#[test]
fn a_cancellation_during_a_sentence_stops_the_very_next_frame() {
    struct Sink<'a>(&'a AtomicBool, Vec<u8>);
    impl Write for Sink<'_> {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.1.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.store(true, Ordering::Release);
            Ok(())
        }
    }
    let line = Line {
        text: "many".into(),
        speed: 1.0,
        hurry: false,
        cancelled: Arc::default(),
    };
    let mut sink = Sink(&line.cancelled, Vec::new());
    let mut voice = TestVoice {
        ready: true,
        ..voice().unwrap()
    };
    assert!(matches!(speak(&mut voice, &line, &mut sink), Err(Failure::Cancelled)));
    assert_eq!(sink.1.len(), MAX_FRAME_SAMPLES * 2 + 4);
}

#[test]
fn a_line_without_an_end_cannot_exhaust_memory() {
    let (send, lines) = mpsc::sync_channel(1);
    assert_eq!(
        receive(io::BufReader::new(io::repeat(b'x')), send).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert!(lines.recv().is_err());
}

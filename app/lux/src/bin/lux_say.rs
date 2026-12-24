//! `lux-say`: one line (or a timed batch) through the Rust LuxTTS engine, for checks and measurements.
//!
//! ```text
//! lux-say --model <onnx folder> [--ref refs/kafka_ref_short.wav] [--ref-text refs/kafka_ref_short.txt]
//!         [--python <python>] [--phonemizer-script server/kafkatts/phonemize_stdio.py]
//!         [--phonemes "<ipa>"] [--ref-phonemes "<ipa>"] [--provider auto|cpu|cuda|directml] [--threads N] [--int8]
//!         [--runtime <onnxruntime library>] [--seed N] [--bench N] [--stream on|always] "<text>" [out.wav]
//! ```
//!
//! Phonemes, the line's and the reference transcript's, come from the helper process (piper's espeak-ng on
//! the given Python) unless `--phonemes` and `--ref-phonemes` give them. `--bench N` says the line N times
//! after a warm-up and prints the latency and real-time factor.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use kafka_lux::phonemize::Phonemizer;
use kafka_lux::{EngineOptions, LuxEngine, ProcessPhonemizer, dsp};

struct Args {
    model: PathBuf,
    reference: PathBuf,
    ref_text: PathBuf,
    python: PathBuf,
    script: PathBuf,
    phonemes: Option<String>,
    ref_phonemes: Option<String>,
    opts: EngineOptions,
    bench: usize,
    stream: Option<String>,
    text: String,
    out: Option<PathBuf>,
}

fn usage() -> String {
    "usage: lux-say --model <folder> [--ref wav] [--ref-text txt] [--python exe] [--phonemizer-script py] \
     [--phonemes ipa] [--ref-phonemes ipa] [--provider auto|cpu|cuda|directml] [--threads N] [--int8] [--runtime lib] [--seed N] [--bench N] [--stream on|always] \
     \"text\" [out.wav]"
        .into()
}

fn parse() -> Result<Args, String> {
    let mut a = Args {
        model: PathBuf::new(),
        reference: PathBuf::from("refs/kafka_ref_short.wav"),
        ref_text: PathBuf::from("refs/kafka_ref_short.txt"),
        python: PathBuf::from(if cfg!(windows) { "python.exe" } else { "python3" }),
        script: PathBuf::from("server/kafkatts/phonemize_stdio.py"),
        phonemes: None,
        ref_phonemes: None,
        opts: EngineOptions::default(),
        bench: 0,
        stream: None,
        text: String::new(),
        out: None,
    };
    let mut free = Vec::new();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--model" => a.model = value()?.into(),
            "--ref" => a.reference = value()?.into(),
            "--ref-text" => a.ref_text = value()?.into(),
            "--python" => a.python = value()?.into(),
            "--phonemizer-script" => a.script = value()?.into(),
            "--phonemes" => a.phonemes = Some(value()?),
            "--ref-phonemes" => a.ref_phonemes = Some(value()?),
            "--provider" => a.opts.provider = value()?.parse()?,
            "--threads" => a.opts.threads = value()?.parse().map_err(|_| "--threads takes a number")?,
            "--int8" => a.opts.int8 = true,
            "--runtime" => a.opts.runtime = Some(value()?.into()),
            "--stream" => match value()?.as_str() {
                m @ ("on" | "always") => a.stream = Some(m.to_string()),
                m => return Err(format!("--stream takes on or always, not {m}")),
            },
            "--seed" => a.opts.seed = Some(value()?.parse().map_err(|_| "--seed takes a number")?),
            "--bench" => a.bench = value()?.parse().map_err(|_| "--bench takes a number")?,
            "-h" | "--help" => return Err(usage()),
            s if s.starts_with("--") => return Err(format!("unknown option {s}\n{}", usage())),
            _ => free.push(arg),
        }
    }
    if a.stream.is_some() && a.phonemes.is_some() {
        return Err("--stream phonemizes each clause itself: give the text, not --phonemes".into());
    }
    if a.model.as_os_str().is_empty() || free.is_empty() || free.len() > 2 {
        return Err(usage());
    }
    a.text = free.remove(0);
    a.out = free.pop().map(PathBuf::from);
    Ok(a)
}

fn run(a: Args) -> Result<(), String> {
    let e = |e: kafka_lux::Error| e.to_string();
    // The helper process starts only if a phoneme string is not given.
    let mut helper: Option<ProcessPhonemizer> = None;
    let mut phonemize = |text: &str| -> Result<String, String> {
        let p = match helper.as_mut() {
            Some(p) => p,
            None => helper.insert(ProcessPhonemizer::kit_python(&a.python, &a.script).map_err(e)?),
        };
        p.phonemize(text).map_err(e)
    };
    let t = Instant::now();
    let ref_phonemes = match &a.ref_phonemes {
        Some(p) => p.clone(),
        None => {
            let ref_text = std::fs::read_to_string(&a.ref_text)
                .map_err(|err| format!("cannot read {}: {err}", a.ref_text.display()))?;
            phonemize(ref_text.trim())?
        }
    };
    let phonemize_ref = t.elapsed();
    let t = Instant::now();
    let mut engine = LuxEngine::load(&a.model, &a.reference, &ref_phonemes, &a.opts).map_err(e)?;
    let load = t.elapsed();
    let t = Instant::now();
    let phonemes = match &a.phonemes {
        Some(p) => p.clone(),
        None => phonemize(&a.text)?,
    };
    let phonemize = t.elapsed();
    eprintln!(
        "loaded on {} in {} ms (prompt {} frames; reference phonemes {} ms, line phonemes {} ms)",
        engine.device().name(),
        load.as_millis(),
        engine.prompt_frames(),
        phonemize_ref.as_millis(),
        phonemize.as_millis()
    );
    let first = engine.speak_phonemes(&phonemes).map_err(e)?;
    eprintln!(
        "first line: {} ms for {:.2} s of speech ({} mel frames), speed {:.2}x real time",
        first.elapsed.as_millis(),
        first.seconds(),
        first.mel_frames,
        first.speed()
    );
    if a.bench > 0 {
        let mut ms: Vec<f64> = Vec::with_capacity(a.bench);
        for _ in 0..a.bench {
            ms.push(engine.speak_phonemes(&phonemes).map_err(e)?.elapsed.as_secs_f64() * 1000.0);
        }
        ms.sort_by(f64::total_cmp);
        let mid = ms.len() / 2;
        let median = if ms.len().is_multiple_of(2) {
            (ms[mid - 1] + ms[mid]) / 2.0
        } else {
            ms[mid]
        };
        let report = serde_json::json!({
            "device": engine.device().name(),
            "runs": ms.len(),
            "median_ms": median,
            "min_ms": ms[0],
            "max_ms": ms[ms.len() - 1],
            "audio_s": first.seconds(),
            "rtf": median / 1000.0 / first.seconds(),
            "load_ms": load.as_millis() as u64,
        });
        println!("{report}");
    }
    if let Some(mode) = &a.stream {
        // Clause streaming (LuxStream): "on" splits when the pacing says it pays, "always" at the first clause.
        engine.force_streaming(mode == "always");
        let mut sent = Vec::new();
        let mut helper = ProcessPhonemizer::kit_python(&a.python, &a.script).map_err(e)?;
        let said = engine
            .say_streaming(&a.text, &mut helper, 1.0, 0.0, &mut |w| sent.push(w.len()))
            .map_err(e)?;
        let report = serde_json::json!({
            "stream": mode,
            "clauses": said.clauses,
            "pieces": sent,
            "first_audio_ms": said.first_audio.as_secs_f64() * 1000.0,
            "total_ms": said.elapsed.as_secs_f64() * 1000.0,
            "audio_s": said.samples as f64 / dsp::SAMPLE_RATE as f64,
        });
        println!("{report}");
    }
    if let Some(out) = a.out {
        std::fs::write(&out, dsp::wav_bytes(&first.audio, dsp::SAMPLE_RATE))
            .map_err(|err| format!("cannot write {}: {err}", out.display()))?;
        eprintln!("wrote {}", out.display());
    }
    Ok(())
}

fn main() -> ExitCode {
    match parse().and_then(run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(m) => {
            eprintln!("{m}");
            ExitCode::FAILURE
        }
    }
}

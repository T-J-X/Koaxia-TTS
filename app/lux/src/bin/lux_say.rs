//! `lux-say`: one line (or a timed batch) through the Rust LuxTTS engine, for checks and measurements.
//!
//! ```text
//! lux-say --model <onnx folder> [--ref refs/kafka_ref_clean.wav] [--ref-text refs/kafka_ref_clean.txt]
//!         [--python <python>] [--phonemizer-script server/kafkatts/phonemize_stdio.py]
//!         [--phonemes "<ipa>"] [--ref-phonemes "<ipa>"] [--provider auto|cpu|cuda|directml] [--threads N] [--int8]
//!         [--runtime <onnxruntime library>] [--seed N] [--bench N] "<text>" [out.wav]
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
    text: String,
    out: Option<PathBuf>,
}

fn usage() -> String {
    "usage: lux-say --model <folder> [--ref wav] [--ref-text txt] [--python exe] [--phonemizer-script py] \
     [--phonemes ipa] [--ref-phonemes ipa] [--provider auto|cpu|cuda|directml] [--threads N] [--int8] [--runtime lib] [--seed N] [--bench N] \
     \"text\" [out.wav]"
        .into()
}

fn parse() -> Result<Args, String> {
    let mut a = Args {
        model: PathBuf::new(),
        reference: PathBuf::from("refs/kafka_ref_clean.wav"),
        ref_text: PathBuf::from("refs/kafka_ref_clean.txt"),
        python: PathBuf::from(if cfg!(windows) {
            "python.exe"
        } else {
            "python3"
        }),
        script: PathBuf::from("server/kafkatts/phonemize_stdio.py"),
        phonemes: None,
        ref_phonemes: None,
        opts: EngineOptions::default(),
        bench: 0,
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
            "--threads" => {
                a.opts.threads = value()?.parse().map_err(|_| "--threads takes a number")?
            }
            "--int8" => a.opts.int8 = true,
            "--runtime" => a.opts.runtime = Some(value()?.into()),
            "--seed" => a.opts.seed = Some(value()?.parse().map_err(|_| "--seed takes a number")?),
            "--bench" => a.bench = value()?.parse().map_err(|_| "--bench takes a number")?,
            "-h" | "--help" => return Err(usage()),
            s if s.starts_with("--") => return Err(format!("unknown option {s}\n{}", usage())),
            _ => free.push(arg),
        }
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
    // The reference clip's transcript must match the clip: the model times the line from the clip's frames
    // per phoneme. So a missing transcript is an error, never a silent stand-in.
    let mut phonemizer = match (&a.phonemes, &a.ref_phonemes) {
        (Some(_), Some(_)) => None,
        _ => Some(ProcessPhonemizer::kit_python(&a.python, &a.script).map_err(e)?),
    };
    let t = Instant::now();
    let ref_phonemes = match (&a.ref_phonemes, phonemizer.as_mut()) {
        (Some(p), _) => p.clone(),
        (None, Some(p)) => {
            let ref_text = std::fs::read_to_string(&a.ref_text)
                .map_err(|err| format!("cannot read {}: {err}", a.ref_text.display()))?;
            if ref_text.trim().is_empty() {
                return Err(format!("{} is empty", a.ref_text.display()));
            }
            p.phonemize(ref_text.trim()).map_err(e)?
        }
        (None, None) => unreachable!(),
    };
    let phonemize_ref = t.elapsed();
    let t = Instant::now();
    let mut engine = LuxEngine::load(&a.model, &a.reference, &ref_phonemes, &a.opts).map_err(e)?;
    let load = t.elapsed();
    let t = Instant::now();
    let phonemes = match (&a.phonemes, phonemizer.as_mut()) {
        (Some(p), _) => p.clone(),
        (None, Some(p)) => p.phonemize(&a.text).map_err(e)?,
        (None, None) => unreachable!(),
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
            ms.push(
                engine
                    .speak_phonemes(&phonemes)
                    .map_err(e)?
                    .elapsed
                    .as_secs_f64()
                    * 1000.0,
            );
        }
        ms.sort_by(f64::total_cmp);
        let median = ms[ms.len() / 2];
        println!(
            "{{\"device\": \"{}\", \"runs\": {}, \"median_ms\": {:.1}, \"min_ms\": {:.1}, \"max_ms\": {:.1}, \
             \"audio_s\": {:.3}, \"rtf\": {:.3}, \"load_ms\": {}}}",
            engine.device().name(),
            ms.len(),
            median,
            ms[0],
            ms[ms.len() - 1],
            first.seconds(),
            median / 1000.0 / first.seconds(),
            load.as_millis()
        );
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

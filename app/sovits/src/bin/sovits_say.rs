//! `sovits-say`: lines through the Rust GPT-SoVITS engine, for checks and measurements.
//!
//! ```text
//! sovits-say --model <onnx folder> [--voice <voice.json>] [--provider auto|cpu|cuda|directml] [--threads N]
//!            [--int8] [--runtime <onnxruntime library>] [--seed N] [--top-k N] [--top-p F] [--temperature F]
//!            [--speed F] [--split cut0|cut3|cut4] [--interval S] [--bench N] [--json <file>] [--out <folder>]
//!            "<text>" ["<text>" ...]
//! sovits-say --model <onnx folder> --ref <clip> --ref-text <file> [--aux <clip>]... [--save-voice <file>] ...
//! sovits-say --model <onnx folder> --phones "<text>" ...
//! ```
//!
//! The voice is the folder's `voice.json` unless `--voice` names another, or `--ref` encodes clips (which
//! needs a folder exported with `--voice-graphs`). `--save-voice` writes that to a `voice.json`. Neither it nor the
//! takes may go into a checkout of this repository, which is public: a trained voice is private. The settings default
//! to the recipe's (`docs/SOVITS_V2PRO.md`). Each line is said once (to `<out>/line<i>.wav` at 32 kHz), then `--bench N` more
//! times; the report gives the time to the first audio, the real-time factor, each stage's time, the take's
//! length, loudness and pauses and, on Linux, peak memory. `--phones` only prints the phonemes.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use kafka_lux::dsp::wav_bytes;
use kafka_sovits::text::{FrontEnd, fragments};
use kafka_sovits::{EngineOptions, Fragment, Settings, SovitsConfig, SovitsEngine, Synthesis, Voice};
use serde_json::{Value, json};

#[derive(Default)]
struct Args {
    model: PathBuf,
    voice: Option<PathBuf>,
    clips: Vec<PathBuf>,
    ref_text: Option<PathBuf>,
    save_voice: Option<PathBuf>,
    opts: EngineOptions,
    settings: Settings,
    bench: usize,
    json: Option<PathBuf>,
    out: Option<PathBuf>,
    phones_only: bool,
    lines: Vec<String>,
}

const USAGE: &str = "usage: sovits-say --model <folder> [--voice file | --ref clip --ref-text file [--aux clip]... \
                     [--save-voice file]] [--provider auto|cpu|cuda|directml] [--threads N] [--int8] \
                     [--runtime lib] [--seed N] [--top-k N] [--top-p F] [--temperature F] [--speed F] \
                     [--split cut0|cut3|cut4] [--interval S] [--bench N] [--json file] [--out folder] [--phones] \
                     \"text\" [\"text\" ...]";

/// The checkout of this repository that `path` is in, or would be made in: this one, another clone or a worktree.
fn checkout_around(path: &Path) -> Option<PathBuf> {
    let full = std::path::absolute(path).ok()?;
    // Resolved from the nearest folder that exists, so a link into a checkout counts as inside it.
    let there = full.ancestors().find_map(|p| p.canonicalize().ok())?;
    there
        .ancestors()
        .find(|f| f.join("tools").join("make_kit.sh").is_file())
        .map(Path::to_path_buf)
}

/// Refuses to put a voice where git or a kit could pick it up: they know a voice by the name `voice.json`.
fn keep_private(save_voice: Option<&Path>, out: Option<&Path>, json: Option<&Path>) -> Result<(), String> {
    if save_voice.is_some_and(|p| p.file_name() != Some("voice.json".as_ref())) {
        return Err("--save-voice writes a voice.json: end the path with that name".into());
    }
    for path in [save_voice, out, json].into_iter().flatten() {
        if let Some(checkout) = checkout_around(path) {
            return Err(format!(
                "{} is inside {}, a checkout of a public repository: a voice and its takes are private, so choose a folder \
                 outside it",
                path.display(),
                checkout.display()
            ));
        }
    }
    Ok(())
}

fn number<T: std::str::FromStr>(name: &str, value: String) -> Result<T, String> {
    value
        .parse()
        .map_err(|_| format!("{name} takes a number, not {value:?}"))
}

fn parse() -> Result<Args, String> {
    let mut a = Args::default();
    let mut aux = Vec::new();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let name = arg.as_str();
        let mut value = || it.next().ok_or_else(|| format!("{name} needs a value"));
        let sampling = &mut a.settings.sampling;
        match name {
            "--model" => a.model = value()?.into(),
            "--voice" => a.voice = Some(value()?.into()),
            "--ref" => a.clips = vec![value()?.into()],
            "--ref-text" => a.ref_text = Some(value()?.into()),
            "--aux" => aux.push(value()?.into()),
            "--save-voice" => a.save_voice = Some(value()?.into()),
            "--provider" => a.opts.provider = value()?.parse()?,
            "--threads" => a.opts.threads = number(name, value()?)?,
            "--int8" => a.opts.int8 = true,
            "--runtime" => a.opts.runtime = Some(value()?.into()),
            "--seed" => a.opts.seed = Some(number(name, value()?)?),
            "--top-k" => sampling.top_k = number(name, value()?)?,
            "--top-p" => sampling.top_p = number(name, value()?)?,
            "--temperature" => sampling.temperature = number(name, value()?)?,
            "--speed" => a.settings.speed = number(name, value()?)?,
            "--split" => a.settings.split = value()?.parse()?,
            "--interval" => a.settings.fragment_interval = number(name, value()?)?,
            "--bench" => a.bench = number(name, value()?)?,
            "--json" => a.json = Some(value()?.into()),
            "--out" => a.out = Some(value()?.into()),
            "--phones" => a.phones_only = true,
            "-h" | "--help" => return Err(USAGE.into()),
            _ if name.starts_with("--") => return Err(format!("unknown option {name}\n{USAGE}")),
            _ => a.lines.push(arg),
        }
    }
    if a.model.as_os_str().is_empty() || a.lines.is_empty() {
        return Err(USAGE.into());
    }
    if a.clips.is_empty() && (!aux.is_empty() || a.ref_text.is_some()) {
        return Err("--aux and --ref-text go with --ref".into());
    }
    if !a.clips.is_empty() && (a.ref_text.is_none() || a.voice.is_some()) {
        return Err("--ref needs --ref-text (a file with the clip's exact words), and not --voice".into());
    }
    a.clips.extend(aux);
    keep_private(a.save_voice.as_deref(), a.out.as_deref(), a.json.as_deref())?;
    Ok(a)
}

/// Peak resident memory in MB (Linux; None elsewhere).
fn peak_rss_mb() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    Some(line.split_whitespace().nth(1)?.parse::<f64>().ok()? / 1024.0)
}

/// A take's length, loudness and pauses: RMS and peak in dBFS, and the silences of 0.2 s or more inside the
/// speech (20 ms windows under -45 dBFS; the lead-in and the tail are not pauses).
fn levels(audio: &[f32], rate: u32) -> Value {
    let db = |v: f64| 20.0 * v.max(1e-9).log10();
    let rms = |w: &[f32]| (w.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / w.len().max(1) as f64).sqrt();
    let window = (rate as usize / 50).max(1);
    let at = |i: usize| (i * window) as f64 / f64::from(rate);
    let loud: Vec<usize> = audio
        .chunks(window)
        .enumerate()
        .filter(|(_, w)| db(rms(w)) > -45.0)
        .map(|(i, _)| i)
        .collect();
    let pauses: Vec<Value> = loud
        .windows(2)
        .map(|p| (p[0] + 1, p[1]))
        .filter(|&(from, to)| at(to) - at(from) >= 0.2)
        .map(|(from, to)| json!({"at_s": at(from), "s": at(to) - at(from)}))
        .collect();
    let peak = audio.iter().fold(0f32, |m, &s| m.max(s.abs()));
    json!({
        "seconds": audio.len() as f64 / f64::from(rate),
        "rms_dbfs": db(rms(audio)),
        "peak_dbfs": db(f64::from(peak)),
        "pauses": pauses,
    })
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    let m = v.len() / 2;
    if v.len().is_multiple_of(2) {
        (v[m - 1] + v[m]) / 2.0
    } else {
        v[m]
    }
}

fn write(path: &Path, data: &[u8]) -> Result<(), String> {
    std::fs::write(path, data).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn run(a: Args) -> Result<(), String> {
    let e = |e: kafka_sovits::Error| e.to_string();
    if a.phones_only {
        let front = FrontEnd::load(&a.model).map_err(e)?;
        for piece in a.lines.iter().flat_map(|l| fragments(l, a.settings.split)) {
            let p = front.phones(&piece);
            println!(
                "{}",
                json!({"text": piece, "norm": p.norm, "symbols": p.symbols, "ids": p.ids})
            );
        }
        return Ok(());
    }

    let t = Instant::now();
    let voice = match (&a.voice, &a.ref_text) {
        (Some(file), _) => Some(Voice::read(file).map_err(e)?),
        (None, Some(file)) => {
            let words =
                std::fs::read_to_string(file).map_err(|err| format!("cannot read {}: {err}", file.display()))?;
            let cfg = SovitsConfig::load(&a.model).map_err(e)?;
            Some(Voice::encode(&a.model, &cfg, &a.clips, &words, &a.opts).map_err(e)?)
        }
        (None, None) => None,
    };
    let encode = t.elapsed();
    if let (Some(voice), Some(path)) = (&voice, &a.save_voice) {
        voice.write(path).map_err(e)?;
        eprintln!("wrote {}", path.display());
    }
    let t = Instant::now();
    let mut engine = match voice {
        Some(voice) => SovitsEngine::load_with_voice(&a.model, voice, &a.opts),
        None => SovitsEngine::load(&a.model, &a.opts),
    }
    .map_err(e)?;
    engine.settings = a.settings;
    let load = t.elapsed();
    let loaded_mb = peak_rss_mb();
    eprintln!(
        "loaded on {} in {} ms (voice of {} clips, {} tokens; {} phonemes in its transcript)",
        engine.device().name(),
        load.as_millis(),
        engine.voice().clips,
        engine.voice().prompt.len(),
        engine.transcript_ids().len()
    );
    if let Some(dir) = &a.out {
        std::fs::create_dir_all(dir).map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
    }

    let mut report = Vec::new();
    for (i, line) in a.lines.iter().enumerate() {
        let mut runs = (0..=a.bench)
            .map(|_| engine.say(line).map_err(e))
            .collect::<Result<Vec<_>, _>>()?;
        // The first run also pays for ONNX Runtime's first allocations: it is only timed when it is alone.
        let first = runs[0].clone();
        if runs.len() > 1 {
            runs.remove(0);
        }
        let mid = |f: &dyn Fn(&Synthesis) -> f64| median(runs.iter().map(f).collect());
        let ms = |f: &dyn Fn(&Fragment) -> Duration| 1000.0 * mid(&|s| s.sum(f).as_secs_f64());
        let first_audio = mid(&|s| s.first_audio.as_secs_f64());
        let total = mid(&|s| s.elapsed.as_secs_f64());
        let rtf = mid(&|s| 1.0 / s.speed());
        let per_token = 1000.0 * mid(&|s| s.sum(|f| f.decode_time).as_secs_f64() / s.tokens().max(1) as f64);
        eprintln!(
            "line {i}: {} fragments, {} tokens, {:.2} s of audio; first audio {first_audio:.2} s, all {total:.2} s \
             (RTF {rtf:.2}); prefill {:.0} ms, {per_token:.1} ms a token, decoder {:.0} ms",
            first.fragments.len(),
            first.tokens(),
            first.seconds(),
            ms(&|f| f.prefill_time),
            ms(&|f| f.vits_time),
        );
        report.push(json!({
            "text": line,
            "fragments": first.fragments.iter().map(|f| json!({
                "norm": f.phones.norm, "symbols": f.phones.symbols, "ids": f.phones.ids, "tokens": f.tokens,
                "audio_s": f.audio.len() as f64 / f64::from(first.sample_rate),
            })).collect::<Vec<_>>(),
            "runs": runs.len(),
            "first_run_first_audio_s": first.first_audio.as_secs_f64(),
            "first_audio_s": first_audio,
            "total_s": total,
            "rtf": rtf,
            "text_ms": ms(&|f| f.text_time),
            "prefill_ms": ms(&|f| f.prefill_time),
            "decode_ms": ms(&|f| f.decode_time),
            "decode_ms_per_token": per_token,
            "vits_ms": ms(&|f| f.vits_time),
            "levels": levels(&first.audio, first.sample_rate),
        }));
        if let Some(dir) = &a.out {
            write(
                &dir.join(format!("line{i}.wav")),
                &wav_bytes(&first.audio, first.sample_rate),
            )?;
        }
    }
    let peak_mb = peak_rss_mb();
    if let Some(mb) = peak_mb {
        eprintln!("peak memory {mb:.0} MB");
    }
    if let Some(path) = &a.json {
        let summary = json!({
            "device": engine.device().name(),
            "int8": a.opts.int8,
            "threads": a.opts.threads,
            "voice_encode_ms": encode.as_millis() as u64,
            "load_ms": load.as_millis() as u64,
            "peak_rss_mb_after_load": loaded_mb,
            "peak_rss_mb": peak_mb,
            "settings": format!("{:?}", engine.settings),
            "lines": report,
        });
        write(path, format!("{summary:#}\n").as_bytes())?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pauses_are_the_silences_inside() {
        let rate = 32000;
        let tone = |s: f64| (0..(s * f64::from(rate)) as usize).map(|i| (i as f32 * 0.1).sin() * 0.3);
        let hush = |s: f64| std::iter::repeat_n(0f32, (s * f64::from(rate)) as usize);
        let take: Vec<f32> = hush(0.5)
            .chain(tone(1.0))
            .chain(hush(0.3))
            .chain(tone(1.0))
            .chain(hush(0.1))
            .chain(tone(0.5))
            .chain(hush(0.6))
            .collect();
        let v = levels(&take, rate);
        let pauses = v["pauses"].as_array().unwrap();
        assert_eq!(pauses.len(), 1, "{v}");
        assert!((pauses[0]["at_s"].as_f64().unwrap() - 1.5).abs() < 0.03, "{v}");
        assert!((v["seconds"].as_f64().unwrap() - 4.0).abs() < 1e-3);
        assert!(levels(&[], rate)["pauses"].as_array().unwrap().is_empty());
    }

    #[test]
    fn a_voice_stays_out_of_a_checkout() {
        let dir = std::env::temp_dir().join(format!("kafka-sovits-say-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("clone/tools")).unwrap();
        std::fs::write(dir.join("clone/tools/make_kit.sh"), b"").unwrap();
        let refused = |voice: Option<&str>, out: Option<&str>| {
            let at = |p: &str| dir.join(p);
            keep_private(voice.map(at).as_deref(), out.map(at).as_deref(), None).is_err()
        };
        assert!(refused(Some("clone/server/engines/mine/voice.json"), None));
        assert!(refused(None, Some("clone/outputs/mine")));
        assert!(refused(Some("my_voice.json"), None));
        assert!(!refused(Some("mine/voice.json"), Some("takes")));
        assert!(keep_private(None, None, Some(&dir.join("clone/report.json"))).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("clone"), dir.join("link")).unwrap();
            assert!(refused(None, Some("link/takes")));
        }
        assert!(
            checkout_around(Path::new("some/takes")).is_some(),
            "these tests run inside one"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_middle_run() {
        assert_eq!(median(vec![3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(vec![4.0, 1.0]), 2.5);
    }
}

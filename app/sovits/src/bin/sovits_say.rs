//! `sovits-say`: lines through the Rust GPT-SoVITS engine, for checks and measurements.
//!
//! ```text
//! sovits-say --model <onnx folder> [--ref refs/kafka_ref_short.wav] [--ref-text refs/kafka_ref_short.txt]
//!            [--aux <wav>]... [--voice voice.json] [--save-voice voice.json] [--provider auto|cpu|cuda|directml] [--threads N] [--int8]
//!            [--runtime <onnxruntime library>] [--seed N] [--top-k N] [--top-p F] [--temperature F]
//!            [--speed F] [--split cut0|cut3|cut4] [--interval S] [--bench N] [--json out.json]
//!            [--phones] "<text>" ["<text>" ...] [--out <folder>]
//! ```
//!
//! The defaults are the owner's locked v2 Pro settings (top_k 15, top_p 0.85, temperature 0.85, speed 0.95,
//! cut3, 0.3 s pauses). Each line is said once (written to `<out>/line<i>.wav` at 32 kHz), then `--bench N`
//! more times; the report gives the time to the first audio, the real-time factor, the tokens and, on Linux,
//! peak memory.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use kafka_lux::dsp::wav_bytes;
use kafka_sovits::{EngineOptions, Settings, SovitsEngine, Synthesis};

struct Args {
    model: PathBuf,
    reference: PathBuf,
    ref_text: PathBuf,
    aux: Vec<PathBuf>,
    voice: Option<PathBuf>,
    save_voice: Option<PathBuf>,
    opts: EngineOptions,
    settings: Settings,
    bench: usize,
    json: Option<PathBuf>,
    phones_only: bool,
    lines: Vec<String>,
    out: Option<PathBuf>,
}

fn usage() -> String {
    "usage: sovits-say --model <folder> [--ref wav] [--ref-text txt] [--provider auto|cpu|cuda|directml] \
     [--aux wav]... [--voice file] [--save-voice file] [--threads N] [--int8] [--runtime lib] [--seed N] [--top-k N] [--top-p F] [--temperature F] \
     [--speed F] [--split cut0|cut3|cut4] [--interval S] [--bench N] [--json out.json] [--phones] \"text\" \
     [\"text\" ...] [--out folder]"
        .into()
}

fn parse() -> Result<Args, String> {
    let mut a = Args {
        model: PathBuf::new(),
        reference: PathBuf::from("refs/kafka_ref_short.wav"),
        ref_text: PathBuf::from("refs/kafka_ref_short.txt"),
        aux: Vec::new(),
        voice: None,
        save_voice: None,
        opts: EngineOptions::default(),
        settings: Settings::default(),
        bench: 0,
        json: None,
        phones_only: false,
        lines: Vec::new(),
        out: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{arg} needs a value"));
        let num = |s: String, what: &str| s.parse::<f64>().map_err(|_| format!("{what} takes a number"));
        match arg.as_str() {
            "--model" => a.model = value()?.into(),
            "--ref" => a.reference = value()?.into(),
            "--ref-text" => a.ref_text = value()?.into(),
            "--provider" => a.opts.provider = value()?.parse()?,
            "--threads" => a.opts.threads = num(value()?, "--threads")? as usize,
            "--int8" => a.opts.int8 = true,
            "--runtime" => a.opts.runtime = Some(value()?.into()),
            "--seed" => a.opts.seed = Some(value()?.parse().map_err(|_| "--seed takes a number")?),
            "--aux" => a.aux.push(value()?.into()),
            "--voice" => a.voice = Some(value()?.into()),
            "--save-voice" => a.save_voice = Some(value()?.into()),
            "--top-k" => a.settings.sampling.top_k = num(value()?, "--top-k")? as usize,
            "--top-p" => a.settings.sampling.top_p = num(value()?, "--top-p")? as f32,
            "--temperature" => a.settings.sampling.temperature = num(value()?, "--temperature")? as f32,
            "--speed" => a.settings.speed = num(value()?, "--speed")? as f32,
            "--split" => a.settings.split = value()?.parse()?,
            "--interval" => a.settings.fragment_interval = num(value()?, "--interval")? as f32,
            "--bench" => a.bench = num(value()?, "--bench")? as usize,
            "--json" => a.json = Some(value()?.into()),
            "--out" => a.out = Some(value()?.into()),
            "--phones" => a.phones_only = true,
            "-h" | "--help" => return Err(usage()),
            s if s.starts_with("--") => return Err(format!("unknown option {s}\n{}", usage())),
            _ => a.lines.push(arg),
        }
    }
    if a.model.as_os_str().is_empty() || a.lines.is_empty() {
        return Err(usage());
    }
    Ok(a)
}

/// Peak resident memory in MB (Linux; None elsewhere).
fn peak_rss_mb() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kb: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024.0)
}

/// Length, loudness and pauses of a take, as the owner measures theirs: RMS and peak in dBFS, and the
/// silent stretches of 0.2 s or more inside the speech (20 ms windows under -45 dBFS; the lead-in and the
/// tail are not pauses).
fn levels(audio: &[f32], sr: u32) -> serde_json::Value {
    let db = |v: f64| 20.0 * v.max(1e-9).log10();
    let rms = (audio.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / audio.len().max(1) as f64).sqrt();
    let peak = audio.iter().fold(0f32, |m, &s| m.max(s.abs())) as f64;
    let win = (sr as usize / 50).max(1);
    let loud: Vec<bool> = audio
        .chunks(win)
        .map(|w| db((w.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / w.len() as f64).sqrt()) > -45.0)
        .collect();
    let (first, last) = (loud.iter().position(|&l| l), loud.iter().rposition(|&l| l));
    let mut pauses = Vec::new();
    if let (Some(a), Some(b)) = (first, last) {
        let mut run_start = None;
        for (i, &l) in loud.iter().enumerate().take(b + 1).skip(a) {
            match (l, run_start) {
                (false, None) => run_start = Some(i),
                (true, Some(s)) => {
                    let secs = (i - s) as f64 * win as f64 / sr as f64;
                    if secs >= 0.2 {
                        pauses.push(serde_json::json!({"at_s": s as f64 * win as f64 / sr as f64, "s": secs}));
                    }
                    run_start = None;
                }
                _ => {}
            }
        }
    }
    serde_json::json!({
        "seconds": audio.len() as f64 / sr as f64,
        "rms_dbfs": db(rms),
        "peak_dbfs": db(peak),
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

fn run(a: Args) -> Result<(), String> {
    let e = |e: kafka_sovits::Error| e.to_string();
    if a.phones_only {
        let front = kafka_sovits::text::FrontEnd::load(&a.model).map_err(e)?;
        for line in &a.lines {
            let p = front.phones(&kafka_sovits::text::with_stop(line));
            println!(
                "{}",
                serde_json::json!({"text": line, "norm": p.norm, "symbols": p.symbols, "ids": p.ids})
            );
        }
        return Ok(());
    }
    let t = Instant::now();
    // A voice file skips the clips and the four graphs that read them (HuBERT and the speaker model).
    let mut engine = match &a.voice {
        Some(v) => SovitsEngine::load_voice(&a.model, v, &a.opts).map_err(e)?,
        None => {
            let ref_text = std::fs::read_to_string(&a.ref_text)
                .map_err(|err| format!("cannot read {}: {err}", a.ref_text.display()))?;
            SovitsEngine::load(&a.model, &a.reference, ref_text.trim(), &a.aux, &a.opts).map_err(e)?
        }
    };
    let load = t.elapsed();
    if let Some(p) = &a.save_voice {
        engine.save_voice(p).map_err(e)?;
        eprintln!("wrote {}", p.display());
    }
    engine.settings = a.settings;
    let rss_loaded = peak_rss_mb();
    eprintln!(
        "loaded on {} in {} ms (prompt {} tokens, transcript {} phonemes)",
        engine.device().name(),
        load.as_millis(),
        engine.reference().prompt.len(),
        engine.reference().ids.len()
    );
    if let Some(dir) = &a.out {
        std::fs::create_dir_all(dir).map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
    }
    let mut report = Vec::new();
    for (i, line) in a.lines.iter().enumerate() {
        let first = engine.say(line).map_err(e)?;
        let mut runs = vec![first.clone()];
        for _ in 0..a.bench {
            runs.push(engine.say(line).map_err(e)?);
        }
        let timed = if runs.len() > 1 { &runs[1..] } else { &runs[..] };
        let secs = |f: &dyn Fn(&Synthesis) -> f64| median(timed.iter().map(f).collect());
        let total = secs(&|s| s.elapsed.as_secs_f64());
        let first_audio = secs(&|s| s.first_audio.as_secs_f64());
        let audio = secs(&|s| s.seconds());
        let per_token = secs(&|s| s.sum(|f| f.decode_time).as_secs_f64() / s.tokens().max(1) as f64);
        let ms =
            |f: &dyn Fn(&kafka_sovits::Fragment) -> std::time::Duration| secs(&|s| s.sum(f).as_secs_f64()) * 1000.0;
        let r = serde_json::json!({
            "text": line,
            "fragments": first.fragments.iter().map(|f| serde_json::json!({
                "norm": f.phones.norm, "symbols": f.phones.symbols, "ids": f.phones.ids, "tokens": f.tokens,
                "audio_s": f.audio.len() as f64 / first.sample_rate as f64,
            })).collect::<Vec<_>>(),
            "audio_s": first.seconds(),
            "runs": timed.len(),
            "first_audio_s": first_audio,
            "total_s": total,
            "rtf": total / audio.max(1e-6),
            "text_ms": ms(&|f| f.text_time),
            "prefill_ms": ms(&|f| f.prefill_time),
            "decode_ms": ms(&|f| f.decode_time),
            "decode_ms_per_token": per_token * 1000.0,
            "vits_ms": ms(&|f| f.vits_time),
            "levels": levels(&first.audio, first.sample_rate),
        });
        eprintln!(
            "line {i}: {} fragments, {} tokens, {:.2} s of audio; first audio {:.2} s, all {:.2} s (RTF {:.2}; prefill {:.0} ms, {:.1} ms a token, VITS {:.0} ms)",
            first.fragments.len(),
            first.tokens(),
            first.seconds(),
            first_audio,
            total,
            total / audio.max(1e-6),
            r["prefill_ms"].as_f64().unwrap_or(0.0),
            per_token * 1000.0,
            r["vits_ms"].as_f64().unwrap_or(0.0)
        );
        if let Some(dir) = &a.out {
            let path = dir.join(format!("line{i}.wav"));
            std::fs::write(&path, wav_bytes(&first.audio, first.sample_rate))
                .map_err(|err| format!("cannot write {}: {err}", path.display()))?;
        }
        report.push(r);
    }
    let summary = serde_json::json!({
        "device": engine.device().name(),
        "load_ms": load.as_millis() as u64,
        "prompt_tokens": engine.reference().prompt.len(),
        "reference_clips": engine.reference().clips,
        "settings": format!("{:?}", engine.settings),
        "peak_rss_mb_after_load": rss_loaded,
        "peak_rss_mb": peak_rss_mb(),
        "lines": report,
    });
    if let Some(p) = &a.json {
        std::fs::write(p, serde_json::to_string_pretty(&summary).unwrap_or_default())
            .map_err(|err| format!("cannot write {}: {err}", p.display()))?;
    }
    if let Some(mb) = peak_rss_mb() {
        eprintln!("peak RSS {mb:.0} MB");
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

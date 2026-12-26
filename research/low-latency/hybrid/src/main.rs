//! Offline benchmark on public inputs only. No server, networking or kit.
#![forbid(unsafe_code)]

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::ExitCode,
    time::{Duration, Instant},
};

use kafka_lux::dsp;
use kafka_sovits::{EngineOptions, Provider, SovitsEngine, Stop};
use koaxia_stream::{Event, SAMPLE_RATE, Worker};
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};

mod acoustic;
#[cfg(any(unix, test))]
mod pipe;
mod pipeline;
mod semantic;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const LINES: &str = include_str!("../../../../app/sovits/tests/data/lines.txt");
const CHALLENGE: &str = include_str!("../../challenge.txt");
const PROSODY: &str = include_str!("../../prosody.txt");
const USAGE: &str = "speech-hybrid <sentence|chunks|split|serial|pipeline|staged|adaptive|lux> <fp32|int8> <threads 1..4> <pipe | warm rounds 0..100 + fresh output folder> [seed] [first tokens 8..48] [initial line] [parity|challenge|prosody]";

#[derive(Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Sentence,
    Chunks,
    Split,
    Serial,
    Pipeline,
    Staged,
    Adaptive,
    Lux,
}

impl Mode {
    fn overlaps(self) -> bool {
        matches!(self, Self::Pipeline | Self::Adaptive | Self::Staged)
    }
}

fn check(flag: &Stop) -> Result<()> {
    if flag.is_stopped() {
        Err("line cancelled".into())
    } else {
        Ok(())
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

#[derive(Default)]
struct Stats {
    tokens: Vec<Vec<i64>>,
    chunks: Vec<usize>,
    text_ms: f64,
    prefill_ms: f64,
    step_ms: Vec<f64>,
    condition_ms: f64,
    decoder_ms: f64,
    wave_ms: f64,
    initial: Option<FirstBlock>,
}

#[derive(Serialize)]
struct FirstBlock {
    codes: usize,
    fill_ms: f64,
    acoustic_ms: f64,
    wave_ms: f64,
}

fn folder(name: &str) -> Result<PathBuf> {
    env::var_os(name)
        .map(PathBuf::from)
        .ok_or_else(|| format!("set {name}").into())
}

fn create_output(path: &Path) -> Result<()> {
    let parent = path.parent().ok_or("missing output parent")?;
    let dir = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    if dir
        .canonicalize()?
        .ancestors()
        .any(|p| p.join("tools/make_kit.sh").is_file() || p.join(".git").is_file() || p.join(".git/HEAD").is_file())
    {
        return Err("write the experiment outside any checkout".into());
    }
    fs::create_dir(path)?;
    Ok(())
}

fn digest(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(64);
    for v in Sha256::digest(bytes) {
        write!(hex, "{v:02x}").expect("writing to a String is infallible");
    }
    hex
}

/// Process-wide user + kernel ticks. The harness resolves CLK_TCK on Linux.
fn cpu_ticks() -> Option<u64> {
    let proc = fs::read_to_string("/proc/self/stat").ok()?;
    let mut fields = proc.rsplit_once(')')?.1.split_whitespace();
    // 'state' is field 3. utime and stime are fields 14 and 15.
    let user = fields.nth(11)?.parse::<u64>().ok()?;
    user.checked_add(fields.next()?.parse().ok()?)
}

fn peak_mib() -> Option<f64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|s| s.strip_prefix("VmHWM:"))?
        .split_whitespace()
        .next()?
        .parse::<f64>()
        .ok()
        .map(|kb| kb / 1024.0)
}

fn worker(mode: Mode, opts: &EngineOptions, first: usize) -> Result<Worker<Stats>> {
    if mode == Mode::Lux {
        let mut phonemes = kafka_lux::ProcessPhonemizer::spawn(&folder("LUX_HELPER")?, &[])?;
        let refs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../refs");
        let mut engine = kafka_lux::LuxEngine::load_with_text(
            &folder("KAFKA_LUX_ONNX")?,
            &refs.join("kafka_ref_short.wav"),
            &fs::read_to_string(refs.join("kafka_ref_short.txt"))?,
            &mut phonemes,
            opts,
        )?;
        return Ok(Worker::spawn(move |text, out| {
            let mut stats = Stats::default();
            let mut delivered = Ok(());
            engine
                .say_streaming(&text, &mut phonemes, 1.0, 0.0, &mut |pcm| {
                    if delivered.is_ok() {
                        delivered = out.send_f32(pcm);
                        stats.chunks.push(pcm.len());
                    }
                })
                .map_err(|e| e.to_string())?;
            delivered.map_err(|e| e.to_string())?;
            Ok(stats)
        })?);
    }
    let folder = folder("KAFKA_SOVITS_MODEL")?;
    if matches!(mode, Mode::Sentence | Mode::Chunks) {
        let engine = SovitsEngine::load(&folder, opts)?;
        if engine.device() != kafka_sovits::Device::Cpu || engine.fixed_cache() {
            return Err("expected CPU and growing cache".into());
        }
        let mut render = pipeline::reference(Box::new(engine), mode == Mode::Chunks);
        Ok(Worker::spawn(move |s, out| render(s, out).map_err(|e| e.to_string()))?)
    } else {
        let mut engine = pipeline::Hybrid::load(&folder, &self::folder("SPEECH_GRAPHS")?, mode, opts, first)?;
        Ok(Worker::spawn_streaming(move |s, out| {
            engine.render(s, out).map_err(|e| e.to_string())
        })?)
    }
}

fn percentile(values: &[f64], p: usize) -> f64 {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    v.get((v.len() * p).div_ceil(100).saturating_sub(1))
        .copied()
        .unwrap_or_default()
}

/// Delay needed beyond the first received frame to play exactly at 24 kHz.
/// Zero means that even starting immediately would never have run dry.
fn prebuffer(arrivals: &[(f64, usize)]) -> f64 {
    let Some(&(first, _)) = arrivals.first() else {
        return 0.0;
    };
    let (mut samples, mut wait) = (0, 0.0_f64);
    for &(when, count) in arrivals {
        wait = wait.max(when - first - 1000.0 * samples as f64 / SAMPLE_RATE as f64);
        samples += count;
    }
    wait
}

// Return the window and the exact sample where accumulated energy first
// passes that window's threshold. A packet gap can fall inside the window.
fn activity(pcm: &[i16]) -> Option<(usize, usize)> {
    for (index, window) in pcm.chunks(480).enumerate() {
        let target = window.len() as f64 * 32767.0_f64.powi(2) * 10.0_f64.powf(-4.5);
        let mut sum = 0.0;
        for (offset, &sample) in window.iter().enumerate() {
            sum += f64::from(sample).powi(2);
            if sum > target {
                return Some((index, 480 * index + offset));
            }
        }
    }
    None
}

fn take(w: &Worker<Stats>, text: &str, index: usize, round: usize, output: &Path) -> Result<serde_json::Value> {
    let mut pcm = Vec::new();
    let mut arrivals = Vec::new();
    let before = cpu_ticks();
    let start = Instant::now();
    let line = w.submit(text.to_owned())?;
    let stats = loop {
        match line.recv_timeout(Duration::from_secs(30))? {
            Event::Pcm(mut frame) => {
                arrivals.push((ms(start.elapsed()), frame.len()));
                pcm.append(&mut frame);
            }
            Event::Done(result) => break result?,
        }
    };
    let wall = ms(start.elapsed());
    let cpu = before.and_then(|a| cpu_ticks()?.checked_sub(a));
    let first = arrivals.first().ok_or("no PCM")?.0;
    let (active, crossing) = activity(&pcm).ok_or("silent take")?;
    let mut samples = 0;
    let audible = arrivals
        .iter()
        .find(|(_, n)| {
            samples += n;
            samples >= ((active + 1) * 480).min(pcm.len())
        })
        .ok_or("missing speech")?
        .0;
    let seconds = pcm.len() as f64 / SAMPLE_RATE as f64;
    if stats.chunks.iter().sum::<usize>() != pcm.len() {
        return Err("incomplete PCM delivery".into());
    }
    // These operations happen after stopping the timer. No cache or replay.
    let token_digest = digest(&serde_json::to_vec(&stats.tokens)?);
    let floats = pcm.iter().map(|&x| x as f32 / 32767.0).collect::<Vec<_>>();
    let wav = dsp::wav_bytes(&floats, SAMPLE_RATE);
    let wave_digest = digest(&wav);
    if round == 1 || round == 0 {
        let label = if round == 0 { "cold-" } else { "" };
        fs::write(output.join(format!("{label}line{index}.wav")), wav)?;
    }
    Ok(json!({
        "line": index, "round": round, "tokens_sha256":token_digest, "wav_sha256":wave_digest,
        "tokens":stats.tokens.iter().map(Vec::len).sum::<usize>(), "sentences":stats.tokens.len(),
        "text_ms":stats.text_ms, "prefill_ms":stats.prefill_ms, "condition_ms":stats.condition_ms,
        "step_ms":percentile(&stats.step_ms,50), "step_p95_ms":percentile(&stats.step_ms,95),
        "decoder_ms":stats.decoder_ms, "wave_ms":stats.wave_ms, "initial":stats.initial,
        "first_ms":first, "active_ms":audible, "onset_ms":20*active,
        "energy_sample":crossing,
        "prebuffer_ms":prebuffer(&arrivals), "cpu_ticks":cpu, "wall_ms":wall, "samples":pcm.len(), "seconds":seconds,
        "rtf":wall/(seconds*1000.0), "chunks":stats.chunks,"arrivals":arrivals,
    }))
}

fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let mode = match args.next().and_then(|x| x.into_string().ok()).as_deref() {
        Some("sentence") => Mode::Sentence,
        Some("chunks") => Mode::Chunks,
        Some("split") => Mode::Split,
        Some("serial") => Mode::Serial,
        Some("pipeline") => Mode::Pipeline,
        Some("staged") => Mode::Staged,
        Some("adaptive") => Mode::Adaptive,
        Some("lux") => Mode::Lux,
        _ => return Err(USAGE.into()),
    };
    let int8 = match args.next().and_then(|x| x.into_string().ok()).as_deref() {
        Some("int8") => true,
        Some("fp32") => false,
        _ => return Err(USAGE.into()),
    };
    let threads: usize = args.next().ok_or(USAGE)?.to_str().ok_or(USAGE)?.parse()?;
    let action = args.next().ok_or(USAGE)?;
    let (rounds, output): (usize, Option<PathBuf>) = if action == "pipe" {
        (0, None)
    } else {
        (
            action.to_str().ok_or(USAGE)?.parse()?,
            Some(PathBuf::from(args.next().ok_or(USAGE)?)),
        )
    };
    let seed: u64 = args
        .next()
        .unwrap_or_else(|| "1234".into())
        .to_str()
        .ok_or(USAGE)?
        .parse()?;
    let first: usize = args
        .next()
        .unwrap_or_else(|| "9".into())
        .to_str()
        .ok_or(USAGE)?
        .parse()?;
    let initial: usize = args
        .next()
        .unwrap_or_else(|| "0".into())
        .to_str()
        .ok_or(USAGE)?
        .parse()?;
    let (suite, texts) = match args.next() {
        None => ("parity", LINES),
        Some(s) if s == "parity" => ("parity", LINES),
        Some(s) if s == "challenge" && output.is_some() => ("challenge", CHALLENGE),
        Some(s) if s == "prosody" && output.is_some() => ("prosody", PROSODY),
        _ => return Err(USAGE.into()),
    };
    let lines = texts.lines().collect::<Vec<_>>();
    if !(1..=4).contains(&threads)
        || (mode.overlaps() && threads < 2)
        || rounds > 100
        || !(8..=48).contains(&first)
        || initial >= lines.len()
        || (output.is_none() && (initial != 0 || !mode.overlaps()))
        || args.next().is_some()
    {
        return Err(USAGE.into());
    }
    let opts = EngineOptions {
        provider: Provider::Cpu,
        threads,
        seed: Some(seed),
        int8,
        ..Default::default()
    };
    let Some(output) = output else {
        #[cfg(unix)]
        return pipe::stdio(worker(mode, &opts, first)?);
        #[cfg(not(unix))]
        return Err("the research pipe requires a Unix host".into());
    };
    create_output(&output)?;
    let load = Instant::now();
    let w = worker(mode, &opts, first)?;
    let load_ms = ms(load.elapsed());
    let mut takes = Vec::new();
    for round in 0..=rounds {
        for i in 0..if rounds == 0 { 1 } else { lines.len() } {
            let index = (initial + i) % lines.len();
            let take = take(&w, lines[index], index, round, &output)?;
            eprintln!(
                "round {round}, line {index}, first {} ms, cost {}",
                take["first_ms"], take["rtf"]
            );
            takes.push(take);
        }
    }
    let peak = peak_mib();
    w.shutdown(Duration::from_secs(10))?;
    let report = json!({
        "mode":mode, "device":"CPU", "ort":kafka_lux::engine::runtime_version(),
        "suite":suite, "lines_sha256":digest(lines.join("\n").as_bytes()),
        "threads":threads, "int8":int8, "seed":seed, "first_tokens":first,
        "load_ms":load_ms, "peak_rss_mib":peak, "takes":takes,
    });
    fs::write(output.join("report.json"), serde_json::to_vec_pretty(&report)?)?;
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn energy_threshold_can_be_crossed_after_a_packet_boundary() {
        let mut audio = vec![0; 480];
        assert_eq!(activity(&audio), None);
        audio[240..].fill(1500);
        assert_eq!(activity(&audio), Some((0, 247)));
        audio.fill(0);
        audio.push(i16::MIN);
        assert_eq!(activity(&audio), Some((1, 480)));
    }

    #[test]
    fn delays_are_relative_to_playback_and_count_each_gap_once() {
        assert_eq!(prebuffer(&[(100., 2400), (200., 1200), (230., 2400)]), 0.);
        assert_eq!(prebuffer(&[(100., 2400), (230., 1200), (300., 2400)]), 50.);
    }
    #[test]
    fn warm_quantiles_use_the_nearest_rank() {
        let v = (1..=20).map(f64::from).collect::<Vec<_>>();
        assert_eq!(percentile(&v, 50), 10.);
        assert_eq!(percentile(&v, 95), 19.);
    }

    #[test]
    #[ignore = "requires verified public export and split graphs"]
    fn real_worker_keeps_the_voice_after_an_interrupted_long_line() -> Result<()> {
        let opts = EngineOptions {
            provider: Provider::Cpu,
            threads: 2,
            seed: Some(1234),
            int8: true,
            ..Default::default()
        };
        let line = LINES.lines().next().unwrap();
        let run = |mode| -> Result<serde_json::Value> {
            let w = worker(mode, &opts, 9)?;
            let result = take(&w, line, 0, 2, Path::new("."))?;
            if matches!(mode, Mode::Pipeline | Mode::Staged) {
                let interrupted = w.submit(LINES.lines().last().unwrap().to_owned())?;
                assert!(matches!(
                    interrupted.recv_timeout(Duration::from_secs(30))?,
                    Event::Pcm(_)
                ));
                interrupted.cancel();
                let again = take(&w, line, 0, 2, Path::new("."))?;
                assert!(matches!(
                    interrupted.recv_timeout(Duration::ZERO),
                    Err(koaxia_stream::Error::Cancelled)
                ));
                assert_eq!(result["wav_sha256"], again["wav_sha256"]);
                assert_eq!(result["tokens_sha256"], again["tokens_sha256"]);
                assert!(result["chunks"].as_array().unwrap().len() > 2);
                // A punctuation-only phrase can be committed before a
                // complete one. Require real PCM before closing text input.
                let stream = w.begin()?;
                stream.push_bytes(b"!!! Hello there. W")?;
                assert!(matches!(stream.recv_timeout(Duration::from_secs(30))?, Event::Pcm(_)));
                stream.push_bytes(b"elcome back.")?;
                stream.finish()?;
                loop {
                    if let Event::Done(done) = stream.recv_timeout(Duration::from_secs(30))? {
                        assert_eq!(done?.tokens.len(), 2);
                        break;
                    }
                }
            }
            w.shutdown(Duration::from_secs(10))?;
            Ok(result)
        };
        let base = run(Mode::Sentence)?;
        let split = run(Mode::Split)?;
        let pipelined = run(Mode::Pipeline)?;
        assert_eq!(base["wav_sha256"], split["wav_sha256"]);
        assert_eq!(base["tokens_sha256"], pipelined["tokens_sha256"]);
        assert_eq!(base["samples"], pipelined["samples"]);
        let staged = run(Mode::Staged)?;
        assert_eq!(pipelined["wav_sha256"], staged["wav_sha256"]);
        assert_eq!(pipelined["tokens_sha256"], staged["tokens_sha256"]);
        Ok(())
    }
}

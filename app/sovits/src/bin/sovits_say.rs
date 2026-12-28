//! `sovits-say`: lines through the Rust GPT-SoVITS engine, for checks and measurements.
//!
//! ```text
//! sovits-say --model <onnx folder> [--voice <voice.json>] [--provider auto|cpu|cuda|directml] [--pick]
//!            [--threads N] [--int8|--fp16] [--cache fixed|growing] [--runtime <onnxruntime library>] [--seed N]
//!            [--top-k N] [--top-p F] [--temperature F] [--speed F] [--split cut0|cut3|cut4|keep-stops] [--interval S]
//!            [--pad-decoder] [--early] [--bench N] [--for SECONDS] [--json <file>] [--out <folder>] [--until-closed]
//!            [--lines <file>] "<text>" ["<text>" ...]
//! sovits-say --model <onnx folder> --ref <clip> --ref-text <file> [--aux <clip>]... [--timbre extra|all]
//!            [--save-voice <file>] ...
//! sovits-say --model <onnx folder> --phones "<text>" ...
//! sovits-say --check-clips <original.wav> [<other.wav> ...]
//! ```
//!
//! `--check-clips` needs only the WAVs. It prints measurements in order, without names or paths.
//! Put the original before any higher-rate copies (see `app/sovits/REFERENCE_CLIPS.md`).
//!
//! `--pick` takes the first of the provider's devices, or the processor, that says a test line right and in time.
//!
//! `--early` (also `--stream-chunks`) hands a long sentence over in pieces while it is still being made
//! (`SovitsEngine::early`). This is another take. `--pad-decoder` tests masked padding independently of the GPT's
//! `--cache`. Padding hands over each finished window after all tokens are known. Both options are off by
//! default and require a format 3 export. The report says which were active.
//!
//! `--until-closed` ends it when its standard input ends: with the program that started it.
//!
//! The voice is the folder's `voice.json` unless `--voice` names another, or `--ref` encodes clips (which
//! needs a folder exported with `--voice-graphs`). With `--aux` clips the timbre is theirs alone, as in GPT-SoVITS's
//! own window; `--timbre all` takes the main clip too. `--save-voice` writes that to a `voice.json`. Neither it nor the
//! takes may go into a checkout of this repository, which is public: a trained voice is private. The settings default
//! to the recipe's (`docs/SOVITS_V2PRO.md`). `--phones` only prints the phonemes.
//!
//! Every line is said once (to `<out>/line<i>.wav` at 32 kHz). That round is the warm-up, and its first line is the
//! first one after loading. `--bench N` says all of them N more times, round by round, and only these takes are
//! measured (without `--bench`, the warm-up is). `--for` ends the measuring after so many seconds, warm-up included,
//! wherever a line then is: a slow device gives fewer takes, not a longer wait.
//!
//! The report (`--json`) has the device, its card and driver, the ONNX Runtime version, the load, the first line after
//! it, the middle and 95th percentile of the time to the first sound, for a second of speech, for a token, for the
//! start of a line and for the decoder, the peak memory of the process and of the card, and each line with its takes.
//! It is written too when a line fails, with the reason in `error`. It holds no path but one that such a reason names.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use kafka_lux::card::peak_memory_mb;
use kafka_lux::dsp::wav_bytes;
use kafka_lux::engine::runtime_version;
use kafka_sovits::text::{FrontEnd, fragments};
use kafka_sovits::voice::ClipReport;
use kafka_sovits::{Card, EngineOptions, Error, Settings, SovitsConfig, SovitsEngine, Stop, Synthesis, Timbre, Voice};
use serde_json::{Value, json};

#[derive(Default)]
struct Args {
    model: PathBuf,
    voice: Option<PathBuf>,
    clips: Vec<PathBuf>,
    timbre: Timbre,
    ref_text: Option<PathBuf>,
    save_voice: Option<PathBuf>,
    opts: EngineOptions,
    settings: Settings,
    early: bool,
    bench: usize,
    limit: Option<Duration>,
    pick: bool,
    json: Option<PathBuf>,
    out: Option<PathBuf>,
    phones_only: bool,
    lines: Vec<String>,
}

const USAGE: &str = "usage: sovits-say --check-clips <original.wav> [<other.wav> ...]\n       \
                     sovits-say --model <folder> [--voice file | --ref clip --ref-text file [--aux clip]... \
                     [--timbre extra|all] [--save-voice file]] [--provider auto|cpu|cuda|directml] [--pick] [--threads N] [--int8|--fp16] [--cache fixed|growing] \
                     [--runtime lib] [--seed N] [--top-k N] [--top-p F] [--temperature F] [--speed F] \
                     [--split cut0|cut3|cut4|keep-stops] [--interval S] [--pad-decoder] [--early|--stream-chunks] [--bench N] [--for seconds] [--json file] \
                     [--out folder] [--until-closed] [--phones] [--lines file] \"text\" [\"text\" ...]";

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

fn parse(mut it: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut a = Args::default();
    let mut aux = Vec::new();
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
            "--timbre" => a.timbre = value()?.parse()?,
            "--save-voice" => a.save_voice = Some(value()?.into()),
            "--provider" => a.opts.provider = value()?.parse()?,
            "--pick" => a.pick = true,
            "--threads" => a.opts.threads = number(name, value()?)?,
            "--int8" => a.opts.int8 = true,
            "--fp16" => a.opts.fp16 = true,
            "--cache" => {
                a.opts.fixed_cache = Some(match value()?.as_str() {
                    "fixed" => true,
                    "growing" => false,
                    other => return Err(format!("--cache is fixed or growing, not {other:?}")),
                })
            }
            "--runtime" => a.opts.runtime = Some(value()?.into()),
            "--seed" => a.opts.seed = Some(number(name, value()?)?),
            "--top-k" => sampling.top_k = number(name, value()?)?,
            "--top-p" => sampling.top_p = number(name, value()?)?,
            "--temperature" => sampling.temperature = number(name, value()?)?,
            "--speed" => a.settings.speed = number(name, value()?)?,
            "--split" => a.settings.split = value()?.parse()?,
            "--interval" => a.settings.fragment_interval = number(name, value()?)?,
            "--pad-decoder" => a.opts.padded_decoder = true,
            "--early" | "--stream-chunks" => a.early = true,
            "--bench" => a.bench = number(name, value()?)?,
            "--for" => a.limit = Some(Duration::from_secs(number(name, value()?)?)),
            "--lines" => {
                let file = value()?;
                let text = std::fs::read_to_string(&file).map_err(|e| format!("cannot read {file}: {e}"))?;
                let lines = text.trim_start_matches('\u{feff}').lines().map(str::trim);
                a.lines.extend(lines.filter(|l| !l.is_empty()).map(String::from));
            }
            "--json" => a.json = Some(value()?.into()),
            "--out" => a.out = Some(value()?.into()),
            "--phones" => a.phones_only = true,
            "--until-closed" => {
                std::thread::spawn(|| {
                    let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
                    std::process::exit(3);
                });
            }
            "-h" | "--help" => return Err(USAGE.into()),
            _ if name.starts_with("--") => return Err(format!("unknown option {name}\n{USAGE}")),
            _ => a.lines.push(arg),
        }
    }
    if a.model.as_os_str().is_empty() || a.lines.is_empty() {
        return Err(USAGE.into());
    }
    if a.opts.int8 && a.opts.fp16 {
        return Err("pick one precision: --int8 or --fp16".into());
    }
    if !(0.5..=2.0).contains(&a.settings.speed) {
        return Err("--speed must be between 0.5 and 2".into());
    }
    if !(0.0..=1.0).contains(&a.settings.sampling.top_p) {
        return Err("--top-p must be between 0 and 1".into());
    }
    if !a.settings.sampling.temperature.is_finite() || a.settings.sampling.temperature <= 0.0 {
        return Err("--temperature needs a finite positive number".into());
    }
    if !(0.0..=5.0).contains(&a.settings.fragment_interval) {
        return Err("--interval must be between 0 and 5 seconds".into());
    }
    if let Some(limit) = a.limit {
        deadline(limit)?;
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

fn deadline(limit: Duration) -> Result<Instant, String> {
    Instant::now()
        .checked_add(limit)
        .ok_or_else(|| "--for is too long for this clock".into())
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

/// The value below which `part` of them lie, between two of them where it falls there (as NumPy's `percentile`).
/// `None` without any.
fn at_part(mut v: Vec<f64>, part: f64) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    let place = part * v.len().checked_sub(1)? as f64;
    let (low, high) = (v[place.floor() as usize], v[place.ceil() as usize]);
    Some(low + (high - low) * place.fract())
}

/// The middle and the 95th percentile, and how many there were.
fn spread(v: Vec<f64>) -> Value {
    json!({"n": v.len(), "median": at_part(v.clone(), 0.5), "p95": at_part(v, 0.95)})
}

/// The most of the card's memory this process held, looked at ten times a second on a thread of its own.
struct CardWatch {
    done: Arc<AtomicBool>,
    peak: Option<std::thread::JoinHandle<Option<f64>>>,
}

impl CardWatch {
    fn start(card: Card) -> Self {
        let done = Arc::new(AtomicBool::new(false));
        let stop = done.clone();
        let peak = std::thread::spawn(move || {
            let mut peak: Option<f64> = None;
            loop {
                let last = stop.load(Ordering::Relaxed);
                if let Some(mb) = card.used_mb() {
                    peak = Some(peak.unwrap_or(0.0).max(mb));
                }
                if last {
                    return peak;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        CardWatch { done, peak: Some(peak) }
    }

    fn finish(mut self) -> Option<f64> {
        self.done.store(true, Ordering::Relaxed);
        self.peak.take()?.join().ok()?
    }
}

impl Drop for CardWatch {
    fn drop(&mut self) {
        // A failed write can end the measurement before finish.
        self.done.store(true, Ordering::Relaxed);
    }
}

/// Minimum extra wait after first sound for continuous playback, computed from actual deliveries.
/// A player starting at t must have received piece i by t + the duration of all earlier pieces.
/// This is a bound at the engine output. The worker, bridge and audio device add their own delays.
#[derive(Default)]
struct Delivery {
    first: Option<Duration>,
    samples: usize,
    buffer: f64,
    handoffs: usize,
}

impl Delivery {
    fn add(&mut self, elapsed: Duration, samples: usize, rate: u32) {
        if samples == 0 {
            return;
        }
        let first = *self.first.get_or_insert(elapsed);
        let available = self.samples as f64 / f64::from(rate);
        self.buffer = self.buffer.max(elapsed.saturating_sub(first).as_secs_f64() - available);
        self.samples += samples;
    }
}

/// What one take took. The takes themselves are not kept: a hundred of them would be most of the memory measured.
#[derive(Clone)]
struct Take {
    seconds: f64,
    first_audio: f64,
    buffer: f64,
    total: f64,
    text_ms: f64,
    /// For each fragment.
    start_ms: Vec<f64>,
    decoder_ms: Vec<f64>,
    /// For each token but the first of a fragment.
    token_ms: Vec<f64>,
    tokens: usize,
    handoffs: usize,
    early_pieces: usize,
}

impl Take {
    fn of(s: &Synthesis, delivery: &Delivery) -> Self {
        let ms = |d: Duration| 1000.0 * d.as_secs_f64();
        Take {
            seconds: s.seconds(),
            first_audio: s.first_audio.as_secs_f64(),
            buffer: delivery.buffer,
            total: s.elapsed.as_secs_f64(),
            text_ms: ms(s.sum(|f| f.text_time)),
            start_ms: s.fragments.iter().map(|f| ms(f.prefill_time)).collect(),
            decoder_ms: s.fragments.iter().map(|f| ms(f.vits_time)).collect(),
            token_ms: s.fragments.iter().flat_map(|f| &f.step_times).map(|&d| ms(d)).collect(),
            tokens: s.tokens(),
            handoffs: delivery.handoffs,
            early_pieces: s.fragments.iter().map(|f| f.blends.len()).sum(),
        }
    }

    /// Seconds spent for each second of speech.
    fn cost(&self) -> f64 {
        self.total / self.seconds.max(1e-9)
    }
}

/// One line: the take that was kept, and what each measured take took.
fn line_report(text: &str, first: &Synthesis, joins: &[usize], takes: &[Take]) -> Value {
    let each = |f: &dyn Fn(&Take) -> f64| takes.iter().map(f).collect::<Vec<_>>();
    let mid = |f: &dyn Fn(&Take) -> f64| at_part(each(f), 0.5);
    let seconds = |sample: usize| sample as f64 / f64::from(first.sample_rate);
    let mut blends = Vec::new();
    let mut start = 0;
    for sentence in &first.fragments {
        for part in &sentence.blends {
            blends.push([seconds(start + part.start), seconds(start + part.end)]);
        }
        start += sentence.audio.len();
    }
    json!({
        "text": text,
        "fragments": first.fragments.iter().map(|f| json!({
            "norm": f.phones.norm, "symbols": f.phones.symbols, "ids": f.phones.ids, "tokens": f.tokens,
            "audio_s": f.audio.len() as f64 / f64::from(first.sample_rate), "cut": f.cut,
        })).collect::<Vec<_>>(),
        // With --early or --pad-decoder: handoffs within each sentence of the kept take.
        "joins_s": joins.iter().copied().map(seconds).collect::<Vec<_>>(),
        "blends_s": blends,
        "handoffs_per_run": takes.iter().map(|t| t.handoffs).collect::<Vec<_>>(),
        "early_pieces_per_run": takes.iter().map(|t| t.early_pieces).collect::<Vec<_>>(),
        "runs": takes.len(),
        "warm_up_first_audio_s": first.first_audio.as_secs_f64(),
        "first_audio_s": mid(&|t| t.first_audio),
        "first_audio_all_s": each(&|t| t.first_audio),
        "extra_buffer_s": each(&|t| t.buffer),
        "continuous_start_s": mid(&|t| t.first_audio + t.buffer),
        "total_s": mid(&|t| t.total),
        "rtf": mid(&Take::cost),
        "rtf_all": each(&Take::cost),
        "text_ms": mid(&|t| t.text_ms),
        "prefill_ms": mid(&|t| t.start_ms.iter().sum()),
        "decode_ms": mid(&|t| t.token_ms.iter().sum()),
        "decode_ms_per_token": mid(&|t| t.token_ms.iter().sum::<f64>() / t.tokens.max(1) as f64),
        "vits_ms": mid(&|t| t.decoder_ms.iter().sum()),
        "levels": levels(&first.audio, first.sample_rate),
    })
}

/// All the measured takes together.
fn totals(takes: &[Take]) -> Value {
    let all = |f: &dyn Fn(&Take) -> &Vec<f64>| takes.iter().flat_map(f).copied().collect::<Vec<_>>();
    let audio: f64 = takes.iter().map(|t| t.seconds).sum();
    let duration = (audio > 0.0).then_some(audio);
    let spent: f64 = takes.iter().map(|t| t.total).sum();
    let decoder: f64 = all(&|t| &t.decoder_ms).iter().sum();
    json!({
        "takes": takes.len(),
        "audio_s": audio,
        "first_audio_s": spread(takes.iter().map(|t| t.first_audio).collect()),
        "extra_buffer_s": spread(takes.iter().map(|t| t.buffer).collect()),
        "continuous_start_s": spread(takes.iter().map(|t| t.first_audio + t.buffer).collect()),
        "cost_per_second": spread(takes.iter().map(Take::cost).collect()),
        "cost_per_second_overall": duration.map(|s| spent / s),
        "token_ms": spread(all(&|t| &t.token_ms)),
        "start_of_line_ms": spread(all(&|t| &t.start_ms)),
        "decoder_ms": spread(all(&|t| &t.decoder_ms)),
        "decoder_per_second": duration.map(|s| decoder / 1000.0 / s),
    })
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
            Some(Voice::encode(&a.model, &cfg, &a.clips, &words, a.timbre, &a.opts).map_err(e)?)
        }
        (None, None) => None,
    };
    let encode = t.elapsed();
    if let (Some(voice), Some(path)) = (&voice, &a.save_voice) {
        voice.write(path).map_err(e)?;
        eprintln!("wrote {}", path.display());
    }
    if let Some(dir) = &a.out {
        std::fs::create_dir_all(dir).map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
    }
    let started = Instant::now();
    let mut picked = json!(null);
    let (mut int8, mut fp16) = (a.opts.int8, a.opts.fp16);
    let engine = match voice {
        _ if a.pick => {
            let voice = voice.map_or_else(|| Voice::read(&a.model.join("voice.json")), Ok);
            voice
                .and_then(|voice| kafka_sovits::pick(&a.model, &voice, &a.opts))
                .map(|p| {
                    (int8, fp16) = (p.way.int8, p.way.fp16);
                    let refused = p.refused.iter().map(|r| json!({ "way": r.way.name(), "why": r.why }));
                    picked = json!({ "way": p.way.name(), "cost": p.cost, "refused": refused.collect::<Vec<_>>() });
                    eprintln!("picked: {picked}");
                    p.engine
                })
        }
        Some(voice) => SovitsEngine::load_with_voice(&a.model, voice, &a.opts),
        None => SovitsEngine::load(&a.model, &a.opts),
    };
    let load = started.elapsed();
    let mut report = json!({
        "asked_for": format!("{:?}", a.opts.provider),
        "runtime_version": runtime_version(),
        "int8": int8,
        "fp16": fp16,
        "threads": a.opts.threads,
        "picked": picked,
        "seed": a.opts.seed,
        "voice_encode_ms": encode.as_millis() as u64,
        "load_ms": load.as_millis() as u64,
        "settings": format!("{:?}", a.settings),
        "early_requested": a.early,
        "padded_decoder_requested": a.opts.padded_decoder,
    });
    let result = engine.map_err(e).and_then(|engine| measure(&a, engine, &mut report));
    if let Err(why) = &result {
        report["error"] = json!(why);
    }
    if let Some(path) = &a.json {
        write(path, format!("{report:#}\n").as_bytes())?;
    }
    result
}

/// Says the lines and fills in the report as far as it gets.
fn measure(a: &Args, mut engine: SovitsEngine, report: &mut Value) -> Result<(), String> {
    engine.settings = a.settings;
    engine.early = a.early;
    let device = engine.device();
    let card = device.card();
    report["device"] = json!(device.name());
    report["fixed_cache"] = json!(engine.fixed_cache());
    report["decoder_format"] = json!(engine.config().format);
    report["padded_decoder"] = json!(engine.padded_decoder());
    report["early"] = json!(engine.early_enabled());
    if a.early && !engine.early_enabled() {
        eprintln!("Early playback needs a format 3 export. Speaking whole sentences.");
    }
    if a.opts.padded_decoder && !engine.padded_decoder() {
        eprintln!("Decoder padding is off. It needs a format 3 export and, with --pick, DirectML.");
    }
    report["card"] = json!(card.as_ref().map(|c| &c.name));
    report["driver"] = json!(card.as_ref().and_then(|c| c.driver.as_ref()));
    report["card_memory_mb"] = json!(card.as_ref().map(|c| c.memory_mb));
    report["peak_rss_mb_after_load"] = json!(peak_memory_mb());
    report["peak_card_mb_scope"] = json!("after load, sampled every 100 ms");
    eprintln!(
        "loaded on {}{} in {} ms (voice of {} clips, {} tokens; {} phonemes in its transcript)",
        device.name(),
        card.as_ref().map(|c| format!(" ({})", c.name)).unwrap_or_default(),
        report["load_ms"],
        engine.voice().clips,
        engine.voice().prompt.len(),
        engine.transcript_ids().len()
    );
    let watch = card.map(CardWatch::start);

    let stop = match a.limit {
        Some(limit) => Stop::at(deadline(limit)?),
        None => Stop::new(),
    };
    // The first take of each line, and the ones that count.
    let mut first: Vec<Synthesis> = Vec::new();
    let mut warm_up = Vec::new();
    let rate = engine.config().sample_rate;
    let mut joins: Vec<Vec<usize>> = Vec::new();
    let mut takes: Vec<Vec<Take>> = vec![Vec::new(); a.lines.len()];
    let mut result = Ok(());
    'rounds: for round in 0..=a.bench {
        for (i, line) in a.lines.iter().enumerate() {
            let began = Instant::now();
            let (mut delivery, mut ends) = (Delivery::default(), Vec::new());
            let take = engine.say_streaming(line, &stop, &mut |piece| {
                delivery.add(began.elapsed(), piece.audio.len(), rate);
                if piece.more {
                    delivery.handoffs += 1;
                    if round == 0 {
                        ends.push(delivery.samples);
                    }
                }
            });
            match take {
                Ok(take) if round == 0 => {
                    warm_up.push(Take::of(&take, &delivery));
                    joins.push(ends);
                    if let Some(dir) = &a.out {
                        let wav = wav_bytes(&take.audio, take.sample_rate);
                        write(&dir.join(format!("line{i}.wav")), &wav)?;
                    }
                    first.push(take);
                }
                Ok(take) => takes[i].push(Take::of(&take, &delivery)),
                Err(Error::Stopped) => {
                    // A slow device may finish no line at all: what this one took so far still says how slow.
                    let ms = |d: &Duration| 1000.0 * d.as_secs_f64();
                    let (start, tokens) = engine.unfinished();
                    report["unfinished"] = json!({
                        "line": i,
                        "after_s": began.elapsed().as_secs_f64(),
                        "start_of_line_ms": ms(&start),
                        "tokens": tokens.len(),
                        "token_ms": spread(tokens.iter().map(ms).collect()),
                    });
                    break 'rounds;
                }
                Err(e) => {
                    result = Err(e.to_string());
                    break 'rounds;
                }
            }
        }
    }
    report["out_of_time"] = json!(stop.is_stopped());
    report["first_line_after_load_s"] = json!(first.first().map(|s| s.first_audio.as_secs_f64()));
    report["peak_rss_mb"] = json!(peak_memory_mb());
    report["peak_card_mb"] = json!(watch.and_then(CardWatch::finish));
    if a.bench == 0 {
        takes = warm_up.iter().map(|s| vec![s.clone()]).collect();
    }
    let lines = a.lines.iter().zip(first.iter().zip(&joins)).zip(&takes);
    report["lines"] = lines
        .map(|((text, (first, joins)), t)| line_report(text, first, joins, t))
        .collect();
    report["all"] = totals(&takes.concat());
    report["warm_up"] = totals(&warm_up);

    let number = |v: &Value| v.as_f64().map_or("-".into(), |v| format!("{v:.2}"));
    for (i, line) in report["lines"].as_array().into_iter().flatten().enumerate() {
        eprintln!(
            "line {i}: {} takes; first sound {} s, all {} s, {} s for a second of speech; start {} ms, {} ms a token, \
             decoder {} ms",
            line["runs"],
            number(&line["first_audio_s"]),
            number(&line["total_s"]),
            number(&line["rtf"]),
            number(&line["prefill_ms"]),
            number(&line["decode_ms_per_token"]),
            number(&line["vits_ms"]),
        );
    }
    eprintln!(
        "peak memory {} MB, card samples after load {} MB",
        number(&report["peak_rss_mb"]),
        number(&report["peak_card_mb"])
    );
    result
}

fn clip_summary(report: &ClipReport, original: Option<u32>) -> String {
    let mut summary = format!(
        "{} Hz, {:.3} s, RMS {:.1} dBFS, peak {:.1} dBFS\n  \
         Quiet / loud tenths {:.1} / {:.1} dBFS, {} samples near full scale, {} flat peaks",
        report.sample_rate,
        report.seconds,
        report.rms_dbfs,
        report.peak_dbfs,
        report.quiet_dbfs,
        report.loud_dbfs,
        report.near_full_scale,
        report.flat_peaks
    );
    if let (Some(rate), Some(power)) = (original, report.above_original_db) {
        let edge = f64::from(rate) / 2.0;
        summary.push_str(&format!(
            "\n  Power above {edge} Hz (clip 1 limit) {power:.1} dB relative to total"
        ));
    }
    for note in &report.advice {
        summary.push_str("\n  ");
        summary.push_str(note);
    }
    summary
}

/// A separate, read-only mode. Keep the paths as OS strings and never echo them, even on error.
fn check_clips(paths: std::env::ArgsOs) -> Result<(), String> {
    use std::io::Write;
    if paths.len() == 0 {
        return Err(USAGE.into());
    }
    let mut out = std::io::stdout().lock();
    let mut original = None;
    let mut failed = false;
    for (i, path) in paths.enumerate() {
        if path.as_encoded_bytes().starts_with(b"--") {
            return Err("--check-clips takes only WAV files, without speech options".into());
        }
        let line = match ClipReport::read(Path::new(&path), original) {
            Ok(report) => {
                if i == 0 {
                    original = Some(report.sample_rate);
                }
                clip_summary(&report, original)
            }
            Err(error) => {
                failed = true;
                error.to_string()
            }
        };
        writeln!(out, "Clip {}  {line}", i + 1).map_err(|_| "cannot write the clip report")?;
    }
    if failed {
        return Err("Some clips could not be checked.".into());
    }
    Ok(())
}

fn main() -> ExitCode {
    let mut args = std::env::args_os();
    let result = if args.nth(1).is_some_and(|arg| arg == "--check-clips") {
        check_clips(args)
    } else {
        parse(std::env::args().skip(1)).and_then(run)
    };
    match result {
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
    fn the_wait_for_uninterrupted_sound_counts_only_earlier_samples() {
        let mut d = Delivery::default();
        let at = Duration::from_millis;
        d.add(at(40), 0, 32000);
        d.add(at(100), 3200, 32000);
        d.add(at(180), 3200, 32000);
        assert_eq!(d.buffer, 0.0);
        d.add(at(350), 3200, 32000); // 50 ms late
        d.add(at(420), 3200, 32000); // catches up a little
        d.add(at(550), 0, 32000);
        assert!((d.buffer - 0.05).abs() < 1e-9);
        d.add(at(600), 3200, 32000);
        assert_eq!(d.samples, 16000);
        assert!((d.buffer - 0.1).abs() < 1e-9);
        let take = Take::of(
            &Synthesis {
                first_audio: at(100),
                ..Synthesis::default()
            },
            &d,
        );
        let report = totals(&[take]);
        assert!((report["continuous_start_s"]["p95"].as_f64().unwrap() - 0.2).abs() < 1e-9);
    }

    #[test]
    fn decoder_trials_are_separate_from_the_gpt_cache() {
        let read = |options: &str| {
            parse(
                ["--model", "model", "line"]
                    .into_iter()
                    .chain(options.split_whitespace())
                    .map(String::from),
            )
        };
        for options in ["", "--cache fixed", "--fp16", "--int8", "--pick"] {
            let a = read(options).unwrap();
            assert!(!a.opts.padded_decoder && !a.early);
        }
        let a = read("--cache growing --pad-decoder").unwrap();
        assert_eq!(a.opts.fixed_cache, Some(false));
        assert!(a.opts.padded_decoder && !a.early);
        for options in ["--early", "--stream-chunks"] {
            let a = read(options).unwrap();
            assert!(a.early && !a.opts.padded_decoder);
        }
        let a = read("--pad-decoder --early").unwrap();
        assert!(a.early && a.opts.padded_decoder);
        assert!(read("--int8 --fp16").is_err());
        for option in [
            "--speed NaN",
            "--interval NaN",
            "--top-p inf",
            "--temperature -inf",
            "--temperature 0",
            "--interval 6",
            "--top-p 1.01",
            "--for 18446744073709551615",
        ] {
            assert!(read(option).is_err(), "{option}");
        }
        assert!(read("--interval 0 --top-p 1 --temperature 0.8 --for 30").is_ok());
    }

    #[test]
    fn measured_handoffs_and_blends_are_independent_of_the_saved_take() {
        let sentence = |frames, blend: std::ops::Range<usize>| kafka_sovits::Fragment {
            audio: vec![0.0; frames],
            blends: vec![blend],
            ..Default::default()
        };
        let kept = Synthesis {
            sample_rate: 32000,
            audio: vec![0.0; 96000],
            fragments: vec![sentence(64000, 26880..32000), sentence(32000, 8000..13120)],
            ..Default::default()
        };
        let delivery = Delivery {
            handoffs: 1,
            ..Default::default()
        };
        let take = Take::of(&kept, &delivery);
        let line = line_report("example", &kept, &[], &[take]);
        assert_eq!(line["joins_s"], json!([]));
        assert_eq!(line["blends_s"], json!([[0.84, 1.0], [2.25, 2.41]]));
        assert_eq!(line["handoffs_per_run"], json!([1]));
        assert_eq!(line["early_pieces_per_run"], json!([2]));
    }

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
    fn the_middle_and_the_slow_end() {
        assert_eq!(at_part(vec![3.0, 1.0, 2.0], 0.5), Some(2.0));
        assert_eq!(at_part(vec![4.0, 1.0], 0.5), Some(2.5));
        assert_eq!(at_part((0..=100).map(f64::from).rev().collect(), 0.95), Some(95.0));
        assert_eq!(at_part(vec![7.0], 0.95), Some(7.0));
        assert_eq!(at_part(vec![], 0.5), None);
        assert_eq!(totals(&[])["cost_per_second_overall"], Value::Null);
    }
}

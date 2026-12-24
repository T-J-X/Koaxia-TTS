//! GPT-SoVITS (`kafka_sovits`) as the voice of the server's voice worker (`--voice-worker`,
//! `kafka_app_core::server::voice_worker`): the one place that knows both the server and the engine.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use kafka_app_core::server::cli::Options;
use kafka_app_core::server::frames::SAMPLE_RATE;
use kafka_app_core::server::phrase_cache::content_of;
use kafka_app_core::server::tuning::Tuning;
use kafka_app_core::server::voice_worker::{SayError, Spoken, Voice};
use kafka_lux::Card;
use kafka_lux::dsp::resample;
use kafka_sovits::config::VOICE_FILE;
use kafka_sovits::text::FILES;
use kafka_sovits::{Device, EngineOptions, Error, Provider, SovitsEngine, Stop, Way, pick};

/// Goes up when a change to the engine changes what a voice sounds like: lines said before are then made anew.
const SOUND: u32 = 1;

struct Sovits {
    engine: SovitsEngine,
    device: Device,
    device_reason: Option<String>,
    way: Way,
    seed: Option<u64>,
    /// What is in the files its sound comes from.
    content: String,
    card_refused: bool,
    /// Seconds of work for a second of the test line it was picked by.
    cost: f64,
}

/// Loads the voice in the `--checkpoint` folder on the first device that says a test line right: a graphics card
/// through DirectML, else the processor. `--device cpu` asks for the processor.
pub fn load(options: &Options) -> Result<Box<dyn Voice>, String> {
    // A test build hums for the server's tests, whose voice folders hold no model (one says so: `hums`, own_voice.rs).
    #[cfg(feature = "test-hooks")]
    if !options
        .get("--checkpoint")
        .map(Path::new)
        .is_some_and(|folder| folder.join("sovits-onnx.json").is_file() && !folder.join("hums").is_file())
    {
        return kafka_app_core::server::voice_worker::hum(options);
    }
    let folder = Path::new(options.get("--checkpoint").ok_or("the server named no voice folder")?);
    let words = |e: Error| e.to_string();
    let opts = EngineOptions {
        provider: match options.get("--device") {
            Some("cpu") => Provider::Cpu,
            _ => Provider::DirectMl, // also with Qwen's "cuda:0"
        },
        threads: threads(std::thread::available_parallelism().map_or(1, |n| n.get())),
        seed: options.number("--seed").or(EngineOptions::default().seed),
        runtime: Some(runtime(std::env::current_exe().ok().as_deref())?),
        ..EngineOptions::default()
    };
    let voice = kafka_sovits::Voice::read(&folder.join(VOICE_FILE)).map_err(words)?;
    let mut picked = pick(folder, &voice, &opts).map_err(words)?;
    // Enable mid-sentence overlap-add chunk streaming for live speech (cuts first sound to ~150-250 ms).
    picked.engine.settings.stream_chunk_tokens = Some(24);
    let refused: Vec<String> = picked
        .refused
        .iter()
        .map(|r| format!("{}: {}", r.way.name(), r.why))
        .collect();
    // Both precisions of a card mostly fail for one reason, which people read once.
    let mut whys: Vec<String> = picked
        .refused
        .iter()
        .filter(|r| r.way.device != Device::Cpu)
        .map(|r| format!("{}: {}", r.way.device.name(), r.why.trim_end()))
        .collect();
    whys.dedup();
    // Into the worker's console log, whatever was picked in the end.
    eprintln!(
        "GPT-SoVITS speaks on {} ({:.2} s of work for a second of speech); not taken: {refused:?}",
        picked.way.name(),
        picked.cost
    );
    let files: Vec<PathBuf> = files(picked.way, picked.engine.fixed_cache())
        .iter()
        .map(|f| folder.join(f))
        .collect();
    let content = content_of(&files).map_err(|e| format!("the voice's files cannot be read again: {e}"))?;
    let device_reason = (picked.way.device == Device::Cpu && !whys.is_empty()).then(|| whys.join("; "));
    Ok(Box::new(Sovits {
        way: picked.way,
        seed: opts.seed,
        content,
        device: picked.way.device,
        card_refused: device_reason.is_some() && worth_another_try(Card::fast().map(|card| card.memory_mb)),
        device_reason,
        cost: picked.cost,
        engine: picked.engine,
    }))
}

/// ONNX Runtime from the install folder, by its full path only: never one that PATH or a variable names.
fn runtime(exe: Option<&Path>) -> Result<PathBuf, String> {
    let name = if cfg!(windows) {
        "onnxruntime.dll"
    } else {
        "libonnxruntime.so"
    };
    exe.and_then(Path::parent)
        .map(|folder| folder.join(name))
        .filter(|lib| lib.is_file())
        .ok_or_else(|| format!("{name} is missing beside Koaxia TTS.exe"))
}

/// Half of the cores on a processor with two threads a core, and the game keeps the rest. Two are enough to stay ahead
/// of the speech on a slow one, and more than four gain little.
fn threads(logical: usize) -> usize {
    (logical / 4).clamp(2, 4)
}

/// Whether a card that failed, or was slower than the processor, may do better the next time, by its own memory: a game
/// had filled it. Graphics inside a processor has hardly any memory of its own, and is as slow with the game closed.
fn worth_another_try(card_mb: Option<u64>) -> bool {
    card_mb.is_some_and(|mb| mb >= 2000)
}

/// What a line's sound comes from: the graphs that run, the voice, and the front end's data.
fn files(way: Way, fixed_cache: bool) -> Vec<&'static str> {
    let gpt: &[&str] = match (way.fp16, fixed_cache, way.int8) {
        (true, ..) => &["t2s_start_fp16.onnx", "t2s_step_fp16.onnx"],
        (_, true, _) => &["t2s_start.onnx", "t2s_step.onnx"],
        (.., true) => &["t2s_int8.onnx"],
        _ => &["t2s.onnx"],
    };
    let decoder = if way.fp16 { "vits_fp16.onnx" } else { "vits.onnx" };
    [gpt, &[decoder, "sovits-onnx.json", VOICE_FILE], &FILES].concat()
}

impl Voice for Sovits {
    fn device(&self) -> String {
        self.device.name().into()
    }

    fn on_card(&self) -> bool {
        self.device != Device::Cpu
    }

    fn device_reason(&self) -> Option<String> {
        self.device_reason.clone()
    }

    fn card_refused(&self) -> bool {
        self.card_refused
    }

    fn speed(&self) -> Option<f64> {
        Some(1.0 / self.cost).filter(|speed| speed.is_finite() && *speed > 0.0)
    }

    fn identity(&self) -> String {
        format!(
            "sovits {SOUND} {:?} {:?} {:?} {}",
            self.way, self.seed, self.engine.settings, self.content
        )
    }

    fn tune(&mut self, tuning: Tuning) {
        self.engine.settings.speed = tuning.speed;
        self.engine.settings.fragment_interval = tuning.pause;
    }

    fn say(&mut self, text: &str, over: &Arc<AtomicBool>, sound: &mut dyn FnMut(&[f32])) -> Result<Spoken, SayError> {
        let rate = self.engine.config().sample_rate;
        let mut spoken = Spoken::Whole;
        let said = self
            .engine
            .say_streaming(text, &Stop::watching(over.clone()), &mut |fragment| {
                if fragment.cut {
                    spoken = Spoken::Cut;
                }
                sound(&resample(&fragment.audio, rate, SAMPLE_RATE));
            });
        ended(said.map(|_| spoken))
    }
}

/// How the line ended, in the worker's words.
fn ended(said: kafka_sovits::Result<Spoken>) -> Result<Spoken, SayError> {
    match said {
        Err(Error::NothingToSay) => Ok(Spoken::Whole),
        Err(Error::Stopped) => Err(SayError::Stopped),
        Err(e @ Error::CardLost(_)) => Err(SayError::CardLost(e.to_string())),
        Err(e) => Err(SayError::Failed(e.to_string())),
        Ok(spoken) => Ok(spoken),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_ends_in_the_workers_words() {
        assert!(matches!(ended(Ok(Spoken::Cut)), Ok(Spoken::Cut)));
        assert!(matches!(ended(Err(Error::NothingToSay)), Ok(Spoken::Whole)));
        assert!(matches!(ended(Err(Error::Stopped)), Err(SayError::Stopped)));
        let Err(SayError::CardLost(why)) = ended(Err(Error::CardLost("887A0005".into()))) else {
            panic!("the next line would fail as well")
        };
        assert!(why.contains("887A0005"));
        assert!(matches!(
            ended(Err(Error::Runtime("no memory".into()))),
            Err(SayError::Failed(_))
        ));
    }

    #[test]
    fn onnx_runtime_comes_from_beside_the_exe_and_from_nowhere_else() {
        let dir = std::env::temp_dir().join(format!("koaxia-runtime-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Koaxia TTS.exe");
        assert!(runtime(Some(&exe)).unwrap_err().contains("missing"));
        assert!(runtime(None).is_err());
        let name = if cfg!(windows) {
            "onnxruntime.dll"
        } else {
            "libonnxruntime.so"
        };
        std::fs::write(dir.join(name), b"").unwrap();
        assert_eq!(runtime(Some(&exe)).unwrap(), dir.join(name));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_card_that_a_game_had_filled_is_tried_again_and_no_graphics_inside_the_processor() {
        assert!(worth_another_try(Some(8018)) && worth_another_try(Some(2002)));
        assert!(!worth_another_try(Some(128)) && !worth_another_try(None));
    }

    #[test]
    fn the_game_keeps_most_of_the_processor() {
        assert_eq!([1, 4, 8, 12, 16, 32].map(threads), [2, 2, 2, 3, 4, 4]);
    }

    #[test]
    fn another_model_file_is_another_voice() {
        let way = |device, fp16, int8| Way { device, fp16, int8 };
        let gpt = |way, fixed| files(way, fixed)[0];
        assert_eq!(gpt(way(Device::DirectMl, true, false), true), "t2s_start_fp16.onnx");
        assert_eq!(gpt(way(Device::DirectMl, false, false), true), "t2s_start.onnx");
        assert_eq!(gpt(way(Device::Cpu, false, true), false), "t2s_int8.onnx");
        assert_eq!(gpt(way(Device::Cpu, false, false), false), "t2s.onnx");
        assert!(files(way(Device::DirectMl, true, false), true).contains(&"vits_fp16.onnx"));
        assert!(files(way(Device::Cpu, false, true), false).contains(&VOICE_FILE));
    }
}

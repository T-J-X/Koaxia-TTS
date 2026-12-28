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
use kafka_lux::dsp::Resampler;
use kafka_sovits::config::VOICE_FILE;
use kafka_sovits::text::FILES;
use kafka_sovits::{Device, EngineOptions, Error, Provider, SovitsEngine, Stop, Way, pick};

/// Goes up when a change to the engine changes what a voice sounds like: lines said before are then made anew.
const SOUND: u32 = 1;
/// The most seconds of work for a second of speech with which a long sentence is heard while the rest of it is made. A
/// piece is made together with the tokens before it, which costs up to three times as much: a slower card would have it
/// ready no sooner than the whole sentence.
const EARLY_UNDER: f64 = 0.3;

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
    picked.engine.early = early(picked.way.device, picked.cost);
    if let Err(e) = picked.engine.warm_decoder() {
        // It is tried again when a line needs it, and what is wrong then is that line's answer.
        eprintln!("GPT-SoVITS: the decoder is not ready for long sentences yet ({e})");
    }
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
        "GPT-SoVITS speaks on {} ({:.2} s of work for a second of speech{}); not taken: {refused:?}",
        picked.way.name(),
        picked.cost,
        if picked.engine.early {
            ", long sentences are heard while they are made"
        } else {
            ""
        }
    );
    let files: Vec<PathBuf> = files(
        picked.way,
        picked.engine.fixed_cache(),
        picked.engine.config().decoder(),
    )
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

/// Whether a long sentence is heard while the rest of it is made: on a card that is far ahead of the speech. Once its
/// first piece plays, the rest has to come faster than it is heard, and the processor has a game to run.
fn early(device: Device, cost: f64) -> bool {
    device != Device::Cpu && cost < EARLY_UNDER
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

/// What a line's sound comes from: the graphs that run (`decoder`: the names of its own), the voice, and the front end's
/// data.
fn files(way: Way, fixed_cache: bool, decoder: &[&str]) -> Vec<String> {
    let gpt: &[&str] = match (way.fp16, fixed_cache, way.int8) {
        (true, ..) => &["t2s_start_fp16.onnx", "t2s_step_fp16.onnx"],
        (_, true, _) => &["t2s_start.onnx", "t2s_step.onnx"],
        (.., true) => &["t2s_int8.onnx"],
        _ => &["t2s.onnx"],
    };
    let end = if way.fp16 { "_fp16.onnx" } else { ".onnx" };
    let decoder = decoder.iter().map(|graph| format!("{graph}{end}"));
    let others = gpt.iter().chain(&["sovits-onnx.json", VOICE_FILE]).chain(&FILES);
    decoder.chain(others.map(|file| file.to_string())).collect()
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
        // A sentence that is heard while it is made is another take: never played for the one made whole.
        format!(
            "sovits {SOUND} {:?} {:?} {:?} {}{}",
            self.way,
            self.seed,
            self.engine.settings,
            self.content,
            if self.engine.early { " early" } else { "" }
        )
    }

    fn tune(&mut self, tuning: Tuning) {
        self.engine.settings.speed = tuning.speed;
        self.engine.settings.fragment_interval = tuning.pause;
    }

    fn say(&mut self, text: &str, over: &Arc<AtomicBool>, sound: &mut dyn FnMut(&[f32])) -> Result<Spoken, SayError> {
        // A sentence that comes in pieces is resampled as one sound: each piece alone would be wrong at its ends.
        let mut resampler = Resampler::new(self.engine.config().sample_rate, SAMPLE_RATE);
        let mut spoken = Spoken::Whole;
        let said = self
            .engine
            .say_streaming(text, &Stop::watching(over.clone()), &mut |fragment| {
                if fragment.cut {
                    spoken = Spoken::Cut;
                }
                sound(&resampler.next(&fragment.audio, !fragment.more));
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
    fn only_a_fast_card_is_heard_before_a_sentence_is_whole() {
        assert!(early(Device::DirectMl, 0.13) && early(Device::Cuda, 0.29));
        assert!(!early(Device::DirectMl, 0.3) && !early(Device::DirectMlSoftware, 4.0));
        assert!(!early(Device::Cpu, 0.1), "the game needs it");
    }

    #[test]
    fn the_game_keeps_most_of_the_processor() {
        assert_eq!([1, 4, 8, 12, 16, 32].map(threads), [2, 2, 2, 3, 4, 4]);
    }

    #[test]
    fn another_model_file_is_another_voice() {
        let way = |device, fp16, int8| Way { device, fp16, int8 };
        let has = |way, fixed, decoder: &[&str], names: &[&str]| {
            let files = files(way, fixed, decoder);
            files.len() == names.len() + 2 + FILES.len()
                && names.iter().all(|name| files.iter().any(|file| file == name))
                && files.iter().any(|file| file == VOICE_FILE)
        };
        let two = ["vits_latent", "vits_sound"];
        let graphs = [
            "t2s_start_fp16.onnx",
            "t2s_step_fp16.onnx",
            "vits_latent_fp16.onnx",
            "vits_sound_fp16.onnx",
        ];
        assert!(has(way(Device::DirectMl, true, false), true, &two, &graphs));
        let graphs = ["t2s_start.onnx", "t2s_step.onnx", "vits_latent.onnx", "vits_sound.onnx"];
        assert!(has(way(Device::DirectMl, false, false), true, &two, &graphs));
        let cpu = |int8| way(Device::Cpu, false, int8);
        assert!(has(
            cpu(false),
            false,
            &two,
            &["t2s.onnx", "vits_latent.onnx", "vits_sound.onnx"]
        ));
        // The decoder has no int8 version; and a folder of the format before has it in one graph.
        assert!(has(cpu(true), false, &["vits"], &["t2s_int8.onnx", "vits.onnx"]));
    }
}

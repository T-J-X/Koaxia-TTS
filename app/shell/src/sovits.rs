//! GPT-SoVITS (`kafka_sovits`) as the voice of the server's voice worker (`--voice-worker`,
//! `kafka_app_core::server::voice_worker`): the one place that knows both the server and the engine.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use kafka_app_core::launch::SpeedTrial;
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
    let trial = speed_trial();
    let opts = EngineOptions {
        padded_decoder: trial.padding,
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
    // The picker limits padding to DirectML. Keep just the session the test line needed in graphics memory.
    picked.engine.early = trial.chunks && picked.way.device != Device::Cpu;
    if trial != SpeedTrial::default() {
        eprintln!(
            "GPT-SoVITS: requested {trial:?}, active {:?}",
            active_trial(&picked.engine)
        );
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
        "GPT-SoVITS speaks on {} ({:.2} s of work for a second of speech); not taken: {refused:?}",
        picked.way.name(),
        picked.cost
    );
    let files = files(
        folder,
        picked.way,
        picked.engine.fixed_cache(),
        picked.engine.config().decoder_files(picked.way.fp16),
    );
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

/// What the player's `SpeedTrial` says (`kafka_app_core::launch::speed_trial`). Nothing, where there is no registry.
#[cfg(windows)]
fn speed_trial() -> SpeedTrial {
    kafka_app_core::win::settings::speed_trial()
}

#[cfg(not(windows))]
fn speed_trial() -> SpeedTrial {
    SpeedTrial::default()
}

/// Old single-graph models always decode whole sentences, even when a trial was requested.
fn active_trial(engine: &SovitsEngine) -> SpeedTrial {
    SpeedTrial {
        padding: engine.padded_decoder(),
        chunks: engine.early_enabled(),
    }
}

/// A voice's identity with the trial it speaks with. A line said with a trial on is another take: it is never played
/// for the same line without it, nor the other way round. Without one the identity is what it was before there were
/// trials, so nobody's saved lines are made anew.
fn with_trial(identity: String, trial: SpeedTrial) -> String {
    if trial == SpeedTrial::default() {
        return identity;
    }
    format!("{identity} {trial:?}")
}

/// ONNX Runtime from the install folder, by its full path only: never one that PATH or a variable names.
pub(super) fn runtime(exe: Option<&Path>) -> Result<PathBuf, String> {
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
fn files(folder: &Path, way: Way, fixed_cache: bool, decoder: Vec<String>) -> Vec<PathBuf> {
    let gpt: &[&str] = match (way.fp16, fixed_cache, way.int8) {
        (true, ..) => &["t2s_start_fp16.onnx", "t2s_step_fp16.onnx"],
        (_, true, _) => &["t2s_start.onnx", "t2s_step.onnx"],
        (.., true) => &["t2s_int8.onnx"],
        _ => &["t2s.onnx"],
    };
    gpt.iter()
        .map(|f| folder.join(f))
        .chain(decoder.iter().map(|f| folder.join(f)))
        .chain(
            ["sovits-onnx.json", VOICE_FILE]
                .iter()
                .chain(&FILES)
                .map(|f| folder.join(f)),
        )
        .collect()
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
        let identity = format!(
            "sovits {SOUND} {:?} {:?} {:?} {}",
            self.way, self.seed, self.engine.settings, self.content
        );
        with_trial(identity, active_trial(&self.engine))
    }

    fn tune(&mut self, tuning: Tuning) {
        self.engine.settings.speed = tuning.speed;
        self.engine.settings.fragment_interval = tuning.pause;
    }

    fn say(
        &mut self,
        text: &str,
        playback: f64,
        over: &Arc<AtomicBool>,
        sound: &mut dyn FnMut(&[f32]),
    ) -> Result<Spoken, SayError> {
        // A sentence that comes in pieces is resampled as one sound: each piece alone would be wrong at its ends.
        let mut resampler = Resampler::new(self.engine.config().sample_rate, SAMPLE_RATE);
        let mut spoken = Spoken::Whole;
        let said = self
            .engine
            .say_streaming_at(text, playback, &Stop::watching(over.clone()), &mut |fragment| {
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

    #[cfg(not(windows))]
    #[test]
    fn no_registry_means_no_speed_trial() {
        assert_eq!(speed_trial(), SpeedTrial::default());
    }

    #[test]
    fn lines_said_before_are_kept_unless_a_trial_is_on() {
        let before = "sovits 1 Way { .. } Some(1234) Settings { .. } 0123abcd".to_string();
        assert_eq!(with_trial(before.clone(), SpeedTrial::default()), before);
        let padded = SpeedTrial {
            padding: true,
            chunks: false,
        };
        let pieces = SpeedTrial {
            padding: false,
            chunks: true,
        };
        let (a, b) = (with_trial(before.clone(), padded), with_trial(before.clone(), pieces));
        assert!(a != before && b != before && a != b && a.starts_with(&before));
    }

    #[test]
    fn the_game_keeps_most_of_the_processor() {
        assert_eq!([1, 4, 8, 12, 16, 32].map(threads), [2, 2, 2, 3, 4, 4]);
    }

    #[test]
    fn another_model_file_is_another_voice() {
        let way = |device, fp16, int8| Way { device, fp16, int8 };
        let folder = Path::new("model");
        let gpt = |way, fixed| files(folder, way, fixed, vec![])[0].clone();
        assert_eq!(
            gpt(way(Device::DirectMl, true, false), true),
            folder.join("t2s_start_fp16.onnx")
        );
        assert_eq!(
            gpt(way(Device::DirectMl, false, false), true),
            folder.join("t2s_start.onnx")
        );
        assert_eq!(gpt(way(Device::Cpu, false, true), false), folder.join("t2s_int8.onnx"));
        assert_eq!(gpt(way(Device::Cpu, false, false), false), folder.join("t2s.onnx"));
        for graphs in [vec!["vits.onnx"], vec!["vits_latent.onnx", "vits_sound.onnx"]] {
            let paths = files(
                folder,
                way(Device::Cpu, false, true),
                false,
                graphs.iter().map(|s| s.to_string()).collect(),
            );
            assert_eq!(paths.len(), 1 + graphs.len() + 2 + FILES.len());
            for name in graphs.into_iter().chain(["sovits-onnx.json", VOICE_FILE]).chain(FILES) {
                assert!(paths.contains(&folder.join(name)), "{name}");
            }
        }
    }
}

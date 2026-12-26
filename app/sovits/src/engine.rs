//! The engine: a line of text to 32 kHz speech, as upstream's `api_v2.py` makes it for English.
//!
//! The line is cut into fragments at its full stops; each goes through the English front end (phonemes), the
//! GPT (semantic tokens) and the SoVITS decoder (samples), and can be played while the next is made. The
//! voice comes from `voice.json`, so what encodes a clip is never loaded.

use std::path::Path;
use std::time::{Duration, Instant};

use kafka_lux::engine::{candidates, output, runtime, session};
use ort::session::Session;
use ort::session::SessionOutputs;

use crate::config::{SovitsConfig, VOICE_FILE};
use crate::decoder::{Decoder, Early, NEXT, ROOMS, Sentence};
use crate::gpt::{Generated, Gpt, token_limit};
use crate::sampler::Sampling;
use crate::text::{FrontEnd, Phones, Split, fragments, with_stop};
use crate::voice::Voice;
use crate::{Device, EngineOptions, Error, Result, Stop};

/// A sentence of more phonemes than this, some 3.5 s of speech, is worth hearing before it is whole
/// ([`SovitsEngine::early`]).
const LONG: usize = 32;
/// How much of a line's sound has to be there already for every phoneme of its next sentence, in seconds, so that
/// nobody waits for that to be made whole: what a slow card takes for a phoneme.
const COVER: f64 = 0.03;
/// A piece is handed over once there is so much more sound than the next one takes to make.
const MARGIN: f64 = 1.5;

/// How a line is said. The defaults are the recipe's (`docs/SOVITS_V2PRO.md`): top_k 15, top_p 0.85,
/// temperature 0.85, repetition penalty 1.35, speed 0.95, split at full stops ("cut4"), 0.3 s after each
/// fragment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    pub sampling: Sampling,
    /// Upstream's `speed_factor`: the decoder stretches the line's frames by 1 / speed. 0.5 to 2.
    pub speed: f32,
    pub split: Split,
    /// Seconds of silence after each fragment (`fragment_interval`).
    pub fragment_interval: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            sampling: Sampling {
                top_k: 15,
                top_p: 0.85,
                temperature: 0.85,
                repetition_penalty: 1.35,
            },
            speed: 0.95,
            split: Split::Periods,
            fragment_interval: 0.3,
        }
    }
}

/// One fragment as it is made: its audio (with the pause after it) and what it took.
#[derive(Debug, Clone, Default)]
pub struct Fragment {
    pub audio: Vec<f32>,
    /// More of this sentence's sound follows. This piece has only `audio` filled in. The last piece, which
    /// has the pause, says whether the sentence was `cut`.
    pub more: bool,
    /// Overlaps where the decoder blended successive predictions, in sample offsets
    /// from the start of this sentence. A handoff to the player can be elsewhere.
    pub blends: Vec<std::ops::Range<usize>>,
    pub phones: Phones,
    pub tokens: Vec<i64>,
    /// The voice did not end it: it stops at the most tokens it may take.
    pub cut: bool,
    pub text_time: Duration,
    pub prefill_time: Duration,
    /// Every token after the first, one each.
    pub step_times: Vec<Duration>,
    pub vits_time: Duration,
}

/// One spoken line.
#[derive(Debug, Clone, Default)]
pub struct Synthesis {
    /// Mono at the model's rate (32 kHz), -1..1, the fragments with their pauses.
    pub audio: Vec<f32>,
    pub sample_rate: u32,
    pub fragments: Vec<Fragment>,
    /// From the call to the first audio handed over: when playback could start.
    pub first_audio: Duration,
    pub elapsed: Duration,
}

impl Synthesis {
    pub fn seconds(&self) -> f64 {
        self.audio.len() as f64 / self.sample_rate.max(1) as f64
    }

    /// Seconds of speech per second of work; 1 / real-time factor.
    pub fn speed(&self) -> f64 {
        self.seconds() / self.elapsed.as_secs_f64().max(1e-6)
    }

    /// Seconds of work for a second of speech.
    pub fn cost(&self) -> f64 {
        self.elapsed.as_secs_f64() / self.seconds()
    }

    pub fn tokens(&self) -> usize {
        self.fragments.iter().map(|f| f.tokens.len()).sum()
    }

    pub fn sum(&self, f: impl Fn(&Fragment) -> Duration) -> Duration {
        self.fragments.iter().map(f).sum()
    }
}

/// What [`SovitsEngine::warm_up`] says.
const WARM_UP: &str = "Keep your voice down.";

pub struct SovitsEngine {
    gpt: Gpt,
    decoder: Decoder,
    cfg: SovitsConfig,
    front: FrontEnd,
    voice: Voice,
    /// The phonemes of the voice's transcript, which every line follows.
    transcript_ids: Vec<i64>,
    device: Device,
    pub settings: Settings,
    /// Whether a long sentence that a listener waits for is heard while it is still being made (`crate::decoder`), where
    /// the folder's format allows it. It is another take, with the same tokens but only partial context and
    /// noise drawn frame by frame. Off unless whoever holds the engine switches it on.
    pub early: bool,
    seed: Option<u64>,
    lines: u64,
}

/// The named graphs of a folder on the first device the provider choice allows that can load them. Nothing is run:
/// a device that loads the graphs and then fails on a line stays chosen (`docs/R6_SOVITS_ONNX.md`, stage 2). With
/// `int8`, a graph that has an int8 version (`<name>_int8.onnx`) is loaded from it.
pub(crate) fn open(model_dir: &Path, graphs: &[&str], opts: &EngineOptions) -> Result<(Vec<Session>, Device)> {
    let env = runtime(opts.runtime.as_deref())?;
    let file = |name: &str| {
        let small = model_dir.join(format!("{name}_int8.onnx"));
        if opts.int8 && small.is_file() {
            small
        } else {
            model_dir.join(format!("{name}.onnx"))
        }
    };
    on_a_device(opts, |device| {
        graphs
            .iter()
            .map(|g| session(&env, &file(g), device, opts.threads))
            .collect()
    })
}

/// What `load` makes on the first device the provider choice allows that can.
fn on_a_device<T>(opts: &EngineOptions, mut load: impl FnMut(Device) -> Result<T>) -> Result<(T, Device)> {
    let mut last_err = None;
    for &device in candidates(opts.provider) {
        match load(device) {
            Ok(made) => return Ok((made, device)),
            Err(e @ Error::Format(_)) => return Err(e),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| Error::Runtime("no execution provider".into())))
}

pub(crate) fn f32_out(outputs: &SessionOutputs<'_>, name: &str) -> Result<(Vec<i64>, Vec<f32>)> {
    let (shape, data) = output(outputs, name)?;
    Ok((shape.to_vec(), data.to_vec()))
}

/// Whether a sentence of `phones` phonemes is worth hearing before it is whole, with `before` seconds of its line's sound
/// to hear meanwhile. It goes by the text and not by the clock: a line is the same take whenever it is said.
fn in_pieces(phones: usize, before: f64) -> bool {
    let most = ROOMS[ROOMS.len() - 1].1;
    phones > LONG && phones <= most && before < COVER * phones as f64
}

/// At WoW's fastest rate, one second's audio lasts only 400 ms. Keep at least the
/// ordinary margin even at slower rates, where the stretcher can wait for a window.
fn covers_next(samples: usize, rate: u32, playback: f64, next: f64) -> bool {
    samples as f64 / f64::from(rate) > MARGIN * next * playback.max(1.0)
}

impl SovitsEngine {
    /// Loads an exported folder with the voice in its `voice.json`.
    pub fn load(model_dir: &Path, opts: &EngineOptions) -> Result<Self> {
        Self::load_with_voice(model_dir, Voice::read(&model_dir.join(VOICE_FILE))?, opts)
    }

    /// Loads an exported folder with another voice: a voice file read elsewhere, or [`Voice::encode`]'s.
    pub fn load_with_voice(model_dir: &Path, voice: Voice, opts: &EngineOptions) -> Result<Self> {
        let cfg = SovitsConfig::load(model_dir)?;
        // The decoder has no int8 version and stays as it is: the GPT without one is an error.
        if opts.int8 && !model_dir.join("t2s_int8.onnx").is_file() {
            return Err(Error::Format(format!(
                "{} has no t2s_int8.onnx: export the model again with --int8",
                crate::name_of(model_dir)
            )));
        }
        voice.check(&cfg)?;
        let front = FrontEnd::load(model_dir)?;
        let transcript = front.phones(&with_stop(voice.transcript.trim()));
        if !transcript.has_sound() {
            return Err(Error::Format("the voice's transcript has no English word in it".into()));
        }
        let transcript_ids = transcript.ids;
        let env = runtime(opts.runtime.as_deref())?;
        let given = [voice.prompt.len(), transcript_ids.len()];
        let ((gpt, decoder), device) = on_a_device(opts, |device| {
            Ok((
                Gpt::load(model_dir, &env, device, opts, &cfg, given)?,
                Decoder::load(model_dir, &env, device, opts, &cfg)?,
            ))
        })?;
        Ok(SovitsEngine {
            gpt,
            decoder,
            cfg,
            front,
            voice,
            transcript_ids,
            device,
            settings: Settings::default(),
            early: false,
            seed: opts.seed,
            lines: 0,
        })
    }

    pub fn device(&self) -> Device {
        self.device
    }

    /// Whether the GPT's caches have a fixed length ([`crate::gpt`]).
    pub fn fixed_cache(&self) -> bool {
        self.gpt.is_fixed()
    }

    /// Whether the decoder uses masked padding. Always false for a format 2 voice.
    pub fn padded_decoder(&self) -> bool {
        self.decoder.padded()
    }

    /// Whether a long sentence may be handed over in pieces. A format 2 voice always speaks whole sentences.
    pub fn early_enabled(&self) -> bool {
        self.early && self.decoder.can_be_early()
    }

    /// What the GPT took of a line that was stopped: its first call, and each token after it.
    pub fn unfinished(&self) -> (Duration, &[Duration]) {
        (self.gpt.pace.0, &self.gpt.pace.1)
    }

    pub fn config(&self) -> &SovitsConfig {
        &self.cfg
    }

    pub fn voice(&self) -> &Voice {
        &self.voice
    }

    pub fn transcript_ids(&self) -> &[i64] {
        &self.transcript_ids
    }

    pub fn front_end(&self) -> &FrontEnd {
        &self.front
    }

    /// One line of text to audio.
    pub fn say(&mut self, text: &str) -> Result<Synthesis> {
        self.say_streaming(text, &Stop::new(), &mut |_| {})
    }

    /// [`SovitsEngine::say`], handing each fragment to `each` as soon as it is made, so playback can start
    /// after the first. A stop ([`Error::Stopped`]) is checked between tokens and decoder calls.
    /// A line without a word is [`Error::NothingToSay`].
    ///
    /// With [`SovitsEngine::padded_decoder`] each window goes out as soon as its sound is ready. With
    /// [`SovitsEngine::early`] a long sentence may start playing even before its last tokens are known.
    /// In either case [`Fragment::more`] marks a piece that is followed by more of this sentence.
    pub fn say_streaming(&mut self, text: &str, stop: &Stop, each: &mut dyn FnMut(&Fragment)) -> Result<Synthesis> {
        self.say_streaming_at(text, 1.0, stop, each)
    }

    /// Like [`Self::say_streaming`], with a consumer that will play the audio at `playback`
    /// times its ordinary pace. It affects when the first piece is handed over. Which sentences
    /// get made in pieces, the tokens and the audio are independent of the playback clock.
    pub fn say_streaming_at(
        &mut self,
        text: &str,
        playback: f64,
        stop: &Stop,
        each: &mut dyn FnMut(&Fragment),
    ) -> Result<Synthesis> {
        let t0 = Instant::now();
        let seed = self.line_seed();
        let rate = self.cfg.sample_rate;
        let pause = (self.settings.fragment_interval.clamp(0.0, 5.0) * rate as f32) as usize;
        let early = self.early_enabled();
        let mut out = Synthesis {
            sample_rate: rate,
            ..Synthesis::default()
        };
        let mut heard = false;
        for (i, piece) in fragments(text, self.settings.split).iter().enumerate() {
            let t = Instant::now();
            let phones = self.front.phones(piece);
            let text_time = t.elapsed();
            if !phones.has_sound() {
                continue;
            }
            let seed = seed.wrapping_add(i as u64);
            // What of the sentence went out before its last piece: nothing, unless it is said in pieces.
            let mut gone = Vec::new();
            let partial = early && in_pieces(phones.ids.len(), out.seconds());
            let mut sending = Duration::ZERO;
            let mut emit = |piece: Vec<f32>| {
                let t = Instant::now();
                if !std::mem::replace(&mut heard, true) {
                    out.first_audio = t0.elapsed();
                }
                gone.extend_from_slice(&piece);
                each(&Fragment {
                    audio: piece,
                    more: true,
                    ..Fragment::default()
                });
                sending += t.elapsed();
            };
            let mut blends = Vec::new();
            let (made, mut last, vits_time) = if partial {
                self.say_in_pieces(&phones.ids, seed, playback, stop, &mut blends, &mut emit)?
            } else {
                let made = self.generate(&phones.ids, seed, stop)?;
                stop.check()?;
                let t = Instant::now();
                let (said, decoder) = self.sentence(&phones.ids, seed);
                let audio = decoder.whole(&said, &made.tokens, stop, Some(&mut emit))?;
                (made, audio, t.elapsed().saturating_sub(sending))
            };
            stop.check()?;
            last.resize(last.len() + pause, 0.0);
            let mut fragment = Fragment {
                audio: last,
                more: false,
                blends,
                phones,
                tokens: made.tokens,
                cut: made.cut,
                text_time,
                prefill_time: made.prefill,
                step_times: made.steps,
                vits_time,
            };
            if !std::mem::replace(&mut heard, true) {
                out.first_audio = t0.elapsed();
            }
            each(&fragment);
            // What is kept of the fragment is all of its sound, however it went out.
            if !gone.is_empty() {
                gone.append(&mut fragment.audio);
                fragment.audio = gone;
            }
            out.audio.extend_from_slice(&fragment.audio);
            out.fragments.push(fragment);
        }
        if out.fragments.is_empty() {
            return Err(Error::NothingToSay);
        }
        out.elapsed = t0.elapsed();
        Ok(out)
    }

    /// One sentence that is heard while its tokens are still being made: `early` gets its sound piece by piece, the
    /// first as soon as it lasts longer than the next one takes to make. Gives the tokens, the sentence's last piece, and
    /// the decoder's time for all of them. A sentence that ends before its first piece is made whole.
    fn say_in_pieces(
        &mut self,
        line_ids: &[i64],
        seed: u64,
        playback: f64,
        stop: &Stop,
        blends: &mut Vec<std::ops::Range<usize>>,
        early: &mut dyn FnMut(Vec<f32>),
    ) -> Result<(Generated, Vec<f32>, Duration)> {
        let phones = [&self.transcript_ids[..], line_ids].concat();
        let said = Sentence {
            cfg: &self.cfg,
            ge: &self.voice.ge,
            phones: line_ids,
            speed: self.settings.speed,
            seed,
        };
        let decoder = &mut self.decoder;
        let mut pieces = Early::new(said);
        let (began, mut decoding) = (Instant::now(), Duration::ZERO);
        // The first token of all, which a line that is cut loses at its end; and sound that waits for more of it.
        let (mut first, mut held, mut playing) = (0, Vec::new(), false);
        let mut made = self.gpt.generate_with_callback(
            &phones,
            &self.voice.prompt,
            token_limit(line_ids.len()),
            &self.settings.sampling,
            seed,
            stop,
            |tokens| {
                first = tokens[0];
                let t = Instant::now();
                let Some(piece) = pieces.next(decoder, tokens, stop)? else {
                    return Ok(());
                };
                let took = t.elapsed();
                decoding += took;
                blends.push(pieces.pending_blend());
                held.extend(piece);
                let a_token = (began.elapsed() - decoding) / tokens.len() as u32;
                let next = (a_token * NEXT as u32 + took).as_secs_f64();
                playing = playing || covers_next(held.len(), self.cfg.sample_rate, playback, next);
                if playing {
                    early(std::mem::take(&mut held));
                }
                Ok(())
            },
        )?;
        stop.check()?;
        let t = Instant::now();
        let last = if pieces.begun() {
            if made.cut {
                // Upstream discards the first of the limit + 1 tokens. It was already heard here, so drop
                // the last (not yet heard) instead. Keep the same limit and report exactly what was said.
                made.tokens.pop();
                made.tokens.insert(0, first);
            }
            pieces.rest(decoder, &made.tokens, stop)?
        } else {
            decoder.whole(&said, &made.tokens, stop, None)?
        };
        held.extend(last);
        Ok((made, held, decoding + t.elapsed()))
    }

    /// Says a short line that nobody hears, so that the first real one does not wait for what a device does once.
    /// Gives the seconds of work it took for a second of speech.
    pub fn warm_up(&mut self, stop: &Stop) -> Result<f64> {
        Ok(self.say_warm_up(stop)?.cost())
    }

    pub(crate) fn say_warm_up(&mut self, stop: &Stop) -> Result<Synthesis> {
        self.say_streaming(WARM_UP, stop, &mut |_| {})
    }

    /// The seed of every line from now on. `None`: a new one each line.
    pub fn set_seed(&mut self, seed: Option<u64>) {
        self.seed = seed;
    }

    /// The seed of a line: the configured one, or a new one each line.
    fn line_seed(&mut self) -> u64 {
        self.lines += 1;
        self.seed.unwrap_or_else(|| {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            nanos ^ self.lines.wrapping_mul(0x9e37_79b9_7f4a_7c15)
        })
    }

    /// The semantic tokens of a fragment's phonemes, in this voice.
    pub fn generate(&mut self, line_ids: &[i64], seed: u64, stop: &Stop) -> Result<Generated> {
        let phones = [&self.transcript_ids[..], line_ids].concat();
        let limit = token_limit(line_ids.len());
        self.gpt
            .generate(&phones, &self.voice.prompt, limit, &self.settings.sampling, seed, stop)
    }

    /// The tokens to expect in the player from an uncapped greedy PyTorch fixture. A trained model
    /// can repeat a word for much longer than the player's safety limit. In that case check the
    /// **complete** upstream sequence first, without playing it, before checking the shorter take.
    /// Returns a slice of the supplied fixture, never a way to play past the limit.
    pub fn greedy_reference<'a>(&mut self, line_ids: &[i64], expected: &'a [i64], stop: &Stop) -> Result<&'a [i64]> {
        let limit = token_limit(line_ids.len());
        if expected.len() <= limit {
            return Ok(expected);
        }
        let phones = [&self.transcript_ids[..], line_ids].concat();
        let greedy = Sampling {
            top_k: 1,
            ..Sampling::default()
        };
        let full = self
            .gpt
            .generate(&phones, &self.voice.prompt, expected.len(), &greedy, 1, stop)?;
        if full.cut || full.tokens != expected {
            return Err(Error::Runtime(
                "the complete greedy reference differs before the player limit is applied".into(),
            ));
        }
        // The generator discards the first token on reaching its limit and keeps the next 'limit'.
        Ok(&expected[1..=limit])
    }

    /// Upstream's `SynthesizerTrn.decode`: semantic tokens and the fragment's phonemes to 32 kHz audio, with
    /// the noise `torch.manual_seed(seed)` would draw. Samples past full scale are scaled back, as
    /// `TTS.audio_postprocess` does.
    pub fn vocode(&mut self, tokens: &[i64], line_ids: &[i64], seed: u64) -> Result<Vec<f32>> {
        let (said, decoder) = self.sentence(line_ids, seed);
        decoder.whole(&said, tokens, &Stop::new(), None)
    }

    /// What a sentence is said with, and the decoder that says it.
    fn sentence<'a>(&'a mut self, line_ids: &'a [i64], seed: u64) -> (Sentence<'a>, &'a mut Decoder) {
        let said = Sentence {
            cfg: &self.cfg,
            ge: &self.voice.ge,
            phones: line_ids,
            speed: self.settings.speed,
            seed,
        };
        (said, &mut self.decoder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_recipes() {
        let s = Settings::default();
        assert_eq!(
            (s.sampling.top_k, s.sampling.top_p, s.sampling.temperature),
            (15, 0.85, 0.85)
        );
        assert_eq!(
            (s.sampling.repetition_penalty, s.speed, s.fragment_interval),
            (1.35, 0.95, 0.3)
        );
        assert_eq!(s.split, Split::Periods);
    }

    #[test]
    fn the_first_piece_has_time_to_cover_the_next_at_the_listeners_speed() {
        assert!(covers_next(32000, 32000, 1.0, 0.5));
        assert!(!covers_next(32000, 32000, 2.5, 0.5));
        assert!(covers_next(64000, 32000, 2.5, 0.5));
        assert!(!covers_next(16000, 32000, 0.4, 0.5));
    }

    #[test]
    fn only_a_long_sentence_that_is_waited_for_comes_in_pieces() {
        assert!(in_pieces(33, 0.0) && in_pieces(256, 0.0));
        assert!(!in_pieces(32, 0.0), "a short one is there at once");
        assert!(!in_pieces(257, 0.0), "no room of a card holds it");
        // "Yes." is over before a long sentence is made; the 3 s of another sentence are not.
        assert!(in_pieces(90, 0.6) && !in_pieces(90, 3.0));
    }

    /// On the real weights (`KAFKA_SOVITS_MODEL` and `ORT_DYLIB_PATH`, as `tests/parity.rs`; without them it passes
    /// without a look): the step graph's start keeps the clip's tokens bound from line to line, and binds them again
    /// when they are others, also others of the same length.
    #[test]
    fn other_tokens_of_a_clip_are_not_taken_for_the_ones_bound_before() {
        let Some(model) = std::env::var_os("KAFKA_SOVITS_MODEL").map(std::path::PathBuf::from) else {
            eprintln!("KAFKA_SOVITS_MODEL is not set: skipped");
            return;
        };
        if !model.join("t2s_step.onnx").is_file() {
            return;
        }
        let opts = EngineOptions {
            provider: crate::Provider::Cpu,
            // Keep every session within the same CPU budget as the other model-backed parity tests.
            threads: 2,
            fixed_cache: Some(true),
            ..EngineOptions::default()
        };
        let greedy = Sampling {
            top_k: 1,
            top_p: 1.0,
            temperature: 1.0,
            ..Settings::default().sampling
        };
        let say = |engine: &mut SovitsEngine, prompt: &[i64]| {
            let ids = engine.front.phones("Keep your voice down.").ids;
            let phones = [&engine.transcript_ids[..], &ids[..]].concat();
            let limit = token_limit(ids.len());
            let made = engine.gpt.generate(&phones, prompt, limit, &greedy, 1, &Stop::new());
            made.unwrap().tokens
        };
        let mut engine = SovitsEngine::load(&model, &opts).unwrap();
        let prompt = engine.voice.prompt.clone();
        let other: Vec<i64> = prompt.iter().rev().copied().collect();
        assert!(engine.fixed_cache() && other != prompt);
        let first = say(&mut engine, &prompt);
        let second = say(&mut engine, &other);
        let want = say(&mut SovitsEngine::load(&model, &opts).unwrap(), &other);
        assert!(second == want, "the line was said after the tokens of the clip before");
        assert_ne!(first, second);
        assert_eq!(say(&mut engine, &prompt), first);
    }

    #[test]
    fn a_missing_folder_is_a_clear_error() {
        let e = SovitsEngine::load(Path::new("/nonexistent"), &EngineOptions::default());
        assert!(matches!(e, Err(Error::Io(..))), "{:?}", e.err());
    }

    #[test]
    fn int8_is_not_full_precision_in_silence() {
        let dir = std::env::temp_dir().join(format!("kafka-sovits-int8-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("sovits-onnx.json"), crate::config::tests::V2PRO).unwrap();
        let opts = EngineOptions {
            int8: true,
            ..EngineOptions::default()
        };
        let e = SovitsEngine::load_with_voice(&dir, crate::voice::tests::voice(), &opts).err();
        assert!(e.as_ref().is_some_and(|e| e.to_string().contains("--int8")), "{e:?}");
        std::fs::remove_dir_all(&dir).ok();
    }
}

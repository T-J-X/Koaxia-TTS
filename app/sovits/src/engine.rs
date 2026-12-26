//! The engine: a line of text to 32 kHz speech, as upstream's `api_v2.py` makes it for English.
//!
//! The line is cut into fragments at its full stops; each goes through the English front end (phonemes), the
//! GPT (semantic tokens) and the SoVITS decoder (samples), and can be played while the next is made. The
//! voice comes from `voice.json`, so only two graphs are ever loaded.

use std::path::Path;
use std::time::{Duration, Instant};

use kafka_lux::engine::{candidates, output, runtime, session};
use kafka_lux::noise::torch_randn;
use ort::session::Session;
use ort::session::SessionOutputs;
use ort::value::{Tensor, TensorRef};

use crate::config::{SovitsConfig, VOICE_FILE};
use crate::gpt::{Generated, Gpt, token_limit};
use crate::sampler::Sampling;
use crate::text::{FrontEnd, Phones, Split, fragments, with_stop};
use crate::voice::Voice;
use crate::{Device, EngineOptions, Error, Result, Stop};

/// The lengths the decoder's tokens are padded to with [`Faster::padded_decoder`], so that DirectML builds its program
/// once for a length instead of once for every sentence. More tokens than the longest go as they are.
const CODE_ROOMS: [usize; 6] = [64, 128, 192, 256, 384, 512];
/// The lengths the sentence's phonemes are padded to, with [`CODE_ROOMS`]. Nearly every sentence has under 128, so
/// the pieces of [`Faster::chunks`] all take one shape: 64 tokens and 128 phonemes.
const PHONE_ROOMS: [usize; 2] = [128, 256];
/// The decoder's samples for one of its frames: 20 ms at 32 kHz.
const FRAME: usize = 640;

/// What a sentence's first piece waits for where [`Faster::chunks`] is switched on (the app's `SpeedTrial`,
/// `sovits-say --stream-chunks`): 24 tokens are 0.96 s of speech.
pub const FIRST_CHUNK: usize = 24;
/// The fewest tokens a first piece may be. Asked for fewer, a sentence is made whole.
const LEAST_CHUNK: usize = 16;
/// The tokens of every piece after the first.
const NEXT_CHUNK: usize = 48;
/// The tokens a piece is decoded with before it and after it. Their sound is not used: the decoder reads its
/// neighbours, and a piece without any would start and end as a sentence does.
const BEFORE: usize = 6;
const AFTER: usize = 4;
/// The end of a piece that is held back and faded into the start of the next: 20 ms.
const FADE: usize = 640;
// Every piece fits the shortest padded length, so with the padding they all have one shape: the first with the tokens
// after it, and the others (the rest of a sentence too) with those before and after.
const _: () = assert!(FIRST_CHUNK + AFTER <= CODE_ROOMS[0]);
const _: () = assert!(BEFORE + NEXT_CHUNK + AFTER <= CODE_ROOMS[0]);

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

/// Speed work that changes the samples of a line, and so how it may sound. All of it is off unless it is asked for: a
/// change to a voice's sound waits for the owner's ear (`docs/R6_SOVITS_ONNX.md`, "Speed work behind a switch").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Faster {
    /// The decoder's tokens and phonemes padded to fixed lengths ([`CODE_ROOMS`], [`PHONE_ROOMS`]): meant for DirectML,
    /// which builds its program again for every new length. The decoder has no masks, so it reads the padding as a
    /// part of the sentence, and what it says is another take of it, not the same one.
    pub padded_decoder: bool,
    /// A sentence's sound in pieces while its tokens are still being made: the first after this many tokens (16 or
    /// more), the others every 48, joined by fades of 20 ms. Each piece is decoded apart from the rest of the sentence.
    pub chunks: Option<usize>,
}

/// One fragment as it is made: its audio (with the pause after it) and what it took.
#[derive(Debug, Clone, Default)]
pub struct Fragment {
    pub audio: Vec<f32>,
    /// More of this sentence's sound follows: this is one piece of it ([`Faster::chunks`]), and only `audio` is filled
    /// in. The last piece, which has the pause, says whether the sentence was `cut`.
    pub more: bool,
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
    /// From the call to the first fragment's audio: when playback could start.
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
    vits: Session,
    cfg: SovitsConfig,
    front: FrontEnd,
    voice: Voice,
    /// The phonemes of the voice's transcript, which every line follows.
    transcript_ids: Vec<i64>,
    device: Device,
    pub settings: Settings,
    /// Off unless whoever holds the engine switches it on.
    pub faster: Faster,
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

/// The decoder's frames for `tokens` at `speed`: two a token, or upstream's `int(2 * tokens / speed) + 1`.
pub fn frames_for(tokens: usize, speed: f32) -> usize {
    if speed == 1.0 {
        return 2 * tokens;
    }
    // The shortest decimal of the f32 is what the setting says ("0.95"), as Python's float has it.
    let speed: f64 = speed.to_string().parse().unwrap_or(speed as f64);
    (2.0 * tokens as f64 / speed) as usize + 1
}

impl SovitsEngine {
    /// Loads an exported folder with the voice in its `voice.json`.
    pub fn load(model_dir: &Path, opts: &EngineOptions) -> Result<Self> {
        Self::load_with_voice(model_dir, Voice::read(&model_dir.join(VOICE_FILE))?, opts)
    }

    /// Loads an exported folder with another voice: a voice file read elsewhere, or [`Voice::encode`]'s.
    pub fn load_with_voice(model_dir: &Path, voice: Voice, opts: &EngineOptions) -> Result<Self> {
        let cfg = SovitsConfig::load(model_dir)?;
        // The decoder has no int8 version, so `open` takes full precision where there is none: not for the GPT.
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
        let decoder = model_dir.join(if opts.fp16 { "vits_fp16.onnx" } else { "vits.onnx" });
        let ((gpt, vits), device) = on_a_device(opts, |device| {
            Ok((
                Gpt::load(model_dir, &env, device, opts, &cfg, given)?,
                session(&env, &decoder, device, opts.threads)?,
            ))
        })?;
        Ok(SovitsEngine {
            gpt,
            vits,
            cfg,
            front,
            voice,
            transcript_ids,
            device,
            settings: Settings::default(),
            faster: Faster::default(),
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
    /// after the first. It ends within one token once `stop` is told ([`Error::Stopped`]; the fragments handed over by
    /// then are whole), or while the decoder runs, right after it. A line without a word is [`Error::NothingToSay`].
    ///
    /// With [`Faster::chunks`] a fragment is handed over in pieces ([`Fragment::more`]), and a line that is stopped
    /// may end in the middle of one.
    pub fn say_streaming(&mut self, text: &str, stop: &Stop, each: &mut dyn FnMut(&Fragment)) -> Result<Synthesis> {
        let t0 = Instant::now();
        let seed = self.line_seed();
        let rate = self.cfg.sample_rate;
        let pause = (self.settings.fragment_interval.clamp(0.0, 5.0) * rate as f32) as usize;
        let first_piece = self.faster.chunks.filter(|&tokens| tokens >= LEAST_CHUNK);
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
            let mut early = Vec::new();
            let (made, mut last, vits_time) = match first_piece {
                Some(first) => self.say_in_pieces(&phones.ids, seed, first, stop, &mut |piece| {
                    if !std::mem::replace(&mut heard, true) {
                        out.first_audio = t0.elapsed();
                    }
                    early.extend_from_slice(&piece);
                    each(&Fragment {
                        audio: piece,
                        more: true,
                        ..Fragment::default()
                    });
                })?,
                None => {
                    let made = self.generate(&phones.ids, seed, stop)?;
                    stop.check()?;
                    let t = Instant::now();
                    let audio = self.vocode(&made.tokens, &phones.ids, seed)?;
                    (made, audio, t.elapsed())
                }
            };
            stop.check()?;
            last.resize(last.len() + pause, 0.0);
            let mut fragment = Fragment {
                audio: last,
                more: false,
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
            if !early.is_empty() {
                early.append(&mut fragment.audio);
                fragment.audio = early;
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

    /// One sentence with [`Faster::chunks`]: while the GPT makes its tokens, the decoder makes the sound of those that
    /// are there and `early` gets it. Gives the tokens, the sentence's last piece, and the decoder's time for all of
    /// them. A sentence that ends before its first piece is due is decoded whole, as without chunks.
    fn say_in_pieces(
        &mut self,
        line_ids: &[i64],
        seed: u64,
        first: usize,
        stop: &Stop,
        early: &mut dyn FnMut(Vec<f32>),
    ) -> Result<(Generated, Vec<f32>, Duration)> {
        let phones = [&self.transcript_ids[..], line_ids].concat();
        let limit = token_limit(line_ids.len());
        let mut decoder = Decoder {
            vits: &mut self.vits,
            cfg: &self.cfg,
            voice: &self.voice,
            speed: self.settings.speed,
            padded: self.faster.padded_decoder,
        };
        let mut pieces = Pieces::new(first);
        let mut time = Duration::ZERO;
        let mut decode = |pieces: &mut Pieces, tokens: &[i64], window: Window| -> Result<Vec<f32>> {
            let t = Instant::now();
            let decoded = decoder.run(&tokens[window.from..window.to], line_ids, pieces.seed(seed))?;
            time += t.elapsed();
            Ok(pieces.join(&decoded, window))
        };
        let made = self.gpt.generate_with_callback(
            &phones,
            &self.voice.prompt,
            limit,
            &self.settings.sampling,
            seed,
            stop,
            |tokens| {
                if let Some(window) = pieces.ready(tokens.len()) {
                    let piece = decode(&mut pieces, tokens, window)?;
                    if !piece.is_empty() {
                        early(piece);
                    }
                }
                Ok(())
            },
        )?;
        stop.check()?;
        let window = pieces.rest(made.tokens.len(), made.cut);
        let last = decode(&mut pieces, &made.tokens, window)?;
        Ok((made, last, time))
    }

    /// Says a short line that nobody hears, so that the first real one does not wait for what a device does once.
    /// Gives the seconds of work it took for a second of speech.
    pub fn warm_up(&mut self, stop: &Stop) -> Result<f64> {
        Ok(self.say_warm_up(stop)?.cost())
    }

    /// With [`Faster::padded_decoder`], runs the decoder once at the lengths that most sentences take, so that the
    /// first of each does not wait for DirectML to build its program: one length when sentences come in pieces
    /// ([`Faster::chunks`]), the two shortest otherwise. Nobody hears it. Without the padding it does nothing.
    pub fn warm_decoder(&mut self, stop: &Stop) -> Result<()> {
        if !self.faster.padded_decoder {
            return Ok(());
        }
        let lengths = if self.faster.chunks.is_some() { 1 } else { 2 };
        let phones = vec![0i64; PHONE_ROOMS[0]];
        for &tokens in &CODE_ROOMS[..lengths] {
            stop.check()?;
            self.decoder().run(&vec![0i64; tokens], &phones, 0)?;
        }
        Ok(())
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

    /// Upstream's `SynthesizerTrn.decode`: semantic tokens and the fragment's phonemes to 32 kHz audio, with
    /// the noise `torch.manual_seed(seed)` would draw. Samples past full scale are scaled back, as
    /// `TTS.audio_postprocess` does.
    pub fn vocode(&mut self, tokens: &[i64], line_ids: &[i64], seed: u64) -> Result<Vec<f32>> {
        Ok(self.decoder().run(tokens, line_ids, seed)?.audio)
    }

    fn decoder(&mut self) -> Decoder<'_> {
        Decoder {
            vits: &mut self.vits,
            cfg: &self.cfg,
            voice: &self.voice,
            speed: self.settings.speed,
            padded: self.faster.padded_decoder,
        }
    }
}

/// The decoder and what it reads of the engine, apart from the GPT: it also runs between two of the GPT's tokens.
struct Decoder<'a> {
    vits: &'a mut Session,
    cfg: &'a SovitsConfig,
    voice: &'a Voice,
    speed: f32,
    /// [`Faster::padded_decoder`].
    padded: bool,
}

/// What the decoder made of some tokens.
struct Decoded {
    audio: Vec<f32>,
    /// Its samples for one token: token `i` starts at `i` times this.
    per_token: f64,
}

/// The lengths that `tokens` and `phones` are padded to, where both fit one.
fn rooms(tokens: usize, phones: usize) -> Option<(usize, usize)> {
    let room = |rooms: &[usize], len: usize| rooms.iter().copied().find(|&room| room >= len);
    if tokens == 0 {
        return None; // nothing to pad with
    }
    Some((room(&CODE_ROOMS, tokens)?, room(&PHONE_ROOMS, phones)?))
}

/// The noise of `frames` frames, drawn as (channels, frames), in a tensor of `all` frames: the sentence's own frames
/// get the noise they get without padding, and the padding gets none.
fn spread(noise: &[f32], channels: usize, frames: usize, all: usize) -> Vec<f32> {
    let mut wide = vec![0f32; channels * all];
    let kept = frames.min(all);
    for (from, to) in noise.chunks_exact(frames.max(1)).zip(wide.chunks_exact_mut(all.max(1))) {
        to[..kept].copy_from_slice(&from[..kept]);
    }
    wide
}

impl Decoder<'_> {
    fn run(&mut self, tokens: &[i64], line_ids: &[i64], seed: u64) -> Result<Decoded> {
        let speed = self.speed;
        if !(0.5..=2.0).contains(&speed) {
            return Err(Error::Format(format!("the speed is {speed}: it can be 0.5 to 2")));
        }
        let (channels, frames) = (self.cfg.inter_channels, frames_for(tokens.len(), speed));
        let n = channels * frames;
        let mut noise = torch_randn(seed, n.max(16)); // PyTorch draws fewer than 16 another way
        noise.truncate(n);
        let padded = if self.padded {
            rooms(tokens.len(), line_ids.len())
        } else {
            None
        };
        let (mut audio, per_token) = match padded {
            None => {
                let audio = self.call(tokens, line_ids, &noise, frames)?;
                let per_token = audio.len() as f64 / tokens.len().max(1) as f64;
                (audio, per_token)
            }
            // The padding is the last token again, and phoneme 0. The decoder stretches all it is given by one
            // factor, so the sentence ends where its share of the frames ends: within a frame of where it ends alone.
            Some((code_room, phone_room)) => {
                let mut codes = tokens.to_vec();
                codes.resize(code_room, tokens.last().copied().unwrap_or(0));
                let mut phones = line_ids.to_vec();
                phones.resize(phone_room, 0);
                let all = frames_for(code_room, speed);
                let mut audio = self.call(&codes, &phones, &spread(&noise, channels, frames, all), all)?;
                let per_token = audio.len() as f64 / code_room as f64;
                audio.truncate((tokens.len() * all).div_ceil(code_room) * FRAME);
                (audio, per_token)
            }
        };
        if audio.iter().any(|s| !s.is_finite()) {
            return Err(Error::Runtime("the decoder gave samples that are not numbers".into()));
        }
        let peak = audio.iter().fold(0f32, |m, &s| m.max(s.abs()));
        if peak > 1.0 {
            audio.iter_mut().for_each(|s| *s /= peak);
        }
        Ok(Decoded { audio, per_token })
    }

    fn call(&mut self, codes: &[i64], phones: &[i64], noise: &[f32], frames: usize) -> Result<Vec<f32>> {
        let (channels, ge) = (self.cfg.inter_channels, &self.voice.ge);
        let outputs = self.vits.run(ort::inputs![
            "codes" => TensorRef::from_array_view(([1, codes.len()], codes))?,
            "phones" => TensorRef::from_array_view(([1, phones.len()], phones))?,
            "ge" => TensorRef::from_array_view(([1, ge.len(), 1], &ge[..]))?,
            "noise" => TensorRef::from_array_view(([1, channels, frames], noise))?,
            "noise_scale" => Tensor::from_array(((), vec![self.cfg.noise_scale]))?,
        ])?;
        Ok(f32_out(&outputs, "audio")?.1)
    }
}

/// The tokens of a sentence that are decoded together, counted from the sentence's first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Window {
    from: usize,
    to: usize,
    /// Where the sound that is new ends: before the tokens after it ([`AFTER`]). `None`: the sentence ends here.
    upto: Option<usize>,
}

/// A sentence's sound in pieces ([`Faster::chunks`]): which tokens to decode next, and how a piece joins the one
/// before it. The first piece is short so that it is heard early; the rest are longer, for the decoder's sake.
struct Pieces {
    first: usize,
    /// The tokens whose sound has gone out.
    sent: usize,
    /// The end of the last piece, held back to be faded into the next.
    held: Vec<f32>,
    /// The windows decoded so far. Each draws its own noise.
    count: u64,
}

impl Pieces {
    fn new(first: usize) -> Self {
        Pieces {
            first,
            sent: 0,
            held: Vec::new(),
            count: 0,
        }
    }

    /// The noise of the next window. The first has the sentence's own seed: a sentence in one piece is the same take
    /// with and without chunks.
    fn seed(&self, seed: u64) -> u64 {
        seed.wrapping_add(self.count.wrapping_mul(31))
    }

    /// The next window, once the sentence has `made` tokens and that is enough for it.
    fn ready(&self, made: usize) -> Option<Window> {
        let upto = if self.sent == 0 {
            self.first
        } else {
            self.sent + NEXT_CHUNK
        };
        (made >= upto + AFTER).then(|| Window {
            from: self.sent.saturating_sub(BEFORE),
            to: upto + AFTER,
            upto: Some(upto),
        })
    }

    /// The last window of a sentence of `made` tokens. One that was `cut` has lost its first token since the pieces
    /// were counted (`Gpt::generate`), so every token is one place earlier.
    fn rest(&mut self, made: usize, cut: bool) -> Window {
        if cut {
            self.sent = self.sent.saturating_sub(1);
        }
        self.sent = self.sent.min(made);
        Window {
            from: self.sent.saturating_sub(BEFORE),
            to: made,
            upto: None,
        }
    }

    /// The new sound of a decoded window: from the place the last piece went up to, with the held end of that piece
    /// faded into its start, and without its own end, which is held back for the next.
    fn join(&mut self, decoded: &Decoded, window: Window) -> Vec<f32> {
        let audio = &decoded.audio;
        let at = |tokens: usize| ((tokens as f64 * decoded.per_token).round() as usize).min(audio.len());
        let begin = at(self.sent - window.from).saturating_sub(self.held.len());
        let end = window.upto.map_or(audio.len(), |upto| at(upto - window.from));
        let mut piece = audio[begin..end.max(begin)].to_vec();
        crossfade(&self.held, &mut piece);
        self.held.clear();
        if let Some(upto) = window.upto {
            let hold = FADE.min(piece.len() / 4);
            self.held = piece.split_off(piece.len() - hold);
            self.sent = upto;
        }
        self.count += 1;
        piece
    }
}

/// Fades `held`, the end of the piece before, into the start of `piece`, which is the same stretch of the sentence
/// decoded again: a raised cosine from all of the one to all of the other.
fn crossfade(held: &[f32], piece: &mut [f32]) {
    let n = held.len().min(piece.len());
    for (i, (new, old)) in piece.iter_mut().zip(held).enumerate() {
        let w = 0.5 * (1.0 - (std::f32::consts::PI * (i as f32 + 0.5) / n as f32).cos());
        *new = old * (1.0 - w) + *new * w;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_follow_upstreams_interpolation() {
        assert_eq!(frames_for(50, 1.0), 100);
        // Python: int(100 / 0.95) + 1, int(114 / 0.95) + 1 (exactly 120 in between), int(200 / 1.1) + 1.
        assert_eq!(frames_for(50, 0.95), 106);
        assert_eq!(frames_for(57, 0.95), 121);
        assert_eq!(frames_for(100, 1.1), 182);
    }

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
    fn nothing_that_changes_a_lines_samples_is_on_by_itself() {
        assert_eq!(
            Faster::default(),
            Faster {
                padded_decoder: false,
                chunks: None
            }
        );
    }

    #[test]
    fn padding_takes_the_shortest_length_that_fits_or_none() {
        assert_eq!(rooms(1, 1), Some((64, 128)));
        assert_eq!(rooms(64, 128), Some((64, 128)));
        assert_eq!(rooms(65, 129), Some((128, 256)));
        assert_eq!(rooms(512, 256), Some((512, 256)));
        // Longer than every length: as it is, never cut. And no tokens, no padding with a last one.
        assert_eq!(rooms(513, 10), None);
        assert_eq!(rooms(10, 257), None);
        assert_eq!(rooms(0, 10), None);
    }

    #[test]
    fn a_padded_sentence_keeps_the_noise_it_has_alone() {
        // Two channels of three frames, in five: each frame of the sentence keeps its place, the padding has none.
        let noise = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        assert_eq!(
            spread(&noise, 2, 3, 5),
            [1.0, 2.0, 3.0, 0.0, 0.0, 4.0, 5.0, 6.0, 0.0, 0.0]
        );
        assert_eq!(spread(&noise, 2, 3, 3), noise);
    }

    /// A decoder whose sample at a place is the place itself: the tokens `from..to` of a sentence, `lead` tokens
    /// after its start, each `per_token` samples long.
    fn ramp(window: Window, lead: usize, per_token: f64) -> Decoded {
        let start = ((window.from + lead) as f64 * per_token).round() as f32;
        let len = ((window.to - window.from) as f64 * per_token).round() as usize;
        Decoded {
            audio: (0..len).map(|i| start + i as f32).collect(),
            per_token,
        }
    }

    /// A sentence of `tokens` tokens through [`Pieces`] as `say_in_pieces` drives it, and how many pieces it came in.
    fn in_pieces(tokens: usize, first: usize, per_token: f64, cut: bool) -> (Vec<f32>, usize) {
        let mut pieces = Pieces::new(first);
        let (mut out, mut count) = (Vec::new(), 0);
        // A line that is cut is not told of its last token, and then loses its first.
        let (told, kept) = if cut {
            (tokens - 1, tokens - 1)
        } else {
            (tokens, tokens)
        };
        for made in 1..=told {
            if let Some(window) = pieces.ready(made) {
                assert!(window.to <= made && window.from <= pieces.sent);
                out.extend(pieces.join(&ramp(window, 0, per_token), window));
                count += 1;
            }
        }
        let window = pieces.rest(kept, cut);
        out.extend(pieces.join(&ramp(window, usize::from(cut), per_token), window));
        (out, count + 1)
    }

    #[test]
    fn pieces_join_where_the_one_before_ended() {
        // 1280 samples a token is speed 1; 58 tokens in 123 frames is a window at the recipe's 0.95.
        for per_token in [1280.0, 123.0 * 640.0 / 58.0, 59.0 * 640.0 / 28.0] {
            for (tokens, pieces) in [(20, 1), (27, 1), (28, 2), (75, 2), (76, 3), (200, 5)] {
                for cut in [false, true] {
                    let (out, count) = in_pieces(tokens + usize::from(cut), FIRST_CHUNK, per_token, cut);
                    let what = format!("{tokens} tokens of {per_token} samples, cut: {cut}");
                    assert_eq!(count, pieces, "{what}");
                    // Nothing of the sentence twice and nothing left out: every sample is the one after the last.
                    // (A cut sentence that went out whole never had its first token's sound, as without chunks.)
                    let start = if cut && count == 1 { per_token as f32 } else { 0.0 };
                    assert_eq!(out[0], start.round(), "{what}");
                    let steps = out.windows(2).map(|w| w[1] - w[0]);
                    let (least, most) = steps.fold((f32::MAX, f32::MIN), |(a, b), d| (a.min(d), b.max(d)));
                    assert!(least >= -0.01 && most <= 2.01, "{what}: steps of {least} to {most}");
                    let end = ((tokens + usize::from(cut)) as f64 * per_token) as f32;
                    assert!(
                        (out[out.len() - 1] + 1.0 - end).abs() <= 2.0,
                        "{what}: it ends at {}",
                        out[out.len() - 1]
                    );
                }
            }
        }
    }

    #[test]
    fn a_short_sentence_is_one_piece_with_the_sentences_own_noise() {
        let mut pieces = Pieces::new(FIRST_CHUNK);
        assert!((1..FIRST_CHUNK + AFTER).all(|made| pieces.ready(made).is_none()));
        assert_eq!(pieces.seed(1234), 1234);
        let window = pieces.rest(27, false);
        assert_eq!(
            window,
            Window {
                from: 0,
                to: 27,
                upto: None
            }
        );
        let whole = ramp(window, 0, 1280.0);
        assert_eq!(pieces.join(&whole, window), whole.audio);
        assert_ne!(pieces.seed(1234), 1234);
    }

    #[test]
    fn a_fade_goes_from_all_of_the_old_to_all_of_the_new() {
        let mut piece = vec![1.0f32; 1000];
        crossfade(&[0.0; FADE], &mut piece);
        assert!(piece[0] < 1e-5 && piece[FADE - 1] > 1.0 - 1e-5 && piece[FADE..].iter().all(|&s| s == 1.0));
        assert!(piece[..FADE].windows(2).all(|w| w[1] >= w[0]));
        assert!((piece[FADE / 2 - 1] + piece[FADE / 2] - 1.0).abs() < 1e-3);
        // The same sound on both sides stays what it is, and nothing held changes nothing.
        let mut same = vec![0.25f32; 700];
        crossfade(&[0.25; FADE], &mut same);
        assert!(same.iter().all(|&s| (s - 0.25).abs() < 1e-6));
        crossfade(&[], &mut same);
        assert!(same.iter().all(|&s| (s - 0.25).abs() < 1e-6));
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

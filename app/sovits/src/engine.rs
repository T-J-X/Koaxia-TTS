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

/// Fixed token buckets for DirectML VITS decoding so DirectML compiles shaders once per bucket instead of
/// recompiling on every new sentence length.
const VITS_CODE_BUCKETS: [usize; 6] = [64, 128, 192, 256, 384, 512];
/// Fixed phoneme buckets paired with [`VITS_CODE_BUCKETS`] on DirectML. Minimum 128 covers virtually every
/// sentence so chunked streaming stays locked to one `(64, 128)` shape with zero mid-session shader recompiles.
const VITS_PHONE_BUCKETS: [usize; 2] = [128, 256];
/// Samples per VITS decoder frame at 32 kHz (20 ms).
const SAMPLES_PER_FRAME: usize = 640;
/// Left/right token context and crossfade length for overlap-add chunked streaming.
const STREAM_LEFT_CTX: usize = 6;
const STREAM_RIGHT_CTX: usize = 4;
const STREAM_NEXT_CHUNK: usize = 48;
const STREAM_FADE_SAMPLES: usize = 640; // 20 ms at 32 kHz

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
    /// When set (e.g. `Some(28)`), emits audio chunks mid-sentence as soon as this many GPT tokens are ready,
    /// crossfading subsequent chunks with overlap-add so first audio starts in ~150-250 ms.
    pub stream_chunk_tokens: Option<usize>,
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
            stream_chunk_tokens: None,
        }
    }
}

/// One fragment as it is made: its audio (with the pause after it) and what it took.
#[derive(Debug, Clone, Default)]
pub struct Fragment {
    pub audio: Vec<f32>,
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

    /// [`SovitsEngine::say`], handing each fragment (or overlap-add chunk when `settings.stream_chunk_tokens` is set)
    /// to `each` as soon as it is made, so playback can start immediately. It ends within one token once `stop` is
    /// told ([`Error::Stopped`]), or while the decoder runs, right after it. A line without a word is
    /// [`Error::NothingToSay`].
    pub fn say_streaming(&mut self, text: &str, stop: &Stop, each: &mut dyn FnMut(&Fragment)) -> Result<Synthesis> {
        let t0 = Instant::now();
        let seed = self.line_seed();
        let rate = self.cfg.sample_rate;
        let pause = (self.settings.fragment_interval.clamp(0.0, 5.0) * rate as f32) as usize;
        let chunk_target = self.settings.stream_chunk_tokens;
        let mut out = Synthesis {
            sample_rate: rate,
            ..Synthesis::default()
        };
        for (i, piece) in fragments(text, self.settings.split).iter().enumerate() {
            let t = Instant::now();
            let phones = self.front.phones(piece);
            let text_time = t.elapsed();
            if !phones.has_sound() {
                continue;
            }
            let seed = seed.wrapping_add(i as u64);
            if let Some(first_chunk) = chunk_target.filter(|&n| n >= 16) {
                let frag = self.say_piece_chunked(
                    phones,
                    text_time,
                    seed,
                    pause,
                    first_chunk,
                    t0,
                    stop,
                    &mut out.first_audio,
                    &mut out.audio,
                    each,
                )?;
                out.fragments.push(frag);
                continue;
            }
            let made = self.generate(&phones.ids, seed, stop)?;
            stop.check()?;
            let t = Instant::now();
            let mut audio = self.vocode(&made.tokens, &phones.ids, seed)?;
            let vits_time = t.elapsed();
            stop.check()?;
            audio.resize(audio.len() + pause, 0.0);
            let fragment = Fragment {
                audio,
                phones,
                tokens: made.tokens,
                cut: made.cut,
                text_time,
                prefill_time: made.prefill,
                step_times: made.steps,
                vits_time,
            };
            if out.fragments.is_empty() {
                out.first_audio = t0.elapsed();
            }
            each(&fragment);
            out.audio.extend_from_slice(&fragment.audio);
            out.fragments.push(fragment);
        }
        if out.fragments.is_empty() {
            return Err(Error::NothingToSay);
        }
        out.elapsed = t0.elapsed();
        Ok(out)
    }

    /// Generates tokens for one sentence while decoding & streaming early chunks with Hann overlap-add crossfades.
    #[allow(clippy::too_many_arguments)]
    fn say_piece_chunked(
        &mut self,
        phones: Phones,
        text_time: Duration,
        seed: u64,
        pause: usize,
        first_chunk: usize,
        t0: Instant,
        stop: &Stop,
        first_audio: &mut Duration,
        all_audio: &mut Vec<f32>,
        each: &mut dyn FnMut(&Fragment),
    ) -> Result<Fragment> {
        let speed = self.settings.speed;
        let sampling = self.settings.sampling;
        let full_phones = [&self.transcript_ids[..], &phones.ids[..]].concat();
        let limit = token_limit(phones.ids.len());
        let line_ids = &phones.ids;

        let mut emitted_tokens: usize = 0;
        let mut prev_tail: Vec<f32> = Vec::new();
        let mut vits_total = Duration::ZERO;
        let mut piece_audio: Vec<f32> = Vec::new();
        let mut chunk_idx: u64 = 0;

        let vits = &mut self.vits;
        let cfg = &self.cfg;
        let voice = &self.voice;
        let device = self.device;

        let made = self.gpt.generate_with_callback(
            &full_phones,
            &voice.prompt,
            limit,
            &sampling,
            seed,
            stop,
            |tokens_so_far| {
                let target_end = if emitted_tokens == 0 {
                    first_chunk
                } else {
                    emitted_tokens + STREAM_NEXT_CHUNK
                };
                if tokens_so_far.len() < target_end + STREAM_RIGHT_CTX {
                    return Ok(());
                }
                let win_start = emitted_tokens.saturating_sub(STREAM_LEFT_CTX);
                let win_end = (target_end + STREAM_RIGHT_CTX).min(tokens_so_far.len());
                let t = Instant::now();
                let decoded = vocode_with(
                    vits,
                    cfg,
                    voice,
                    device,
                    speed,
                    &tokens_so_far[win_start..win_end],
                    line_ids,
                    seed.wrapping_add(chunk_idx.wrapping_mul(31)),
                )?;
                vits_total += t.elapsed();
                chunk_idx += 1;

                let skip_tokens = emitted_tokens - win_start;
                let boundary = if skip_tokens == 0 {
                    0
                } else {
                    (frames_for(skip_tokens, speed) * SAMPLES_PER_FRAME).min(decoded.len())
                };
                let slice_start = boundary.saturating_sub(prev_tail.len());
                let slice_end = (frames_for(target_end - win_start, speed) * SAMPLES_PER_FRAME)
                    .min(decoded.len())
                    .max(slice_start);
                let mut chunk = decoded[slice_start..slice_end].to_vec();

                if !prev_tail.is_empty() {
                    crossfade_head(&prev_tail, &mut chunk);
                }
                // Hold back a 20 ms tail for phase-aligned overlap-add into the next chunk.
                let hold = STREAM_FADE_SAMPLES.min(chunk.len() / 4);
                prev_tail = chunk.split_off(chunk.len() - hold);

                if !chunk.is_empty() {
                    if first_audio.is_zero() {
                        *first_audio = t0.elapsed();
                    }
                    piece_audio.extend_from_slice(&chunk);
                    all_audio.extend_from_slice(&chunk);
                    each(&Fragment {
                        audio: chunk,
                        ..Fragment::default()
                    });
                }
                emitted_tokens = target_end;
                Ok(())
            },
        )?;
        stop.check()?;

        // Decode either the entire short sentence or the remaining tail cleanly.
        let mut tail_audio = if emitted_tokens == 0 {
            let t = Instant::now();
            let a = vocode_with(vits, cfg, voice, device, speed, &made.tokens, line_ids, seed)?;
            vits_total += t.elapsed();
            a
        } else if emitted_tokens < made.tokens.len() {
            let win_start = emitted_tokens.saturating_sub(STREAM_LEFT_CTX);
            let t = Instant::now();
            let decoded = vocode_with(
                vits,
                cfg,
                voice,
                device,
                speed,
                &made.tokens[win_start..],
                line_ids,
                seed.wrapping_add(chunk_idx.wrapping_mul(31)),
            )?;
            vits_total += t.elapsed();
            let skip_tokens = emitted_tokens - win_start;
            let boundary = (frames_for(skip_tokens, speed) * SAMPLES_PER_FRAME).min(decoded.len());
            let slice_start = boundary.saturating_sub(prev_tail.len());
            let mut chunk = decoded[slice_start..].to_vec();
            if !prev_tail.is_empty() {
                crossfade_head(&prev_tail, &mut chunk);
                prev_tail.clear();
            }
            chunk
        } else {
            std::mem::take(&mut prev_tail)
        };
        stop.check()?;
        tail_audio.resize(tail_audio.len() + pause, 0.0);
        if first_audio.is_zero() {
            *first_audio = t0.elapsed();
        }
        piece_audio.extend_from_slice(&tail_audio);
        all_audio.extend_from_slice(&tail_audio);
        each(&Fragment {
            audio: tail_audio,
            cut: made.cut,
            ..Fragment::default()
        });

        Ok(Fragment {
            audio: piece_audio,
            phones,
            tokens: made.tokens,
            cut: made.cut,
            text_time,
            prefill_time: made.prefill,
            step_times: made.steps,
            vits_time: vits_total,
        })
    }

    /// Says a short line that nobody hears, so that the first real one does not wait for what a device does once.
    /// On DirectML, also warms up the common fixed-shape VITS decoder buckets so the first real line never stalls.
    /// Gives the seconds of work it took for a second of speech.
    pub fn warm_up(&mut self, stop: &Stop) -> Result<f64> {
        let cost = self.say_warm_up(stop)?.cost();
        if matches!(self.device, Device::DirectMl | Device::DirectMlSoftware) {
            let dummy_phones = vec![0i64; VITS_PHONE_BUCKETS[0]];
            let warm_buckets: &[usize] = if self.settings.stream_chunk_tokens.is_some() {
                &VITS_CODE_BUCKETS[..1]
            } else {
                &VITS_CODE_BUCKETS[..2]
            };
            for &bucket in warm_buckets {
                if stop.check().is_err() {
                    break;
                }
                let dummy_codes = vec![0i64; bucket];
                let _ = vocode_with(
                    &mut self.vits,
                    &self.cfg,
                    &self.voice,
                    self.device,
                    self.settings.speed,
                    &dummy_codes,
                    &dummy_phones,
                    0,
                );
            }
        }
        Ok(cost)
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
        vocode_with(
            &mut self.vits,
            &self.cfg,
            &self.voice,
            self.device,
            self.settings.speed,
            tokens,
            line_ids,
            seed,
        )
    }
}

/// Smallest bucket `>= len`, or `len` itself when larger than every bucket.
fn bucket_for(len: usize, buckets: &[usize]) -> usize {
    buckets.iter().copied().find(|&b| b >= len).unwrap_or(len)
}

/// Smooth raised-cosine Hann crossfade blending `prev_tail` into the start of `chunk`.
fn crossfade_head(prev_tail: &[f32], chunk: &mut [f32]) {
    let n = prev_tail.len().min(chunk.len());
    if n == 0 {
        return;
    }
    let denom = n as f32;
    for i in 0..n {
        let w = 0.5 * (1.0 - (std::f32::consts::PI * (i as f32 + 0.5) / denom).cos());
        chunk[i] = prev_tail[i] * (1.0 - w) + chunk[i] * w;
    }
}

#[allow(clippy::too_many_arguments)]
fn vocode_with(
    vits: &mut Session,
    cfg: &SovitsConfig,
    voice: &Voice,
    device: Device,
    speed: f32,
    tokens: &[i64],
    line_ids: &[i64],
    seed: u64,
) -> Result<Vec<f32>> {
    if !(0.5..=2.0).contains(&speed) {
        return Err(Error::Format(format!("the speed is {speed}: it can be 0.5 to 2")));
    }
    let real_frames = frames_for(tokens.len(), speed);
    let use_buckets = matches!(device, Device::DirectMl | Device::DirectMlSoftware)
        && !tokens.is_empty()
        && tokens.len() <= VITS_CODE_BUCKETS[VITS_CODE_BUCKETS.len() - 1]
        && line_ids.len() <= VITS_PHONE_BUCKETS[VITS_PHONE_BUCKETS.len() - 1];

    let padded_codes: Vec<i64>;
    let padded_phones: Vec<i64>;
    let (codes_slice, phones_slice, frames) = if use_buckets {
        let t_pad = bucket_for(tokens.len(), &VITS_CODE_BUCKETS);
        let n_pad = bucket_for(line_ids.len(), &VITS_PHONE_BUCKETS);
        padded_codes = if t_pad == tokens.len() {
            tokens.to_vec()
        } else {
            let mut v = Vec::with_capacity(t_pad);
            v.extend_from_slice(tokens);
            v.resize(t_pad, *tokens.last().unwrap_or(&0));
            v
        };
        padded_phones = if n_pad == line_ids.len() {
            line_ids.to_vec()
        } else {
            let mut v = Vec::with_capacity(n_pad);
            v.extend_from_slice(line_ids);
            v.resize(n_pad, 0);
            v
        };
        (
            padded_codes.as_slice(),
            padded_phones.as_slice(),
            frames_for(t_pad, speed),
        )
    } else {
        (tokens, line_ids, real_frames)
    };

    let channels = cfg.inter_channels;
    let n = channels * frames;
    let mut noise = torch_randn(seed, n.max(16)); // PyTorch draws fewer than 16 another way
    noise.truncate(n);
    let ge = &voice.ge;
    let outputs = vits.run(ort::inputs![
        "codes" => TensorRef::from_array_view(([1, codes_slice.len()], codes_slice))?,
        "phones" => TensorRef::from_array_view(([1, phones_slice.len()], phones_slice))?,
        "ge" => TensorRef::from_array_view(([1, ge.len(), 1], &ge[..]))?,
        "noise" => TensorRef::from_array_view(([1, channels, frames], &noise[..]))?,
        "noise_scale" => Tensor::from_array(((), vec![cfg.noise_scale]))?,
    ])?;
    let mut audio = f32_out(&outputs, "audio")?.1;
    if use_buckets {
        let keep = (real_frames * SAMPLES_PER_FRAME).min(audio.len());
        audio.truncate(keep);
    }
    if audio.iter().any(|s| !s.is_finite()) {
        return Err(Error::Runtime("the decoder gave samples that are not numbers".into()));
    }
    let peak = audio.iter().fold(0f32, |m, &s| m.max(s.abs()));
    if peak > 1.0 {
        audio.iter_mut().for_each(|s| *s /= peak);
    }
    Ok(audio)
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

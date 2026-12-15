//! The engine: upstream's `get_tts_wav` for one English line, with the graphs from the export tool.
//!
//! Load: the reference clip through HuBERT and the SoVITS quantizer (the semantic prompt), and through the
//! speaker-verification model and the SoVITS reference encoder (the voice embedding `ge`); those four graphs
//! are closed again once the clip is encoded. A line: the English front end, the text-to-semantic GPT (one
//! prefill over the clip's and the line's phonemes and the prompt, then one decode step per 40 ms token with
//! the key-value cache handed from step to step inside ONNX Runtime), then the SoVITS decoder to 32 kHz audio.

use std::path::Path;
use std::time::{Duration, Instant};

use kafka_lux::dsp::{read_wav, resample};
use kafka_lux::engine::{candidates, output, runtime, session};
use kafka_lux::noise::torch_randn;
use ort::session::Session;
use ort::value::{DynValue, Tensor, TensorRef};

use crate::config::{LINE_GRAPHS, SovitsConfig, VOICE_GRAPHS};
use crate::dsp::{kaldi_fbank, resample_kaiser_best, spectrogram};
use crate::sampler::{Sampler, Sampling};
use crate::text::{FrontEnd, Phones, Split, with_stop};
use crate::{Device, EngineOptions, Error, Result};

/// The most decode steps upstream takes for one line (`range(1500)`).
const MAX_STEPS: usize = 1500;
/// Upstream bars the end token for the first 11 steps (at least 0.4 s of speech).
const MIN_STEPS: usize = 11;

/// How a line is said. The default is the owner's locked GPT-SoVITS v2 Pro settings (api_v2): top_k 15,
/// top_p 0.85, temperature 0.85, repetition penalty 1.35, speed 0.95, "cut3", 0.3 s between fragments.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    pub sampling: Sampling,
    /// Upstream's `speed_factor`: the decoder stretches the line's frames by 1 / speed.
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
            split: Split::Ideographic,
            fragment_interval: 0.3,
        }
    }
}

/// One fragment as it is made: its audio (with the pause after it) and what it took.
#[derive(Debug, Clone)]
pub struct Fragment {
    pub audio: Vec<f32>,
    pub phones: Phones,
    pub tokens: Vec<i64>,
    pub text_time: Duration,
    pub prefill_time: Duration,
    pub decode_time: Duration,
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

    pub fn tokens(&self) -> usize {
        self.fragments.iter().map(|f| f.tokens.len()).sum()
    }

    pub fn sum(&self, f: impl Fn(&Fragment) -> Duration) -> Duration {
        self.fragments.iter().map(f).sum()
    }
}

/// The reference clips, encoded once: the primary clip gives the GPT's prompt and is the transcript's;
/// the auxiliary clips only add to the voice embedding (upstream's `aux_ref_audio_paths`).
#[derive(Debug, Clone)]
pub struct Reference {
    /// The primary clip at 16 kHz (resampy kaiser_best), before the 0.3 s of silence HuBERT also hears.
    /// This and the other clip features are empty when the voice came from a file.
    pub wav16k: Vec<f32>,
    /// Semantic tokens of the primary clip: the GPT's prompt.
    pub prompt: Vec<i64>,
    /// The primary clip's (filter_length / 2 + 1, frames) spectrogram at 32 kHz.
    pub refer: Vec<f32>,
    pub refer_frames: usize,
    /// The primary clip's Kaldi filterbank at 16 kHz (frames, 80).
    pub fbank: Vec<f32>,
    pub sv_emb: Vec<f32>,
    /// The voice embedding the decoder is conditioned on, (1, gin, 1): the mean over the primary and the
    /// auxiliary clips, as `SynthesizerTrn.decode` averages a list of references.
    pub ge: Vec<f32>,
    pub clips: usize,
    /// The primary clip's transcript.
    pub transcript: String,
    /// The transcript's phoneme ids.
    pub ids: Vec<i64>,
}

pub struct SovitsEngine {
    prefill: Session,
    decode: Session,
    vits: Session,
    cfg: SovitsConfig,
    front: FrontEnd,
    reference: Reference,
    device: Device,
    pub settings: Settings,
    seed: Option<u64>,
    lines: u64,
}

/// `voice.json`.
#[derive(serde::Serialize, serde::Deserialize)]
struct VoiceFile {
    format: u32,
    transcript: String,
    clips: usize,
    prompt: Vec<i64>,
    ge: Vec<f32>,
}

/// The named graphs on the first device the provider choice allows (int8 GPT graphs when asked for and
/// exported).
fn open(model_dir: &Path, cfg: &SovitsConfig, graphs: &[&str], opts: &EngineOptions) -> Result<(Vec<Session>, Device)> {
    let env = runtime(opts.runtime.as_deref())?;
    let file = |name: &str| {
        let q = model_dir.join(format!("{name}{}.onnx", cfg.int8_suffix));
        if opts.int8 && !cfg.int8_suffix.is_empty() && name.starts_with("t2s") && q.is_file() {
            q
        } else {
            model_dir.join(format!("{name}.onnx"))
        }
    };
    let mut last_err = None;
    for &device in candidates(opts.provider) {
        let built = graphs
            .iter()
            .map(|g| session(&env, &file(g), device, opts.threads))
            .collect::<Result<Vec<_>>>();
        match built {
            Ok(sessions) => return Ok((sessions, device)),
            Err(e @ Error::Format(_)) => return Err(e),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| Error::Runtime("no execution provider".into())))
}

fn f32_out(outputs: &ort::session::SessionOutputs<'_>, name: &str) -> Result<(Vec<i64>, Vec<f32>)> {
    let (shape, data) = output(outputs, name)?;
    Ok((shape.to_vec(), data.to_vec()))
}

fn take(outputs: &mut ort::session::SessionOutputs<'_>, name: &str) -> Result<DynValue> {
    outputs
        .remove(name)
        .ok_or_else(|| Error::Format(format!("the graph has no output named {name:?}")))
}

impl SovitsEngine {
    /// Loads the graphs from `model_dir` and encodes the reference clip, whose exact transcript is
    /// `ref_text` (upstream refuses a clip outside 3 to 10 s), and any auxiliary clips, in order. The four
    /// graphs that read the clips are closed again once they are encoded; [`SovitsEngine::save_voice`] keeps
    /// the result so later loads need neither the clips nor those graphs.
    pub fn load(
        model_dir: &Path,
        ref_wav: &Path,
        ref_text: &str,
        aux: &[std::path::PathBuf],
        opts: &EngineOptions,
    ) -> Result<Self> {
        let (cfg, front) = (SovitsConfig::load(model_dir)?, FrontEnd::load(model_dir)?);
        if ref_text.trim().is_empty() {
            return Err(Error::Format("the reference clip's transcript is empty".into()));
        }
        let wav = read_wav(ref_wav)?;
        let aux: Vec<_> = aux.iter().map(|p| read_wav(p)).collect::<Result<_>>()?;
        let graphs: Vec<&str> = VOICE_GRAPHS.iter().chain(LINE_GRAPHS.iter()).copied().collect();
        let (sessions, device) = open(model_dir, &cfg, &graphs, opts)?;
        let mut it = sessions.into_iter();
        let mut next = || it.next().expect("one session per graph");
        let (mut hubert, mut vq, mut sv, mut ref_ge) = (next(), next(), next(), next());
        let (prefill, decode, vits) = (next(), next(), next());
        let transcript = ref_text.trim().to_string();
        let ids = front.phones(&with_stop(&transcript)).ids;
        let reference = encode_reference(
            &cfg,
            &wav,
            &aux,
            ids,
            transcript,
            &mut hubert,
            &mut vq,
            &mut sv,
            &mut ref_ge,
        )?;
        Self::assemble(prefill, decode, vits, cfg, front, reference, device, opts)
    }

    /// Loads only the three graphs a line needs and the voice from a file [`SovitsEngine::save_voice`]
    /// wrote (`voice.json` beside the graphs, by default): no HuBERT, no speaker model, no clips.
    pub fn load_voice(model_dir: &Path, voice: &Path, opts: &EngineOptions) -> Result<Self> {
        let (cfg, front) = (SovitsConfig::load(model_dir)?, FrontEnd::load(model_dir)?);
        let v: VoiceFile = serde_json::from_str(&crate::read_text(voice)?)
            .map_err(|e| Error::Format(format!("{}: {e}", voice.display())))?;
        if v.format != 1 {
            return Err(Error::Format(format!(
                "{} has format {} (this build reads 1)",
                voice.display(),
                v.format
            )));
        }
        if v.ge.len() != cfg.gin_channels || v.prompt.is_empty() || v.transcript.trim().is_empty() {
            return Err(Error::Format(format!("{} does not fit this model", voice.display())));
        }
        if v.prompt.iter().any(|&t| t < 0 || t as usize >= cfg.eos()) {
            return Err(Error::Format(format!(
                "{} has a token outside the vocabulary",
                voice.display()
            )));
        }
        let (sessions, device) = open(model_dir, &cfg, &LINE_GRAPHS, opts)?;
        let mut it = sessions.into_iter();
        let mut next = || it.next().expect("one session per graph");
        let (prefill, decode, vits) = (next(), next(), next());
        let ids = front.phones(&with_stop(v.transcript.trim())).ids;
        let reference = Reference {
            wav16k: Vec::new(),
            prompt: v.prompt,
            refer: Vec::new(),
            refer_frames: 0,
            fbank: Vec::new(),
            sv_emb: Vec::new(),
            ge: v.ge,
            clips: v.clips,
            transcript: v.transcript,
            ids,
        };
        Self::assemble(prefill, decode, vits, cfg, front, reference, device, opts)
    }

    /// Writes the encoded voice (the primary clip's semantic prompt and transcript, and the voice embedding
    /// over every clip) for [`SovitsEngine::load_voice`].
    pub fn save_voice(&self, path: &Path) -> Result<()> {
        let r = &self.reference;
        let v = VoiceFile {
            format: 1,
            transcript: r.transcript.clone(),
            clips: r.clips,
            prompt: r.prompt.clone(),
            ge: r.ge.clone(),
        };
        let text = serde_json::to_string(&v).map_err(|e| Error::Format(e.to_string()))?;
        std::fs::write(path, text).map_err(|e| Error::Io(format!("cannot write {}", path.display()), e))
    }

    #[allow(clippy::too_many_arguments)]
    fn assemble(
        prefill: Session,
        decode: Session,
        vits: Session,
        cfg: SovitsConfig,
        front: FrontEnd,
        reference: Reference,
        device: Device,
        opts: &EngineOptions,
    ) -> Result<Self> {
        Ok(SovitsEngine {
            prefill,
            decode,
            vits,
            cfg,
            front,
            reference,
            device,
            settings: Settings::default(),
            seed: opts.seed,
            lines: 0,
        })
    }

    pub fn device(&self) -> Device {
        self.device
    }

    pub fn config(&self) -> &SovitsConfig {
        &self.cfg
    }

    pub fn reference(&self) -> &Reference {
        &self.reference
    }

    pub fn front_end(&self) -> &FrontEnd {
        &self.front
    }

    /// One line of text to audio, fragment by fragment.
    pub fn say(&mut self, text: &str) -> Result<Synthesis> {
        self.say_streaming(text, &mut |_| {})
    }

    /// [`SovitsEngine::say`], handing each fragment to `each` as soon as it is made, so playback can start
    /// after the first.
    pub fn say_streaming(&mut self, text: &str, each: &mut dyn FnMut(&Fragment)) -> Result<Synthesis> {
        let t0 = Instant::now();
        let seed = self.line_seed();
        let pause = (self.settings.fragment_interval.max(0.0) * self.cfg.sample_rate as f32) as usize;
        let mut out = Synthesis {
            sample_rate: self.cfg.sample_rate,
            ..Synthesis::default()
        };
        for (i, piece) in crate::text::fragments(text, self.settings.split).iter().enumerate() {
            let t = Instant::now();
            let phones = self.front.phones(piece);
            let text_time = t.elapsed();
            if phones.norm.trim().is_empty() {
                continue;
            }
            let seed = seed.wrapping_add(i as u64);
            let (tokens, prefill_time, decode_time) = self.generate(&phones.ids, seed)?;
            let t = Instant::now();
            let mut audio = self.vocode(&tokens, &phones.ids, None, seed)?;
            let vits_time = t.elapsed();
            audio.resize(audio.len() + pause, 0.0);
            let fragment = Fragment {
                audio,
                phones,
                tokens,
                text_time,
                prefill_time,
                decode_time,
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
            return Err(Error::Format("nothing to say in this line".into()));
        }
        out.elapsed = t0.elapsed();
        Ok(out)
    }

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

    /// `Text2SemanticDecoder.infer_panel_naive` for the clip's and the line's phonemes: the line's semantic
    /// tokens, and the time of the prefill and of the decode steps.
    pub fn generate(&mut self, line_ids: &[i64], seed: u64) -> Result<(Vec<i64>, Duration, Duration)> {
        let mut all = self.reference.ids.clone();
        all.extend_from_slice(line_ids);
        let prompt = &self.reference.prompt;
        let p = prompt.len();
        let vocab = self.cfg.vocab;
        let eos = self.cfg.eos();
        let early_stop = 50 * self.cfg.max_sec;
        let mut sampler = Sampler::new(seed, vocab);

        let t0 = Instant::now();
        let mut outputs = self.prefill.run(ort::inputs![
            "phones" => TensorRef::from_array_view(([1usize, all.len()], &all[..]))?,
            "prompt" => TensorRef::from_array_view(([1usize, p], &prompt[..]))?,
        ])?;
        let (_, mut logits) = f32_out(&outputs, "logits")?;
        let mut k = take(&mut outputs, "k")?;
        let mut v = take(&mut outputs, "v")?;
        drop(outputs);
        let prefill_time = t0.elapsed();

        let t1 = Instant::now();
        let mut y: Vec<i64> = prompt.clone();
        let mut idx = 0;
        while idx < MAX_STEPS {
            if idx > 0 {
                let token = [*y.last().unwrap_or(&0)];
                let position = [(p + idx - 1) as i64];
                let mut outputs = self.decode.run(ort::inputs![
                    "token" => TensorRef::from_array_view(([1usize, 1], &token[..]))?,
                    "position" => TensorRef::from_array_view(([1usize], &position[..]))?,
                    "k" => &k,
                    "v" => &v,
                ])?;
                logits = f32_out(&outputs, "logits")?.1;
                let (k2, v2) = (take(&mut outputs, "k_out")?, take(&mut outputs, "v_out")?);
                drop(outputs);
                (k, v) = (k2, v2);
            }
            if logits.len() != vocab {
                return Err(Error::Runtime(format!(
                    "logits have {} values, want {vocab}",
                    logits.len()
                )));
            }
            let live = if idx < MIN_STEPS { vocab - 1 } else { vocab };
            let slice = &mut logits[..live];
            let token = sampler.sample(slice, &y, &self.settings.sampling);
            // The arg max after the repetition penalty (the only change upstream makes in place).
            let argmax = (0..live).fold(0, |b, i| if slice[i] > slice[b] { i } else { b });
            y.push(token as i64);
            let mut stop = y.len() - p > early_stop;
            if argmax == eos || token == eos {
                y.pop();
                stop = true;
            }
            if idx == MAX_STEPS - 1 {
                stop = true;
            }
            if stop {
                break;
            }
            idx += 1;
        }
        let decode_time = t1.elapsed();
        // The caller's `pred_semantic[:, -idx:]`.
        let tokens = y[y.len() - idx.min(y.len() - p)..].to_vec();
        if tokens.is_empty() {
            return Err(Error::Runtime("the model said nothing for this line".into()));
        }
        Ok((tokens, prefill_time, decode_time))
    }

    /// `SynthesizerTrn.decode` for semantic tokens and the line's phoneme ids: 32 kHz audio. The decoder's
    /// frames are 2 a token, stretched to `int(2 * tokens / speed) + 1` when the speed is not 1; `noise`
    /// replaces the seeded draw of `torch.randn` (1, inter_channels, frames) when given.
    pub fn vocode(&mut self, tokens: &[i64], line_ids: &[i64], noise: Option<&[f32]>, seed: u64) -> Result<Vec<f32>> {
        let t = tokens.len();
        let frames = frames_for(t, self.settings.speed);
        let n = self.cfg.inter_channels * frames;
        let noise = match noise {
            Some(v) if v.len() == n => v.to_vec(),
            Some(v) => return Err(Error::Format(format!("noise has {} values, want {n}", v.len()))),
            None => torch_randn(seed, n.max(16))[..n].to_vec(),
        };
        let ge = &self.reference.ge;
        let outputs = self.vits.run(ort::inputs![
            "codes" => TensorRef::from_array_view(([1usize, 1, t], tokens))?,
            "phones" => TensorRef::from_array_view(([1usize, line_ids.len()], line_ids))?,
            "ge" => TensorRef::from_array_view(([1usize, ge.len(), 1], &ge[..]))?,
            "noise" => TensorRef::from_array_view(([1usize, self.cfg.inter_channels, frames], &noise[..]))?,
            "noise_scale" => Tensor::from_array(((), vec![self.cfg.noise_scale]))?,
        ])?;
        let (_, mut audio) = f32_out(&outputs, "audio")?;
        let peak = audio.iter().fold(0f32, |m, &s| m.max(s.abs()));
        if peak > 1.0 {
            audio.iter_mut().for_each(|s| *s /= peak);
        }
        Ok(audio)
    }
}

/// The decoder's frame count for `tokens` at `speed` (TextEncoder's interpolation).
pub fn frames_for(tokens: usize, speed: f32) -> usize {
    if speed == 1.0 {
        2 * tokens
    } else {
        (2.0 * tokens as f64 / speed as f64) as usize + 1
    }
}

struct Clip {
    refer: Vec<f32>,
    refer_frames: usize,
    fbank: Vec<f32>,
    sv_emb: Vec<f32>,
    ge: Vec<f32>,
}

/// One clip's spectrogram, speaker embedding and voice embedding (`TTS._get_ref_spec` and `get_ge`).
fn clip_ge(cfg: &SovitsConfig, wav: &kafka_lux::dsp::Wav, sv: &mut Session, ref_ge: &mut Session) -> Result<Clip> {
    let mut a32 = resample(&wav.samples, wav.sample_rate, cfg.sample_rate);
    let peak = a32.iter().fold(0f32, |m, &s| m.max(s.abs()));
    if peak > 1.0 {
        let d = peak.min(2.0);
        a32.iter_mut().for_each(|s| *s /= d);
    }
    let (refer, refer_frames) = spectrogram(&a32, cfg.filter_length, cfg.hop_length, cfg.win_length);
    let bins = cfg.filter_length / 2 + 1;
    let a16 = resample(&a32, cfg.sample_rate, 16000);
    let (fbank, frames) = kaldi_fbank(&a16);
    if frames == 0 || refer_frames == 0 {
        return Err(Error::Format("a reference clip is too short".into()));
    }
    let outputs = sv.run(ort::inputs![
        "fbank" => TensorRef::from_array_view(([1usize, frames, 80], &fbank[..]))?,
    ])?;
    let (_, sv_emb) = f32_out(&outputs, "sv_emb")?;
    drop(outputs);
    let outputs = ref_ge.run(ort::inputs![
        "refer" => TensorRef::from_array_view(([1usize, bins, refer_frames], &refer[..]))?,
        "sv_emb" => TensorRef::from_array_view(([1usize, sv_emb.len()], &sv_emb[..]))?,
    ])?;
    let (_, ge) = f32_out(&outputs, "ge")?;
    Ok(Clip {
        refer,
        refer_frames,
        fbank,
        sv_emb,
        ge,
    })
}

#[allow(clippy::too_many_arguments)]
fn encode_reference(
    cfg: &SovitsConfig,
    wav: &kafka_lux::dsp::Wav,
    aux: &[kafka_lux::dsp::Wav],
    ids: Vec<i64>,
    transcript: String,
    hubert: &mut Session,
    vq: &mut Session,
    sv: &mut Session,
    ref_ge: &mut Session,
) -> Result<Reference> {
    let sr = wav.sample_rate;
    // get_tts_wav: resampy to 16 kHz, 3 to 10 s, then 0.3 s of the model rate's silence (9600 samples).
    let wav16k = resample_kaiser_best(&wav.samples, sr, 16000);
    if !(48_000..=160_000).contains(&wav16k.len()) {
        return Err(Error::Format(format!(
            "the reference clip is {:.2} s: GPT-SoVITS wants 3 to 10 s",
            wav16k.len() as f64 / 16000.0
        )));
    }
    let mut padded = wav16k.clone();
    padded.resize(wav16k.len() + (cfg.sample_rate as f64 * 0.3) as usize, 0.0);
    let outputs = hubert.run(ort::inputs![
        "wav16k" => TensorRef::from_array_view(([1usize, padded.len()], &padded[..]))?,
    ])?;
    let (shape, ssl) = f32_out(&outputs, "ssl")?;
    drop(outputs);
    let shape: Vec<usize> = shape.iter().map(|&d| d as usize).collect();
    let outputs = vq.run(ort::inputs!["ssl" => TensorRef::from_array_view((shape, &ssl[..]))?])?;
    let prompt = {
        let v = outputs
            .get("codes")
            .ok_or_else(|| Error::Format("vq_encode has no codes".into()))?;
        v.try_extract_tensor::<i64>()?.1.to_vec()
    };
    drop(outputs);

    // get_spepc / _get_ref_spec for the primary clip, then each auxiliary clip; the decoder averages them.
    let Clip {
        refer,
        refer_frames,
        fbank,
        sv_emb,
        mut ge,
    } = clip_ge(cfg, wav, sv, ref_ge)?;
    for clip in aux {
        let g = clip_ge(cfg, clip, sv, ref_ge)?.ge;
        ge.iter_mut().zip(&g).for_each(|(a, b)| *a += b);
    }
    let clips = 1 + aux.len();
    ge.iter_mut().for_each(|v| *v /= clips as f32);
    if ge.len() != cfg.gin_channels {
        return Err(Error::Runtime(format!(
            "ge has {} values, want {}",
            ge.len(),
            cfg.gin_channels
        )));
    }
    Ok(Reference {
        wav16k,
        prompt,
        refer,
        refer_frames,
        fbank,
        sv_emb,
        ge,
        clips,
        transcript,
        ids,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_follow_upstreams_interpolation() {
        assert_eq!(frames_for(50, 1.0), 100);
        // int(100 / 0.95) + 1
        assert_eq!(frames_for(50, 0.95), 106);
    }

    #[test]
    fn a_missing_folder_is_a_clear_error() {
        let e = SovitsEngine::load(
            Path::new("/nonexistent"),
            Path::new("/x.wav"),
            "hi",
            &[],
            &EngineOptions::default(),
        );
        assert!(matches!(e, Err(Error::Io(..))), "{:?}", e.err());
    }
}

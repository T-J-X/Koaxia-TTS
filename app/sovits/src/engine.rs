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

use crate::config::{GRAPHS, SovitsConfig};
use crate::dsp::{kaldi_fbank, resample_kaiser_best, spectrogram};
use crate::sampler::{Sampler, Sampling};
use crate::text::{FrontEnd, Phones, with_stop};
use crate::{Device, EngineOptions, Error, Result};

/// The most decode steps upstream takes for one line (`range(1500)`).
const MAX_STEPS: usize = 1500;
/// Upstream bars the end token for the first 11 steps (at least 0.4 s of speech).
const MIN_STEPS: usize = 11;

/// One spoken line.
#[derive(Debug, Clone)]
pub struct Synthesis {
    /// Mono at the model's rate (32 kHz), -1..1.
    pub audio: Vec<f32>,
    pub sample_rate: u32,
    pub phones: Phones,
    /// Semantic tokens (25 a second).
    pub tokens: Vec<i64>,
    pub text_time: Duration,
    pub prefill_time: Duration,
    pub decode_time: Duration,
    pub vits_time: Duration,
}

impl Synthesis {
    pub fn seconds(&self) -> f64 {
        self.audio.len() as f64 / self.sample_rate as f64
    }

    pub fn elapsed(&self) -> Duration {
        self.text_time + self.prefill_time + self.decode_time + self.vits_time
    }

    /// Seconds of speech per second of work; 1 / real-time factor.
    pub fn speed(&self) -> f64 {
        self.seconds() / self.elapsed().as_secs_f64().max(1e-6)
    }
}

/// The reference clip, encoded once.
#[derive(Debug, Clone)]
pub struct Reference {
    /// The clip at 16 kHz (resampy kaiser_best), before the 0.3 s of silence HuBERT also hears.
    pub wav16k: Vec<f32>,
    /// Semantic tokens of the clip: the GPT's prompt.
    pub prompt: Vec<i64>,
    /// (filter_length / 2 + 1, frames) at 32 kHz.
    pub refer: Vec<f32>,
    pub refer_frames: usize,
    /// Kaldi filterbank of the clip at 16 kHz (frames, 80).
    pub fbank: Vec<f32>,
    pub sv_emb: Vec<f32>,
    /// The voice embedding the decoder is conditioned on, (1, gin, 1).
    pub ge: Vec<f32>,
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
    pub sampling: Sampling,
    seed: Option<u64>,
    lines: u64,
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
    /// `ref_text` (upstream refuses a clip outside 3 to 10 s).
    pub fn load(model_dir: &Path, ref_wav: &Path, ref_text: &str, opts: &EngineOptions) -> Result<Self> {
        let cfg = SovitsConfig::load(model_dir)?;
        let front = FrontEnd::load(model_dir)?;
        if ref_text.trim().is_empty() {
            return Err(Error::Format("the reference clip's transcript is empty".into()));
        }
        let wav = read_wav(ref_wav)?;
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
            let built = (|| {
                let mut s = Vec::with_capacity(GRAPHS.len());
                for g in GRAPHS {
                    s.push(session(&env, &file(g), device, opts.threads)?);
                }
                Ok::<_, Error>(s)
            })();
            match built {
                Ok(sessions) => {
                    let mut it = sessions.into_iter();
                    let mut next = || it.next().expect("one session per graph");
                    let (mut hubert, mut vq, mut sv, mut ref_ge) = (next(), next(), next(), next());
                    let (prefill, decode, vits) = (next(), next(), next());
                    let ids = front.phones(&with_stop(ref_text.trim())).ids;
                    let reference = encode_reference(&cfg, &wav, ids, &mut hubert, &mut vq, &mut sv, &mut ref_ge)?;
                    return Ok(SovitsEngine {
                        prefill,
                        decode,
                        vits,
                        cfg,
                        front,
                        reference,
                        device,
                        sampling: Sampling::default(),
                        seed: opts.seed,
                        lines: 0,
                    });
                }
                Err(e @ Error::Format(_)) => return Err(e),
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| Error::Runtime("no execution provider".into())))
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

    /// One line of text to audio.
    pub fn say(&mut self, text: &str) -> Result<Synthesis> {
        let t0 = Instant::now();
        let phones = self.front.phones(&with_stop(text));
        let text_time = t0.elapsed();
        let seed = self.line_seed();
        let (tokens, prefill_time, decode_time) = self.generate(&phones.ids, seed)?;
        let t1 = Instant::now();
        let audio = self.vocode(&tokens, &phones.ids, None, seed)?;
        Ok(Synthesis {
            audio,
            sample_rate: self.cfg.sample_rate,
            phones,
            tokens,
            text_time,
            prefill_time,
            decode_time,
            vits_time: t1.elapsed(),
        })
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
            let token = sampler.sample(slice, &y, &self.sampling);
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

    /// `SynthesizerTrn.decode` for semantic tokens and the line's phoneme ids: 32 kHz audio. `noise` replaces
    /// the seeded draw of `torch.randn` (1, inter_channels, 2 * tokens) when given.
    pub fn vocode(&mut self, tokens: &[i64], line_ids: &[i64], noise: Option<&[f32]>, seed: u64) -> Result<Vec<f32>> {
        let t = tokens.len();
        let n = self.cfg.inter_channels * 2 * t;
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
            "noise" => TensorRef::from_array_view(([1usize, self.cfg.inter_channels, 2 * t], &noise[..]))?,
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

fn encode_reference(
    cfg: &SovitsConfig,
    wav: &kafka_lux::dsp::Wav,
    ids: Vec<i64>,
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

    // get_spepc: torchaudio's resampler to the model rate, the spectrogram, then 16 kHz for the speaker model.
    let mut a32 = resample(&wav.samples, sr, cfg.sample_rate);
    let peak = a32.iter().fold(0f32, |m, &s| m.max(s.abs()));
    if peak > 1.0 {
        let d = peak.min(2.0);
        a32.iter_mut().for_each(|s| *s /= d);
    }
    let (refer, refer_frames) = spectrogram(&a32, cfg.filter_length, cfg.hop_length, cfg.win_length);
    let bins = cfg.filter_length / 2 + 1;
    let a16 = resample(&a32, cfg.sample_rate, 16000);
    let (fbank, frames) = kaldi_fbank(&a16);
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
    Ok(Reference {
        wav16k,
        prompt,
        refer,
        refer_frames,
        fbank,
        sv_emb,
        ge,
        ids,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_folder_is_a_clear_error() {
        let e = SovitsEngine::load(
            Path::new("/nonexistent"),
            Path::new("/x.wav"),
            "hi",
            &EngineOptions::default(),
        );
        assert!(matches!(e, Err(Error::Io(..))), "{:?}", e.err());
    }
}

//! The voice: what the reference clips come to, encoded once.
//!
//! The export tool writes it (`voice.json` beside the graphs), so the engine never runs HuBERT or the speaker
//! model. A folder exported with `--voice-graphs` can also encode new clips here ([`Voice::encode`]), the
//! way upstream's `TTS.set_ref_audio` does.

use std::path::{Path, PathBuf};

use kafka_lux::dsp::{Wav, read_wav, resample};
use ort::session::Session;
use ort::value::TensorRef;
use serde::{Deserialize, Serialize};

use crate::config::{SovitsConfig, VOICE_GRAPHS};
use crate::dsp::{kaldi_fbank, resample_kaiser_best, spectrogram};
use crate::engine::{f32_out, open};
use crate::{EngineOptions, Error, Result};

/// `voice.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Voice {
    pub format: u32,
    /// The exact words of the primary clip.
    pub transcript: String,
    /// How many clips the embedding averages: the primary one and the auxiliary ones.
    pub clips: usize,
    /// The primary clip's semantic tokens: what the GPT continues, so it sets the pace and the delivery.
    pub prompt: Vec<i64>,
    /// The voice embedding the decoder is conditioned on, averaged over the clips: the timbre.
    pub ge: Vec<f32>,
}

impl Voice {
    pub fn read(path: &Path) -> Result<Self> {
        serde_json::from_str(&crate::read_text(path)?)
            .map_err(|e| Error::Format(format!("{} is not a voice file: {e}", path.display())))
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        let text = serde_json::to_string(self).map_err(|e| Error::Format(e.to_string()))?;
        std::fs::write(path, text).map_err(|e| Error::Io(format!("cannot write {}", path.display()), e))
    }

    /// Refuses a voice whose sizes or tokens do not fit this model: the graphs would fail on it, or index out of
    /// their tables. A voice made with other weights of the same version fits, and would have the wrong timbre: a
    /// voice belongs with the graphs it was exported with.
    pub fn check(&self, cfg: &SovitsConfig) -> Result<()> {
        let wrong = if self.format != 1 {
            format!("its format is {} and this build reads 1", self.format)
        } else if self.transcript.trim().is_empty() {
            "it has no transcript".into()
        } else if self.prompt.is_empty() || self.prompt.iter().any(|&t| t < 0 || t >= cfg.eos() as i64) {
            "its tokens are not this model's".into()
        } else if self.ge.len() != cfg.gin_channels || self.ge.iter().any(|v| !v.is_finite()) {
            "its embedding is not this model's".into()
        } else {
            return Ok(());
        };
        Err(Error::Format(format!(
            "the voice file does not fit this model: {wrong}"
        )))
    }

    /// Encodes clips with the folder's four voice graphs, which are closed again before this returns. The
    /// first clip is the primary one, 3 to 10 s, and `transcript` its exact words; the others only add to
    /// the timbre.
    pub fn encode(
        model_dir: &Path,
        cfg: &SovitsConfig,
        clips: &[PathBuf],
        transcript: &str,
        opts: &EngineOptions,
    ) -> Result<Self> {
        if transcript.trim().is_empty() {
            return Err(Error::Format("the reference clip's transcript is empty".into()));
        }
        let clips: Vec<Clip> = clips
            .iter()
            .map(|p| Clip::prepare(&read_wav(p)?, cfg).map_err(|e| Error::Format(format!("{}: {e}", p.display()))))
            .collect::<Result<_>>()?;
        let Some(primary) = clips.first() else {
            return Err(Error::Format("a voice needs a reference clip".into()));
        };
        let seconds = primary.wav16k.len() as f64 / 16000.0;
        if !(3.0..=10.0).contains(&seconds) {
            return Err(Error::Format(format!(
                "the reference clip is {seconds:.2} s: GPT-SoVITS wants 3 to 10 s"
            )));
        }
        let (sessions, _) = open(model_dir, &VOICE_GRAPHS, opts)?;
        let [mut hubert, mut vq, mut sv, mut ref_ge] =
            <[Session; 4]>::try_from(sessions).map_err(|_| Error::Runtime("not four voice graphs".into()))?;

        let heard = primary.heard(cfg);
        let outputs = hubert.run(ort::inputs![
            "wav16k" => TensorRef::from_array_view(([1, heard.len()], &heard[..]))?,
        ])?;
        let (shape, ssl) = f32_out(&outputs, "ssl")?;
        drop(outputs);
        let outputs = vq.run(ort::inputs!["ssl" => TensorRef::from_array_view((shape, &ssl[..]))?])?;
        let prompt = outputs
            .get("codes")
            .ok_or_else(|| Error::Format("vq_encode.onnx gives no codes".into()))?
            .try_extract_tensor::<i64>()?
            .1
            .to_vec();
        drop(outputs);

        let mut ge = vec![0f32; cfg.gin_channels];
        for clip in &clips {
            let outputs = sv.run(ort::inputs![
                "fbank" => TensorRef::from_array_view(([1, clip.fbank.len() / 80, 80], &clip.fbank[..]))?,
            ])?;
            let speaker = f32_out(&outputs, "sv_emb")?.1;
            drop(outputs);
            let bins = cfg.filter_length / 2 + 1;
            let outputs = ref_ge.run(ort::inputs![
                "refer" => TensorRef::from_array_view(([1, bins, clip.refer.len() / bins], &clip.refer[..]))?,
                "sv_emb" => TensorRef::from_array_view(([1, speaker.len()], &speaker[..]))?,
            ])?;
            let one = f32_out(&outputs, "ge")?.1;
            if one.len() != ge.len() {
                return Err(Error::Format("ref_ge.onnx does not fit sovits-onnx.json".into()));
            }
            ge.iter_mut().zip(&one).for_each(|(a, b)| *a += b / clips.len() as f32);
        }
        let voice = Voice {
            format: 1,
            transcript: transcript.trim().to_string(),
            clips: clips.len(),
            prompt,
            ge,
        };
        voice.check(cfg)?;
        Ok(voice)
    }
}

/// A reference clip made ready for the voice graphs, in the numbers upstream computes.
#[derive(Debug, Clone)]
pub struct Clip {
    /// 16 kHz (resampy's `kaiser_best`).
    pub wav16k: Vec<f32>,
    /// The spectrogram at the model's rate, (filter_length / 2 + 1, frames), row by row.
    pub refer: Vec<f32>,
    /// The speaker model's Kaldi filterbank, (frames, 80).
    pub fbank: Vec<f32>,
}

impl Clip {
    /// `TTS._get_ref_spec` and the resampling of `_set_prompt_semantic`.
    pub fn prepare(wav: &Wav, cfg: &SovitsConfig) -> Result<Self> {
        if !(8_000..=192_000).contains(&wav.sample_rate) {
            return Err(Error::Format(format!(
                "the clip says it has {} samples a second",
                wav.sample_rate
            )));
        }
        if wav.samples.iter().any(|s| !s.is_finite()) {
            return Err(Error::Format("the clip has samples that are not numbers".into()));
        }
        let mut full = resample(&wav.samples, wav.sample_rate, cfg.sample_rate);
        let peak = full.iter().fold(0f32, |m, s| m.max(s.abs()));
        if peak > 1.0 {
            full.iter_mut().for_each(|s| *s /= peak.min(2.0));
        }
        let (refer, frames) = spectrogram(&full, cfg.filter_length, cfg.hop_length, cfg.win_length);
        let (fbank, fbank_frames) = kaldi_fbank(&resample(&full, cfg.sample_rate, 16000));
        if frames == 0 || fbank_frames == 0 {
            return Err(Error::Format("the clip is too short".into()));
        }
        Ok(Clip {
            wav16k: resample_kaiser_best(&wav.samples, wav.sample_rate, 16000),
            refer,
            fbank,
        })
    }

    /// What HuBERT hears: the clip at 16 kHz, then as many zeros as 0.3 s of the model's own rate (so 0.6 s).
    fn heard(&self, cfg: &SovitsConfig) -> Vec<f32> {
        let mut heard = self.wav16k.clone();
        heard.resize(heard.len() + (cfg.sample_rate as f64 * 0.3) as usize, 0.0);
        heard
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn cfg() -> SovitsConfig {
        crate::config::tests::v2pro()
    }

    /// A voice that fits the public v2 Pro model's sizes.
    pub fn voice() -> Voice {
        Voice {
            format: 1,
            transcript: "Before I joined".into(),
            clips: 2,
            prompt: vec![3, 1023],
            ge: vec![0.5; 1024],
        }
    }

    #[test]
    fn a_voice_file_reads_back_and_is_checked() {
        let voice = voice();
        let path = std::env::temp_dir().join(format!("kafka-sovits-voice-{}.json", std::process::id()));
        voice.write(&path).unwrap();
        assert_eq!(Voice::read(&path).unwrap(), voice);
        std::fs::remove_file(&path).ok();
        assert!(voice.check(&cfg()).is_ok());
        // The end token (1024), a negative token, another model's embedding, no transcript.
        for bad in [
            Voice {
                prompt: vec![1024],
                ..voice.clone()
            },
            Voice {
                prompt: vec![-1],
                ..voice.clone()
            },
            Voice {
                ge: vec![0.5; 512],
                ..voice.clone()
            },
            Voice {
                transcript: " ".into(),
                ..voice.clone()
            },
            Voice {
                format: 2,
                ..voice.clone()
            },
        ] {
            assert!(matches!(bad.check(&cfg()), Err(Error::Format(_))), "{bad:?}");
        }
        assert!(matches!(
            Voice::read(Path::new("/nonexistent.json")),
            Err(Error::Io(..))
        ));
    }

    #[test]
    fn a_clip_is_prepared_or_refused() {
        let tone = |n: usize| Wav {
            sample_rate: 24000,
            samples: (0..n).map(|i| (i as f32 * 0.05).sin() * 0.4).collect(),
        };
        let clip = Clip::prepare(&tone(4 * 24000), &cfg()).unwrap();
        assert_eq!(clip.wav16k.len(), 64000);
        assert_eq!(clip.refer.len() % 1025, 0);
        assert_eq!(clip.fbank.len() % 80, 0);
        assert_eq!(clip.heard(&cfg()).len(), 64000 + 9600);
        assert!(Clip::prepare(&tone(10), &cfg()).is_err());
        for sample_rate in [0, 100, 4_000_000] {
            let damaged = Wav {
                sample_rate,
                ..tone(4 * 24000)
            };
            assert!(Clip::prepare(&damaged, &cfg()).is_err(), "{sample_rate}");
        }
        let mut bad = tone(4 * 24000);
        bad.samples[7] = f32::NAN;
        assert!(Clip::prepare(&bad, &cfg()).is_err());
    }
}

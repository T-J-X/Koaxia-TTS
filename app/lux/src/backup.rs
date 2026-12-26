//! The CPU model in `server/kafkatts/supervisor.py`'s `PiperFallback.say`.
//! The input and gain rules come from observing the kit's voice through its public API.
//! Phonemisation stays in another process. No Piper or eSpeak code is linked here.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use ort::session::Session;
use ort::value::TensorRef;
use serde::Deserialize;

use crate::{Device, Error, Result, dsp, engine, file_name};

/// One session for the lifetime of the backup process, including its warm-up sentence.
pub struct BackupVoice {
    config: Config,
    session: Session,
}

impl BackupVoice {
    /// `model` is the .onnx file, with its settings in .onnx.json. The worker supplies the
    /// absolute path of the runtime beside the exe, never a search path or a provider choice.
    pub fn load(model: &Path, runtime: &Path) -> Result<Self> {
        if !runtime.is_absolute() {
            return Err(Error::Format("expected the full path of ONNX Runtime".into()));
        }
        let config = Config::load(model)?;
        let env = engine::runtime(Some(runtime))?;
        let session = engine::session(&env, model, Device::Cpu, 2)?;
        Ok(Self { config, session })
    }

    /// Say one sentence of en-us phonemes at the server's speed factor. Returns 24 kHz mono
    /// samples for the server's PCM conversion. An empty helper sentence has no sound.
    pub fn say(&mut self, phonemes: &str, speed: f64) -> Result<Vec<f32>> {
        if phonemes.is_empty() {
            return Ok(Vec::new());
        }
        let ids = self.config.ids(phonemes)?;
        let lengths = [ids.len() as i64];
        let scales = self.config.inference.scales(speed)?;
        let outputs = self.session.run(ort::inputs![
            "input" => TensorRef::from_array_view(([1, ids.len()], &ids[..]))?,
            "input_lengths" => TensorRef::from_array_view(([1], &lengths[..]))?,
            "scales" => TensorRef::from_array_view(([3], &scales[..]))?,
        ])?;
        let (shape, data) = engine::output(&outputs, "output")?;
        // The kit's graph has an extra singleton dimension before the samples.
        let n = data.len() as i64;
        if data.is_empty() || (shape != [1, 1, 1, n] && shape != [1, 1, n]) {
            return Err(Error::Format("expected mono sound from the backup voice".into()));
        }
        sound(data, self.config.audio.sample_rate)
    }
}

#[derive(Deserialize)]
struct Config {
    audio: Audio,
    espeak: Espeak,
    phoneme_type: String,
    num_speakers: usize,
    num_symbols: i64,
    phoneme_id_map: HashMap<String, Vec<i64>>,
    inference: Inference,
}

#[derive(Deserialize)]
struct Audio {
    sample_rate: u32,
}

#[derive(Deserialize)]
struct Espeak {
    voice: String,
}

#[derive(Deserialize)]
struct Inference {
    noise_scale: f32,
    length_scale: f64,
    noise_w: f32,
}

impl Inference {
    fn scales(&self, speed: f64) -> Result<[f32; 3]> {
        // Keep the division in double precision until the model input is assembled.
        let length = (self.length_scale / speed.max(0.4)) as f32;
        let scales = [self.noise_scale, length, self.noise_w];
        if !speed.is_finite() || length <= 0.0 || scales.iter().any(|n| !n.is_finite() || *n < 0.0) {
            return Err(Error::Format("invalid speed or backup voice settings".into()));
        }
        Ok(scales)
    }
}

impl Config {
    fn load(model: &Path) -> Result<Self> {
        let mut name = model.as_os_str().to_owned();
        name.push(".json");
        let path = Path::new(&name);
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .and_then(|file| file.take((1 << 20) + 1).read_to_end(&mut bytes))
            .map_err(|e| Error::Io(format!("cannot read {}", file_name(path)), e))?;
        if bytes.len() > 1 << 20 {
            return Err(Error::Format("backup voice settings are too large".into()));
        }
        let config: Self = serde_json::from_slice(&bytes)
            .map_err(|e| Error::Format(format!("invalid {} at line {}", file_name(path), e.line())))?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        if self.num_speakers != 1 || self.phoneme_type != "espeak" || self.espeak.voice != "en-us" {
            return Err(Error::Format("expected a single-speaker en-us backup voice".into()));
        }
        // A near-coprime, arbitrary rate could make the resampler allocate an enormous filter.
        if !matches!(
            self.audio.sample_rate,
            8_000 | 11_025 | 16_000 | 22_050 | 24_000 | 32_000 | 44_100 | 48_000
        ) {
            return Err(Error::Format("unsupported backup voice sample rate".into()));
        }
        self.inference.scales(1.0)?;
        if self
            .phoneme_id_map
            .values()
            .any(|ids| ids.is_empty() || ids.iter().any(|id| !(0..self.num_symbols).contains(id)))
        {
            return Err(Error::Format("invalid token in backup voice settings".into()));
        }
        // Check the sentence markers and padding before attempting to load the graph.
        self.ids("")?;
        Ok(())
    }

    fn ids(&self, phonemes: &str) -> Result<Vec<i64>> {
        let map = &self.phoneme_id_map;
        let (Some(start), Some(pad), Some(end)) = (map.get("^"), map.get("_"), map.get("$")) else {
            return Err(Error::Format("missing backup voice sentence markers".into()));
        };
        // Attention grows quadratically. A string of digits can expand into thousands
        // of phonemes even after the server has applied its text limit.
        let mut ids = Vec::new();
        let mut append = |tokens: &[i64]| -> Result<()> {
            if ids.len() + tokens.len() + pad.len() + end.len() > 2048 {
                return Err(Error::Format("sentence too long for the backup voice".into()));
            }
            ids.extend_from_slice(tokens);
            ids.extend_from_slice(pad);
            Ok(())
        };
        append(start)?;
        // The helper gives decomposed code points, even for pairs such as oʊ that also have
        // their own table entry. A missing symbol contributes neither a token nor its padding.
        let mut buf = [0; 4];
        for c in phonemes.chars() {
            let symbol: &str = c.encode_utf8(&mut buf);
            if let Some(tokens) = map.get(symbol) {
                append(tokens)?;
            }
        }
        ids.extend_from_slice(end);
        Ok(ids)
    }
}

/// The gain is set on the whole sentence at its original sample rate, before rate conversion.
/// The server clips to the PCM range after conversion, as it does for the other voices.
fn sound(raw: &[f32], rate: u32) -> Result<Vec<f32>> {
    let mut peak = 0.0_f32;
    for x in raw {
        if !x.is_finite() {
            return Err(Error::Format("non-finite sound from the backup voice".into()));
        }
        peak = peak.max(x.abs());
    }
    let samples = if peak < 1e-8 {
        vec![0.0; raw.len()]
    } else {
        raw.iter().map(|x| x / peak).collect()
    };
    Ok(match rate {
        dsp::SAMPLE_RATE => samples,
        22_050 => dsp::resample_backup_22050(&samples),
        _ => dsp::resample(&samples, rate, dsp::SAMPLE_RATE),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kit() -> Config {
        Config::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../piper/en_US-kafka-medium.onnx")).unwrap()
    }

    #[test]
    fn refuses_a_runtime_from_the_search_path() {
        let result = BackupVoice::load(Path::new("voice.onnx"), Path::new("onnxruntime.dll"));
        assert!(matches!(result, Err(Error::Format(_))));
    }

    #[test]
    fn kit_settings_and_inputs_match_the_backup() {
        let c = kit();
        assert_eq!(c.audio.sample_rate, 22_050);
        assert_eq!(c.inference.scales(1.0).unwrap(), [0.667, 1.07, 0.8]);
        assert_eq!(c.inference.scales(1.2).unwrap(), [0.667, 0.89166665, 0.8]);
        assert_eq!(c.inference.scales(0.0).unwrap(), [0.667, 2.675, 0.8]);
        assert!(c.inference.scales(f64::NAN).is_err());
        // "Hello!" as sent by Piper 1.9.0. The oʊ pair is two phonemes.
        assert_eq!(
            c.ids("həlˈoʊ!").unwrap(),
            [1, 0, 20, 0, 59, 0, 24, 0, 120, 0, 27, 0, 100, 0, 4, 0, 2]
        );
        assert_eq!(c.ids("a\u{301} ð").unwrap(), [1, 0, 14, 0, 3, 0, 41, 0, 2]);
    }

    #[test]
    fn markers_tokens_and_pace_come_from_the_voice() {
        let mut c = kit();
        c.phoneme_id_map.insert("^".into(), vec![5, 6]);
        c.phoneme_id_map.insert("_".into(), vec![201, 202]);
        c.phoneme_id_map.insert("a".into(), vec![41, 42]);
        c.phoneme_id_map.insert("$".into(), vec![12, 13]);
        assert_eq!(c.ids("a").unwrap(), [5, 6, 201, 202, 41, 42, 201, 202, 12, 13]);
        c.inference = Inference {
            noise_scale: 0.3,
            length_scale: 0.9,
            noise_w: 0.5,
        };
        assert_eq!(c.inference.scales(2.5).unwrap(), [0.3, 0.36, 0.5]);
    }

    #[test]
    fn refuses_invalid_settings_and_unbounded_model_inputs() {
        let mut c = kit();
        assert!(c.ids(&"a".repeat(1022)).is_ok());
        assert!(c.ids(&"a".repeat(1023)).is_err());
        c.audio.sample_rate = 22_051;
        assert!(c.validate().is_err());
        c.audio.sample_rate = 24_000;
        c.num_speakers = 2;
        assert!(c.validate().is_err());
        c.num_speakers = 1;
        c.phoneme_id_map.insert("_".into(), vec![256]);
        assert!(c.validate().is_err());
        c.phoneme_id_map.remove("_");
        assert!(c.validate().is_err());
    }

    #[test]
    fn normalises_the_sentence_before_resampling() {
        let x = [0.0, -0.04, -0.5, 0.25];
        let expected = [0.0, -0.08, -1.0, 0.5];
        for rate in [8_000, 11_025, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000] {
            assert_eq!(sound(&x, rate).unwrap(), dsp::resample(&expected, rate, 24_000));
            assert_eq!(
                sound(&[1e-10, 0.0], rate).unwrap(),
                dsp::resample(&[0.0; 2], rate, 24_000)
            );
            assert!(sound(&[0.1, f32::NAN], rate).is_err());
            assert!(sound(&[f32::INFINITY], rate).is_err());
        }
    }
}

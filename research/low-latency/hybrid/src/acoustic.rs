//! A voice projection is stable for the model's lifetime. The phoneme
//! encoder and its attention keys/values are stable for one sentence.
//! Only the acoustic graph needs the extra semantic context around a block.
//! Carry its latent frames across calls, before the waveform generator.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use kafka_lux::{
    Device,
    dsp::Resampler,
    engine::{runtime, session},
    noise::{TorchRng, torch_randn},
};
use kafka_sovits::{Settings, Stop, engine::frames_for};
use koaxia_stream::{Output, SAMPLE_RATE};
use ort::{
    session::{Session, SessionInputValue},
    value::{DynValue, Tensor, TensorRef},
};

use crate::{Result, check};

const CHANNELS: usize = 192;
const STRIDE: usize = 640;
const HISTORY: usize = 12; // semantic tokens retained for acoustic attention
pub const FUTURE: usize = 4;
// The first residual stack needs 60 positions and all later layers
// together need another 15. Across the first upsampler and pre-convolution
// that is ceil((60 + 15 + 3) / 10) + 3 input frames on *each* side.
// See wave/crop.py. A short right margin makes an artificial end of speech
// inside the committed waveform, even with a continuous resampler.
const RADIUS: usize = 11;
// At speed 0.95, predict four extra tokens (8 or 9 frames) once per
// sentence. Together with the old three-frame delay this funds the
// right margin without shortening the first packet.
pub const PREROLL: usize = 4;
const MIX: usize = 3; // previous prediction ahead of the acoustic cursor

/// An absolute clock avoids accumulating a rounding error at every block.
fn frame(token: usize) -> usize {
    if token == 0 {
        0
    } else {
        frames_for(token, Settings::default().speed)
    }
}

/// Frame-major draws keep a frame's noise identical wherever it occurs
/// in overlapping windows. Each frame is a multiple of 16 random values.
struct Noise {
    rng: TorchRng,
    start: usize,
    bank: Vec<f32>,
}

impl Noise {
    fn new(seed: u64) -> Self {
        Self {
            rng: TorchRng::new(seed),
            start: 0,
            bank: Vec::new(),
        }
    }

    fn window(&mut self, start: usize, end: usize) -> Result<Vec<f32>> {
        let have = self.start + self.bank.len() / CHANNELS;
        if start < self.start || start > have || end <= start || end < have {
            return Err("invalid noise interval".into());
        }
        self.bank.drain(..(start - self.start) * CHANNELS);
        self.start = start;
        if end > have {
            self.bank.extend(self.rng.randn((end - have) * CHANNELS));
        }
        let frames = end - start;
        let mut transposed = vec![0.0; self.bank.len()];
        for (t, row) in self.bank.as_chunks::<CHANNELS>().0.iter().enumerate() {
            for (c, value) in row.iter().enumerate() {
                transposed[c * frames + t] = *value;
            }
        }
        Ok(transposed)
    }
}

pub struct Decoder {
    language: Session,
    acoustic: Session,
    voice: Vec<DynValue>,
    scale: Tensor<f32>,
}

pub struct Vocoder {
    wave: Session,
    voice: DynValue,
}

fn finite(x: &[f32], expected: usize) -> Result<()> {
    if x.len() != expected || !x.iter().all(|n| n.is_finite()) {
        return Err("invalid acoustic output".into());
    }
    Ok(())
}

impl Decoder {
    pub fn load(folder: &Path, ge: &[f32], scale: f32, threads: usize, wave_threads: usize) -> Result<(Self, Vocoder)> {
        let env = runtime(None)?;
        let open = |name: &str| session(&env, &folder.join(name), Device::Cpu, threads);
        // Copy these small outputs so the speaker graph and its arena can go away.
        let mut voice = {
            let mut speaker = open("speaker.onnx")?;
            let input = TensorRef::from_array_view(([1, ge.len(), 1], ge))?;
            let mut voice = Vec::new();
            for (_, value) in speaker.run(ort::inputs![input])? {
                let (dims, data) = value.try_extract_tensor::<f32>()?;
                finite(
                    data,
                    if voice.is_empty() || voice.len() == 17 {
                        512
                    } else {
                        384
                    },
                )?;
                voice.push(Tensor::from_array((dims.to_vec(), data.to_vec()))?.into_dyn());
            }
            if voice.len() != 18 {
                return Err("invalid speaker graph".into());
            }
            voice
        };
        let language = open("language.onnx")?;
        let acoustic = open("acoustic.onnx")?;
        let wave = Vocoder {
            wave: session(&env, &folder.join("wave.onnx"), Device::Cpu, wave_threads)?,
            voice: voice.pop().ok_or("missing waveform conditioning")?,
        };
        Ok((
            Self {
                language,
                acoustic,
                voice,
                scale: Tensor::from_array(((), vec![scale]))?,
            },
            wave,
        ))
    }

    pub fn begin(&mut self, ids: &[i64], seed: u64) -> Result<Sentence> {
        let input = TensorRef::from_array_view(([1, ids.len()], ids))?;
        let text: Vec<_> = self
            .language
            .run(ort::inputs![input])?
            .into_iter()
            .map(|(_, v)| v)
            .collect();
        if text.len() != 2 {
            return Err("invalid phoneme graph".into());
        }
        Ok(Sentence {
            text,
            seed,
            noise: Noise::new(seed),
            sent: 0,
            joins: Joins::default(),
        })
    }

    fn latents(&mut self, codes: &[i64], text: &[DynValue], noise: Vec<f32>) -> Result<Vec<f32>> {
        let frames = noise.len() / CHANNELS;
        let mut input = Vec::<SessionInputValue>::with_capacity(22);
        input.push(TensorRef::from_array_view(([1, codes.len()], codes))?.into());
        input.push(Tensor::from_array(([1, CHANNELS, frames], noise))?.into());
        input.push((&self.scale).into());
        input.extend(self.voice.iter().chain(text).map(SessionInputValue::from));
        let y = self.acoustic.run(input.as_slice())?;
        let tensor = y.values().next().ok_or("missing latent")?;
        let (dims, x) = tensor.try_extract_tensor::<f32>()?;
        if **dims != [1, CHANNELS as i64, frames as i64] {
            return Err("unexpected latent shape".into());
        }
        finite(x, CHANNELS * frames)?;
        Ok(x.to_vec())
    }
}

impl Vocoder {
    fn waveform(&mut self, block: Block) -> Result<Vec<f32>> {
        let n = block.z.len() / CHANNELS;
        let kept = n
            .checked_sub(block.skip)
            .and_then(|n| n.checked_sub(block.hold))
            .filter(|&n| n > 0)
            .ok_or("invalid waveform crop")?;
        let input = Tensor::from_array(([1, CHANNELS, n], block.z))?;
        let (y, expected, first) = match self.wave.inputs() {
            [_, _] => (self.wave.run(ort::inputs![input, &self.voice])?, n, block.skip),
            [_, _, extra] if extra.name() == "trim_frames" => {
                // A build-side rewrite can crop after each upsampling stage
                // once the discarded context is outside its receptive field.
                let trim = [block.skip as i64, block.hold as i64];
                let sizes = TensorRef::from_array_view(([2], &trim[..]))?;
                (self.wave.run(ort::inputs![input, &self.voice, sizes])?, kept, 0)
            }
            _ => return Err("unexpected waveform graph inputs".into()),
        };
        let tensor = y.values().next().ok_or("missing waveform")?;
        let (_, x) = tensor.try_extract_tensor::<f32>()?;
        finite(x, expected * STRIDE)?;
        Ok(x[first * STRIDE..(first + kept) * STRIDE].to_vec())
    }
}

pub struct Sentence {
    text: Vec<DynValue>,
    seed: u64,
    noise: Noise,
    sent: usize,
    joins: Joins,
}

impl Sentence {
    /// Each window commits all but FUTURE semantic tokens. At EOS the
    /// uncommitted tail is rendered exactly once with the true boundary.
    pub fn predict(&mut self, decoder: &mut Decoder, tokens: &[i64], last: bool, stop: &Stop) -> Result<Block> {
        check(stop)?;
        let from = self.sent.saturating_sub(HISTORY);
        let upto = if last {
            tokens.len()
        } else {
            tokens.len().saturating_sub(FUTURE)
        };
        if upto <= self.sent {
            return Err("empty acoustic interval".into());
        }
        let (base, end) = (frame(from), frame(tokens.len()));
        let noise = if last && self.sent == 0 {
            // Whole-sentence control uses the original channel-major layout.
            torch_randn(self.seed, CHANNELS * end)
        } else {
            self.noise.window(base, end)?
        };
        let features = decoder.latents(&tokens[from..], &self.text, noise)?;
        check(stop)?;
        let block = self
            .joins
            .join(&features, frame(self.sent) - base, frame(upto) - base, last)?;
        self.sent = upto;
        Ok(block)
    }
}

impl Vocoder {
    /// The converter belongs to this request, never to the session. Its filter
    /// history spans blocks, and is reset at the true sentence boundary.
    pub fn render(
        &mut self,
        block: Block,
        resample: &mut Resampler,
        stop: &Stop,
        out: &Output<'_>,
    ) -> Result<(usize, Duration, Instant)> {
        check(stop)?;
        let decode = Instant::now();
        let last = block.last;
        let mut audio = self.waveform(block)?;
        check(stop)?;
        // Follow the release decoder's peak scaling for each committed piece.
        let peak = audio.iter().fold(0_f32, |m, v| m.max(v.abs()));
        if peak > 1.0 {
            for sample in &mut audio {
                *sample /= peak;
            }
        }
        let duration = decode.elapsed();
        if last {
            let pause = (32000.0 * Settings::default().fragment_interval) as usize;
            audio.resize(audio.len() + pause, 0.0);
        }
        let pcm = resample.next(&audio, last);
        if last {
            *resample = Resampler::new(32000, SAMPLE_RATE);
        }
        // The first frame can reach the consumer while send_f32 is waiting
        // on backpressure for the rest of this block.
        let ready = Instant::now();
        out.send_f32(&pcm)?;
        Ok((pcm.len(), duration, ready))
    }
}

pub struct Block {
    z: Vec<f32>,
    skip: usize,
    hold: usize,
    last: bool,
}

#[derive(Default)]
struct Joins {
    past: Vec<f32>,
    preview: Vec<f32>,
}

impl Joins {
    /// Same immutable latent frames on both sides of the waveform boundary.
    /// Blend only a short, still unheard prediction into the next features.
    /// No waveform samples are added, duplicated or removed at a join.
    fn join(&mut self, x: &[f32], begin: usize, end: usize, last: bool) -> Result<Block> {
        let frames = x.len() / CHANNELS;
        let old = self.past.len() / CHANNELS;
        if begin >= end || end > frames || (!last && (end - begin <= RADIUS || frames - end < MIX)) {
            return Err("invalid latent interval".into());
        }
        let n = old + end - begin;
        let keep = n.min(2 * RADIUS);
        let mut z = Vec::with_capacity(CHANNELS * n);
        let mut past = Vec::with_capacity(CHANNELS * keep);
        let mut preview = Vec::with_capacity(CHANNELS * MIX);
        for (c, row) in x.chunks_exact(frames).enumerate() {
            z.extend_from_slice(&self.past[c * old..(c + 1) * old]);
            let start = z.len();
            z.extend_from_slice(&row[begin..end]);
            if old > 0 {
                for (i, v) in z[start..].iter_mut().take(MIX).enumerate() {
                    let w = (i + 1) as f32 / (MIX + 1) as f32;
                    *v = w * *v + (1.0 - w) * self.preview[c * MIX + i];
                }
            }
            if !last {
                past.extend_from_slice(&z[z.len() - keep..]);
                preview.extend_from_slice(&row[end..end + MIX]);
            }
        }
        self.past = past;
        self.preview = preview;
        Ok(Block {
            z,
            last,
            skip: old.saturating_sub(RADIUS),
            hold: if last { 0 } else { RADIUS },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_the_same_in_overlap_and_independent_of_partition() {
        let mut n = Noise::new(1234);
        let a = n.window(0, 17).unwrap();
        let b = n.window(9, 32).unwrap();
        let whole = Noise::new(1234).window(0, 32).unwrap();
        for c in 0..CHANNELS {
            assert_eq!(&a[c * 17..c * 17 + 17], &whole[c * 32..c * 32 + 17]);
            assert_eq!(&b[c * 23..c * 23 + 23], &whole[c * 32 + 9..(c + 1) * 32]);
        }
        assert!(n.window(0, 40).is_err());
    }

    #[test]
    fn both_sides_of_a_join_see_the_same_latents_even_when_predictions_change() {
        let mut joins = Joins::default();
        let mut previous: Option<Block> = None;
        for (i, (begin, end, last)) in [(0, 26, false), (14, 32, false), (25, 33, true)]
            .into_iter()
            .enumerate()
        {
            let data = (0..CHANNELS * 40)
                .map(|x| x as f32 + i as f32 * 10000.0)
                .collect::<Vec<_>>();
            let next = joins.join(&data, begin, end, last).unwrap();
            if let Some(old) = previous {
                assert_eq!((old.hold, next.skip), (11, 11));
                let before = old.z.chunks_exact(old.z.len() / CHANNELS);
                let after = next.z.chunks_exact(next.z.len() / CHANNELS);
                for (a, b) in before.zip(after) {
                    assert_eq!(&a[a.len() - 22..], &b[..22]);
                }
            }
            previous = Some(next);
        }
        assert_eq!(previous.unwrap().hold, 0);
    }

    #[test]
    #[ignore = "requires verified public export, fixtures and split graphs"]
    fn real_window_vocoding_matches_one_call_on_the_same_committed_features() -> Result<()> {
        use kafka_sovits::{SovitsConfig, Voice};
        let model = crate::folder("KAFKA_SOVITS_MODEL")?;
        let cfg = SovitsConfig::load(&model)?;
        let voice = Voice::read(&model.join("voice.json"))?;
        voice.check(&cfg)?;
        let fixtures = crate::folder("KAFKA_SOVITS_FIXTURES")?;
        let fixture: serde_json::Value = serde_json::from_slice(&std::fs::read(fixtures.join("lines.json"))?)?;
        let ids: Vec<i64> = serde_json::from_value(fixture["lines"][0]["ids"].clone())?;
        let codes: Vec<i64> = serde_json::from_value(fixture["lines"][0]["semantic"].clone())?;
        assert_eq!(codes.len(), 95);
        let (mut decoder, mut vocoder) =
            Decoder::load(&crate::folder("SPEECH_GRAPHS")?, &voice.ge, cfg.noise_scale, 1, 1)?;
        let mut sentence = decoder.begin(&ids, 1234)?;
        let mut rows = vec![Vec::new(); CHANNELS];
        let mut packets = Vec::new();
        for count in [20, 38, 65, codes.len()] {
            let block = sentence.predict(&mut decoder, &codes[..count], count == codes.len(), &Stop::default())?;
            let width = block.z.len() / CHANNELS;
            for (row, channel) in rows.iter_mut().zip(block.z.chunks_exact(width)) {
                row.extend_from_slice(&channel[block.skip..width - block.hold]);
            }
            packets.extend(vocoder.waveform(block)?);
        }
        // The acoustic predictions deliberately differ from full-sentence
        // inference. This comparison isolates only the vocoder boundary.
        let whole = vocoder.waveform(Block {
            z: rows.concat(),
            skip: 0,
            hold: 0,
            last: true,
        })?;
        assert_eq!(packets.len(), frame(codes.len()) * STRIDE);
        assert_eq!(whole.len(), packets.len());
        // The verified decoder ends with tanh. No per-piece attenuation
        // should change either side of the real comparison.
        assert!(whole.iter().chain(&packets).all(|x| x.abs() <= 1.0));
        let drift = whole
            .iter()
            .zip(packets)
            .fold(0.0_f32, |m, (x, y)| m.max((x - y).abs()));
        eprintln!("maximum waveform difference on committed features {drift}");
        assert!(drift < 5e-3);
        Ok(())
    }

    #[test]
    fn every_frame_survives_once_even_at_the_shortest_tail() {
        for length in 11..=320 {
            let mut joins = Joins::default();
            let mut sent: usize = 0;
            let mut pos = 0;
            while sent < length {
                let from = sent.saturating_sub(HISTORY);
                let count = if sent == 0 { 9 + PREROLL } else { 9 };
                let last = length < sent + count + FUTURE;
                let upto = if last { length } else { sent + count };
                let stop = if last { length } else { upto + FUTURE };
                let data = (0..CHANNELS)
                    .flat_map(|c| (frame(from)..frame(stop)).map(move |i| (c * 1000 + i) as f32))
                    .collect::<Vec<_>>();
                let b = joins
                    .join(&data, frame(sent) - frame(from), frame(upto) - frame(from), last)
                    .unwrap();
                let n = b.z.len() / CHANNELS;
                for (c, row) in b.z.chunks_exact(n).enumerate() {
                    for (i, x) in row[b.skip..n - b.hold].iter().enumerate() {
                        assert_eq!(*x, (c * 1000 + pos + i) as f32);
                    }
                }
                pos += n - b.hold - b.skip;
                sent = upto;
            }
            assert_eq!(pos, frame(length));
        }
    }
}

//! The signal side: WAV in and out, the reference clip's log-mel features (torchaudio's `MelSpectrogram` as
//! `LuxTTSBackend.load` uses it) and the inverse STFT that ends Vocos (`torch.istft`).

use std::path::Path;
use std::sync::{Arc, LazyLock};

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

use crate::{Error, Result};

pub const N_FFT: usize = 1024;
pub const HOP: usize = 256;
pub const N_BINS: usize = N_FFT / 2 + 1;
pub const N_MELS: usize = 100;
pub const SAMPLE_RATE: u32 = 24_000;

/// Mono samples in -1..1 and their rate.
#[derive(Debug, Clone)]
pub struct Wav {
    pub sample_rate: u32,
    pub samples: Vec<f32>,
}

/// Reads a PCM (8, 16, 24 or 32 bit) or 32-bit float WAV; channels are averaged, as `soundfile` plus
/// `mean(axis=1)` does.
pub fn read_wav(path: &Path) -> Result<Wav> {
    parse_wav(&crate::read_file(path)?).map_err(|m| Error::Format(format!("{}: {m}", path.display())))
}

pub fn parse_wav(data: &[u8]) -> std::result::Result<Wav, String> {
    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    let u16_at = |o: usize| u16::from_le_bytes([data[o], data[o + 1]]);
    let u32_at = |o: usize| u32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
    let mut pos = 12;
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let size = u32_at(pos + 4) as usize;
        let body = pos + 8;
        let end = body
            .checked_add(size)
            .filter(|&e| e <= data.len())
            .unwrap_or(data.len());
        if id == b"fmt " && end - body >= 16 {
            let mut format = u16_at(body);
            let bits = u16_at(body + 14);
            if format == 0xFFFE && end - body >= 26 {
                format = u16_at(body + 24); // WAVE_FORMAT_EXTENSIBLE: the sub-format's first two bytes
            }
            fmt = Some((format, u16_at(body + 2), u32_at(body + 4), bits));
        } else if id == b"data" {
            let (format, channels, rate, bits) = fmt.ok_or("data before fmt")?;
            if channels == 0 {
                return Err("no channels".into());
            }
            let bytes = &data[body..end];
            let frame: Vec<f32> = match (format, bits) {
                (1, 8) => bytes.iter().map(|&b| (b as f32 - 128.0) / 128.0).collect(),
                (1, 16) => bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| i16::from_le_bytes(*c) as f32 / 32768.0)
                    .collect(),
                (1, 24) => bytes
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|c| (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32 / 8_388_608.0)
                    .collect(),
                (1, 32) => bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| i32::from_le_bytes(*c) as f32 / 2_147_483_648.0)
                    .collect(),
                (3, 32) => bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| f32::from_le_bytes(*c))
                    .collect(),
                _ => {
                    return Err(format!("unsupported sample format {format} with {bits} bits"));
                }
            };
            let ch = channels as usize;
            let samples = frame
                .chunks_exact(ch)
                .map(|f| f.iter().sum::<f32>() / ch as f32)
                .collect();
            return Ok(Wav {
                sample_rate: rate,
                samples,
            });
        }
        pos = body + size + (size & 1);
    }
    Err("no data chunk".into())
}

/// 16-bit PCM mono, as the bridge and the server's WAVs are.
pub fn wav_bytes(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for &s in samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    out
}

pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (sum / samples.len() as f64).sqrt() as f32
}

/// `torch.hann_window(1024)` (periodic).
pub fn hann() -> Vec<f32> {
    (0..N_FFT)
        .map(|n| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * n as f64 / N_FFT as f64).cos()) as f32)
        .collect()
}

/// torchaudio's `melscale_fbanks(513, 0, 12000, 100, 24000, norm=None, mel_scale="htk")`, indexed `[bin][mel]`.
pub fn mel_filterbank() -> Vec<[f32; N_MELS]> {
    let hz_to_mel = |f: f64| 2595.0 * (1.0 + f / 700.0).log10();
    let mel_to_hz = |m: f64| 700.0 * (10f64.powf(m / 2595.0) - 1.0);
    let f_max = (SAMPLE_RATE / 2) as f64;
    let (m_min, m_max) = (hz_to_mel(0.0), hz_to_mel(f_max));
    let f_pts: Vec<f64> = (0..N_MELS + 2)
        .map(|i| mel_to_hz(m_min + (m_max - m_min) * i as f64 / (N_MELS + 1) as f64))
        .collect();
    (0..N_BINS)
        .map(|b| {
            let f = f_max * b as f64 / (N_BINS - 1) as f64;
            let mut row = [0f32; N_MELS];
            for (m, w) in row.iter_mut().enumerate() {
                let down = (f - f_pts[m]) / (f_pts[m + 1] - f_pts[m]);
                let up = (f_pts[m + 2] - f) / (f_pts[m + 2] - f_pts[m + 1]);
                *w = down.min(up).max(0.0) as f32;
            }
            row
        })
        .collect()
}

/// Python's `round` (half to even), for `int(round(len / 256.0))`.
fn round_half_even(x: f64) -> usize {
    let r = x.round();
    let r = if (x - x.trunc()).abs() == 0.5 && r % 2.0 != 0.0 {
        r - 1.0
    } else {
        r
    };
    r.max(0.0) as usize
}

/// torchaudio's `lowpass_filter_width`.
const LOWPASS_WIDTH: f64 = 6.0;

/// The two rates without their common factor: [`resample`] makes the second number of samples from each step of the
/// first number of them. With them, how many samples it reads before and after such a step.
fn steps(orig: u32, new: u32) -> (usize, usize, usize) {
    let gcd = |mut a: u32, mut b: u32| {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    };
    let g = gcd(orig, new).max(1);
    let (orig, new) = ((orig / g) as usize, (new / g) as usize);
    let base = orig.min(new) as f64 * 0.99;
    (orig, new, (LOWPASS_WIDTH * orig as f64 / base).ceil() as usize)
}

/// `torchaudio.functional.resample(x, orig, new)` with its defaults (windowed sinc, Hann window squared,
/// `lowpass_filter_width=6`, `rolloff=0.99`), as `LuxTTSBackend.load` resamples a reference clip that is not
/// at 24 kHz. Returns `ceil(len * new / orig)` samples.
pub fn resample(x: &[f32], orig: u32, new: u32) -> Vec<f32> {
    if orig == new || x.is_empty() {
        return x.to_vec();
    }
    let (orig, new, width) = steps(orig, new);
    let kernels = sinc_kernels(orig, new, width);
    convolve(x, orig, width, &kernels, |kernel, chunk| dot(kernel, chunk))
}

/// The backup voice supplies finite, peak-normalised 22,050 Hz samples. Cache only this rate pair.
/// In the kit's 160 phases just 12 or 13 of 161 taps survive rounding to f32. Drop only exact
/// zeroes at the edges of the same torchaudio kernels, keeping the alignment and sum order.
pub(crate) fn resample_backup_22050(x: &[f32]) -> Vec<f32> {
    struct Phase {
        full: Vec<f32>,
        active: std::ops::Range<usize>,
    }
    static PHASES: LazyLock<Vec<Phase>> = LazyLock::new(|| {
        let (orig, new, width) = steps(22_050, SAMPLE_RATE);
        sinc_kernels(orig, new, width)
            .into_iter()
            .map(|full| {
                let first = full.iter().position(|&k| k != 0.0).unwrap_or(0);
                let end = full.iter().rposition(|&k| k != 0.0).map_or(full.len(), |i| i + 1);
                Phase {
                    full,
                    active: first..end,
                }
            })
            .collect()
    });
    if x.is_empty() {
        return Vec::new();
    }
    let (orig, _, width) = steps(22_050, SAMPLE_RATE);
    convolve(x, orig, width, &PHASES, |phase, chunk| {
        let y = dot(&phase.full[phase.active.clone()], &chunk[phase.active.clone()]);
        // Even adding zero can change the sign bit of a zero result.
        if y == 0.0 { dot(&phase.full, chunk) } else { y }
    })
}

fn sinc_kernels(orig: usize, new: usize, width: usize) -> Vec<Vec<f32>> {
    let lowpass_width = LOWPASS_WIDTH;
    let base = orig.min(new) as f64 * 0.99;
    let taps = 2 * width + orig;
    let scale = base / orig as f64;
    // One kernel per output phase, as torchaudio's `_get_sinc_resample_kernel`.
    (0..new)
        .map(|phase| {
            (0..taps)
                .map(|k| {
                    let idx = (k as f64 - width as f64) / orig as f64;
                    let t = ((-(phase as f64) / new as f64 + idx) * base).clamp(-lowpass_width, lowpass_width);
                    let window = (t * std::f64::consts::PI / lowpass_width / 2.0).cos().powi(2);
                    let t = t * std::f64::consts::PI;
                    let sinc = if t == 0.0 { 1.0 } else { t.sin() / t };
                    (sinc * window * scale) as f32
                })
                .collect()
        })
        .collect()
}

fn dot(kernel: &[f32], chunk: &[f32]) -> f32 {
    kernel.iter().zip(chunk).map(|(k, s)| k * s).sum()
}

fn convolve<T>(x: &[f32], orig: usize, width: usize, kernels: &[T], sample: impl Fn(&T, &[f32]) -> f32) -> Vec<f32> {
    let new = kernels.len();
    let taps = 2 * width + orig;
    // Zero padding of `width` before and `width + orig` after, then a strided convolution.
    let mut padded = vec![0f32; width];
    padded.extend_from_slice(x);
    padded.resize(padded.len() + width + orig, 0.0);
    let frames = (padded.len() - taps) / orig + 1;
    let target = (x.len() * new).div_ceil(orig);
    let mut out = Vec::with_capacity(frames * new);
    for f in 0..frames {
        let chunk = &padded[f * orig..f * orig + taps];
        for kernel in kernels {
            out.push(sample(kernel, chunk));
        }
    }
    out.truncate(target);
    out
}

/// [`resample`] for a sound that comes in pieces. What it gives for the pieces is, end to end, sample for sample what
/// [`resample`] gives for the whole sound. A piece resampled alone is not: [`resample`] reads silence before its first
/// sample and after its last, which is wrong wherever a piece ends in the middle of a sound.
pub struct Resampler {
    rates: (u32, u32),
    /// [`steps`].
    steps: (usize, usize, usize),
    /// The sound that later samples still depend on. It starts at one of [`resample`]'s steps.
    held: Vec<f32>,
    /// How many of `held`'s steps have gone out.
    done: usize,
}

impl Resampler {
    pub fn new(orig: u32, new: u32) -> Self {
        Resampler {
            rates: (orig, new),
            steps: steps(orig, new),
            held: Vec::new(),
            done: 0,
        }
    }

    /// The samples that `piece` settles: those that no later piece can change. With `last`, all that are left, and
    /// the next piece starts another sound. A whole sound in one call is [`resample`] of it.
    pub fn next(&mut self, piece: &[f32], last: bool) -> Vec<f32> {
        let (orig, new, width) = self.steps;
        if orig == new {
            return piece.to_vec();
        }
        self.held.extend_from_slice(piece);
        // A step is settled once the samples it reads after it are here.
        let settled = match last {
            true => usize::MAX,
            false => self.held.len().saturating_sub(width) / orig,
        };
        if settled <= self.done {
            return Vec::new();
        }
        let all = resample(&self.held, self.rates.0, self.rates.1);
        let out = all[(self.done * new).min(all.len())..settled.saturating_mul(new).min(all.len())].to_vec();
        if last {
            self.held.clear();
            self.done = 0;
            return out;
        }
        // Keep the steps that the next ones read before them, so that none of those reads before `held`.
        let keep = width.div_ceil(orig).min(settled);
        self.held.drain(..(settled - keep) * orig);
        self.done = keep;
        out
    }
}

/// Silence between a streamed clause and the rest (`JOIN_GAP_MS` in luxtts.py).
pub const JOIN_GAP_MS: usize = 140;
/// Fades at the cut edges, so a join never clicks.
pub const JOIN_FADE_MS: usize = 8;

/// First and last sample of sound (10 ms frames above the PauseShaper's silence threshold), as luxtts.py.
fn sound_edges(wav: &[f32]) -> (usize, usize) {
    let hop = 240;
    if wav.len() < hop {
        return (0, wav.len());
    }
    let peak = wav.iter().fold(0f32, |m, &s| m.max(s.abs()));
    let level = 0.003f32.max(peak * 10f32.powf(-40.0 / 20.0));
    let loud: Vec<usize> = wav
        .chunks_exact(hop)
        .enumerate()
        .filter(|(_, f)| (f.iter().map(|s| s * s).sum::<f32>() / hop as f32).sqrt() > level)
        .map(|(i, _)| i)
        .collect();
    match (loud.first(), loud.last()) {
        (Some(&a), Some(&b)) => (a * hop, ((b + 1) * hop).min(wav.len())),
        _ => (0, wav.len()),
    }
}

fn fade_len(n: usize) -> usize {
    n.min(JOIN_FADE_MS * SAMPLE_RATE as usize / 1000)
}

/// A streamed first clause: its trailing silence cut to 20 ms with a fade out, then [`JOIN_GAP_MS`] of
/// silence (`join_head` in luxtts.py).
pub fn join_head(wav: &[f32]) -> Vec<f32> {
    let (_, end) = sound_edges(wav);
    let mut out = wav[..wav.len().min(end + SAMPLE_RATE as usize / 50)].to_vec();
    let fade = fade_len(out.len());
    let start = out.len() - fade;
    for (k, s) in out[start..].iter_mut().enumerate() {
        let a = (k as f32 / (fade.max(2) - 1) as f32) * std::f32::consts::FRAC_PI_2;
        *s *= a.cos().powi(2);
    }
    out.resize(out.len() + JOIN_GAP_MS * SAMPLE_RATE as usize / 1000, 0.0);
    out
}

/// The rest of a streamed sentence: its leading silence cut to 10 ms with a fade in (`join_rest`).
pub fn join_rest(wav: &[f32]) -> Vec<f32> {
    let (start, _) = sound_edges(wav);
    let mut out = wav[start.saturating_sub(SAMPLE_RATE as usize / 100)..].to_vec();
    let fade = fade_len(out.len());
    for (k, s) in out[..fade].iter_mut().enumerate() {
        let a = (k as f32 / (fade.max(2) - 1) as f32) * std::f32::consts::FRAC_PI_2;
        *s *= a.sin().powi(2);
    }
    out
}

/// The reference clip as the model's prompt: `LuxTTSBackend.load` from the RMS lift to the `* 0.1`.
pub struct Prompt {
    /// (frames, 100), row-major.
    pub features: Vec<f32>,
    pub frames: usize,
    /// The clip's RMS before the lift (`prompt_rms`), which scales every line's audio.
    pub rms: f32,
}

pub fn prompt_features(wav: &Wav, target_rms: f32, feat_scale: f32) -> Result<Prompt> {
    if wav.sample_rate == 0 {
        return Err(Error::Format("the reference clip has no sample rate".into()));
    }
    let samples = resample(&wav.samples, wav.sample_rate, SAMPLE_RATE);
    if samples.len() < N_FFT {
        return Err(Error::Format("the reference clip is too short".into()));
    }
    let clip_rms = rms(&samples);
    let lift = if clip_rms > 0.0 && clip_rms < target_rms {
        target_rms / clip_rms
    } else {
        1.0
    };
    let x: Vec<f32> = samples.iter().map(|&s| s * lift).collect();

    // STFT, centre=True with reflect padding, |X|.
    let n = x.len();
    let keep = round_half_even(n as f64 / HOP as f64).min(stft_frame_count(n));
    let fb = mel_filterbank();
    let mut features = vec![0f32; keep * N_MELS];
    stft(&x, keep, |t, buf| {
        let row = &mut features[t * N_MELS..(t + 1) * N_MELS];
        for (b, weights) in fb.iter().enumerate() {
            let mag = buf[b].norm();
            for (m, w) in weights.iter().enumerate() {
                row[m] += w * mag;
            }
        }
        for v in row.iter_mut() {
            *v = v.max(1e-7).ln() * feat_scale;
        }
    });
    Ok(Prompt {
        features,
        frames: keep,
        rms: if clip_rms > 0.0 { clip_rms } else { target_rms },
    })
}

/// Frames of a centred STFT of `n` samples: 1 + n / hop.
fn stft_frame_count(n: usize) -> usize {
    1 + n / HOP
}

/// `torch.stft(n_fft=1024, hop_length=256, hann, center=True, pad_mode="reflect")` of `x` (at least
/// 1024 samples): the first `frames` frames, each handed to `each` as its full 1024-point spectrum (bins
/// 0..=512 are the one-sided ones).
fn stft(x: &[f32], frames: usize, mut each: impl FnMut(usize, &[Complex32])) {
    let (n, half) = (x.len(), N_FFT / 2);
    assert!(n >= N_FFT && frames <= stft_frame_count(n));
    let reflect = |i: usize| {
        let j = i as isize - half as isize;
        let j = if j < 0 {
            -j
        } else if j >= n as isize {
            2 * (n as isize - 1) - j
        } else {
            j
        };
        x[j as usize]
    };
    let window = hann();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(N_FFT);
    let mut buf = vec![Complex32::new(0.0, 0.0); N_FFT];
    for t in 0..frames {
        for (k, c) in buf.iter_mut().enumerate() {
            *c = Complex32::new(reflect(t * HOP + k) * window[k], 0.0);
        }
        fft.process(&mut buf);
        each(t, &buf);
    }
}

/// `torch.istft(n_fft=1024, hop_length=256, win_length=1024, hann, center=True)` of one spectrum given as
/// real and imaginary parts, each (513, frames) row-major. Returns `hop * (frames - 1)` samples.
pub struct Istft {
    ifft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
}

impl Default for Istft {
    fn default() -> Self {
        Self::new()
    }
}

impl Istft {
    pub fn new() -> Self {
        Istft {
            ifft: FftPlanner::<f32>::new().plan_fft_inverse(N_FFT),
            window: hann(),
        }
    }

    pub fn run(&self, re: &[f32], im: &[f32], frames: usize) -> Vec<f32> {
        assert_eq!(re.len(), N_BINS * frames);
        assert_eq!(im.len(), N_BINS * frames);
        if frames < 2 {
            return Vec::new();
        }
        let total = N_FFT + HOP * (frames - 1);
        let mut out = vec![0f32; total];
        let mut env = vec![0f32; total];
        let mut buf = vec![Complex32::new(0.0, 0.0); N_FFT];
        let scale = 1.0 / N_FFT as f32;
        for t in 0..frames {
            // A real signal's full spectrum from its half; like irfft, the imaginary parts of the DC and
            // Nyquist bins are ignored.
            buf[0] = Complex32::new(re[t], 0.0);
            for b in 1..N_BINS - 1 {
                let c = Complex32::new(re[b * frames + t], im[b * frames + t]);
                buf[b] = c;
                buf[N_FFT - b] = c.conj();
            }
            buf[N_BINS - 1] = Complex32::new(re[(N_BINS - 1) * frames + t], 0.0);
            self.ifft.process(&mut buf);
            let start = t * HOP;
            for k in 0..N_FFT {
                let w = self.window[k];
                out[start + k] += buf[k].re * scale * w;
                env[start + k] += w * w;
            }
        }
        let half = N_FFT / 2;
        (half..total - half).map(|i| out[i] / env[i]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_round_trip() {
        let samples: Vec<f32> = (0..100).map(|i| ((i as f32) * 0.1).sin() * 0.5).collect();
        let back = parse_wav(&wav_bytes(&samples, 24_000)).unwrap();
        assert_eq!(back.sample_rate, 24_000);
        assert_eq!(back.samples.len(), 100);
        for (a, b) in samples.iter().zip(&back.samples) {
            assert!((a - b).abs() < 1e-4);
        }
        assert!(parse_wav(b"RIFF\0\0\0\0WAVE").is_err());
        assert!(parse_wav(b"not a wav").is_err());
    }

    #[test]
    fn stereo_is_averaged() {
        let mut w = wav_bytes(&[0.5, -0.5, 0.25, 0.25], 24_000);
        w[22] = 2; // channels
        let back = parse_wav(&w).unwrap();
        assert_eq!(back.samples.len(), 2);
        assert!(back.samples[0].abs() < 1e-4 && (back.samples[1] - 0.25).abs() < 1e-4);
    }

    #[test]
    fn filterbank_is_triangles_over_the_band() {
        let fb = mel_filterbank();
        assert_eq!(fb.len(), N_BINS);
        assert!(fb[0].iter().all(|&w| w == 0.0)); // 0 Hz is the first filter's foot
        for m in 0..N_MELS {
            let peak = fb.iter().map(|r| r[m]).fold(0f32, f32::max);
            assert!(peak > 0.3 && peak <= 1.0, "mel {m} peaks at {peak}");
        }
    }

    #[test]
    fn joins_trim_fade_and_leave_a_pause() {
        let sr = SAMPLE_RATE as usize;
        let tone = |secs: f32, lead: f32, tail: f32| {
            let mut v = vec![0f32; (lead * sr as f32) as usize];
            v.extend(
                (0..(secs * sr as f32) as usize)
                    .map(|i| (2.0 * std::f32::consts::PI * 220.0 * i as f32 / sr as f32).sin() * 0.3),
            );
            v.resize(v.len() + (tail * sr as f32) as usize, 0.0);
            v
        };
        let head = join_head(&tone(1.0, 0.05, 0.4));
        let rest = join_rest(&tone(1.0, 0.3, 0.1));
        let gap = JOIN_GAP_MS * sr / 1000;
        assert!(head.len() <= ((0.05 + 1.0 + 0.02 + 0.01) * sr as f32) as usize + gap);
        assert!(head[head.len() - gap..].iter().all(|&s| s == 0.0));
        assert!(head[head.len() - gap - 1].abs() < 1e-3 && rest[0].abs() < 1e-3);
        let joined: Vec<f32> = head.iter().chain(&rest).copied().collect();
        let jump = joined.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0f32, f32::max);
        let tone_jump = tone(1.0, 0.0, 0.0)
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0f32, f32::max);
        assert!(jump <= tone_jump * 1.01, "{jump} > {tone_jump}");
        assert!(join_head(&[0.0; 100]).len() >= gap);
        assert_eq!(join_rest(&[0.0; 100]).len(), 100);
    }

    #[test]
    fn a_sound_resampled_in_pieces_is_the_sound_resampled_whole() {
        // Not a tone: every sample counts, and a step that reads the wrong ones shows.
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut noise = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 40) as f32 / (1u64 << 23) as f32 - 1.0
        };
        let x: Vec<f32> = (0..20_011).map(|_| noise()).collect();
        for (orig, new) in [(32_000, 24_000), (44_100, 24_000), (24_000, 32_000), (24_000, 24_000)] {
            let whole = resample(&x, orig, new);
            // Pieces of a sentence's sound, pieces shorter than the filter, an empty one, and all at once.
            for sizes in [
                &[15_360usize, 30_080, 640][..],
                &[1, 2, 3, 5, 8, 13, 0, 21, 4000],
                &[20_011],
            ] {
                let mut resampler = Resampler::new(orig, new);
                let (mut out, mut at) = (Vec::new(), 0);
                for &size in sizes.iter().cycle() {
                    let to = (at + size).min(x.len());
                    out.extend(resampler.next(&x[at..to], to == x.len()));
                    at = to;
                    if at == x.len() {
                        break;
                    }
                }
                assert!(out == whole, "{orig} to {new} in pieces of {sizes:?}");
                // And the next sound starts afresh.
                assert!(resampler.next(&x[..5000], true) == resample(&x[..5000], orig, new));
            }
        }
        // What it is for: a piece resampled alone is wrong at its ends, by a good part of the sound's own size.
        let (a, b) = x.split_at(15_360);
        let alone = [resample(a, 32_000, 24_000), resample(b, 32_000, 24_000)].concat();
        let whole = resample(&x, 32_000, 24_000);
        let join = 15_360 * 3 / 4;
        let off = |range: std::ops::Range<usize>| range.map(|i| (alone[i] - whole[i]).abs()).fold(0f32, f32::max);
        assert!(
            off(join - 8..join + 8) > 0.1 && off(0..join - 8) == 0.0,
            "{}",
            off(join - 8..join + 8)
        );
        assert!(Resampler::new(32_000, 24_000).next(&[], true).is_empty());
    }

    #[test]
    fn python_round() {
        assert_eq!(round_half_even(2.5), 2);
        assert_eq!(round_half_even(3.5), 4);
        assert_eq!(round_half_even(3.4), 3);
        assert_eq!(round_half_even(3.6), 4);
    }

    #[test]
    fn istft_inverts_a_known_tone() {
        // A 1 kHz cosine through a forward STFT (centre, reflect) and back.
        let n = 24_000;
        let x: Vec<f32> = (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 24_000.0).cos() * 0.3)
            .collect();
        let frames = stft_frame_count(n);
        let (mut re, mut im) = (vec![0f32; N_BINS * frames], vec![0f32; N_BINS * frames]);
        stft(&x, frames, |t, buf| {
            for b in 0..N_BINS {
                re[b * frames + t] = buf[b].re;
                im[b * frames + t] = buf[b].im;
            }
        });
        let y = Istft::new().run(&re, &im, frames);
        assert_eq!(y.len(), HOP * (frames - 1));
        let err = x.iter().zip(&y).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
        assert!(err < 1e-4, "round trip error {err}");
    }

    #[test]
    fn resample_keeps_a_tone_and_its_length() {
        // 1 kHz at 44.1 kHz to 24 kHz: torchaudio's length rule, and the tone survives.
        let x: Vec<f32> = (0..44_100)
            .map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 44_100.0).sin() * 0.5)
            .collect();
        let y = resample(&x, 44_100, 24_000);
        assert_eq!(y.len(), 24_000);
        let err = (2000..22_000)
            .map(|i| (y[i] - (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 24_000.0).sin() * 0.5).abs())
            .fold(0f32, f32::max);
        assert!(err < 2e-3, "tone error {err}");
        assert_eq!(resample(&x[..10], 44_100, 24_000).len(), 6); // ceil(10 * 80 / 147)
        assert_eq!(resample(&x[..100], 24_000, 24_000), x[..100].to_vec());
        assert_eq!(resample(&x[..48_000.min(x.len())], 48_000, 24_000).len(), 22_050);
    }

    #[test]
    fn backup_resampling_matches_every_bit_and_keeps_the_phase() {
        fn check(input: &[f32]) {
            let expected = resample(input, 22_050, 24_000);
            let actual = resample_backup_22050(input);
            assert_eq!(actual.len(), (input.len() * 160).div_ceil(147));
            assert_eq!(actual.len(), expected.len());
            for (i, (a, b)) in actual.iter().zip(expected).enumerate() {
                assert_eq!(a.to_bits(), b.to_bits(), "sample {i} for input length {}", input.len());
            }
        }
        // The padding, input step and first half-second frame can all end inside a kernel.
        let tone: Vec<_> = (0..11_026).map(|i| (i as f32 * 0.37).sin()).collect();
        for n in [0, 1, 6, 7, 8, 146, 147, 148, 159, 160, 161, 294, 11_025, 11_026] {
            check(&tone[..n]);
        }
        check(&[0.0; 320]);
        check(&[-0.0; 320]);
        check(&[f32::from_bits(1), -f32::from_bits(1), -0.0, 0.0].repeat(80));
        // At phase 80 of the second step, every active product is -0 and the omitted ones are +0.
        let (orig, new, width) = steps(22_050, 24_000);
        let mut signed = vec![0.0; orig - width];
        signed.extend(
            sinc_kernels(orig, new, width)[80]
                .iter()
                .map(|&k| 0.0_f32.copysign(if k == 0.0 { k } else { -k })),
        );
        check(&signed);
        for i in [0, 146, 147, 148, 293] {
            let mut impulse = [0.0; 294];
            impulse[i] = 1.0;
            check(&impulse);
            if i == 147 {
                assert_eq!(resample_backup_22050(&impulse)[160], 0.99);
            }
        }
    }

    #[test]
    fn prompt_needs_a_rate_and_enough_samples() {
        let wav = Wav {
            sample_rate: 0,
            samples: vec![0.1; 4096],
        };
        assert!(prompt_features(&wav, 0.1, 0.1).is_err());
        let wav = Wav {
            sample_rate: 24_000,
            samples: vec![0.1; 10],
        };
        assert!(prompt_features(&wav, 0.1, 0.1).is_err());
    }

    #[test]
    fn prompt_shape_and_lift() {
        let samples: Vec<f32> = (0..24_000).map(|i| ((i as f32) * 0.05).sin() * 0.01).collect();
        let p = prompt_features(
            &Wav {
                sample_rate: 24_000,
                samples,
            },
            0.1,
            0.1,
        )
        .unwrap();
        assert_eq!(p.frames, 94); // round(24000 / 256) = round(93.75)
        assert_eq!(p.features.len(), 94 * N_MELS);
        assert!((p.rms - 0.00707).abs() < 1e-4);
    }
}

//! The reference clip's features, as upstream GPT-SoVITS computes them in PyTorch: the linear spectrogram the
//! SoVITS reference encoder reads (`module/mel_processing.spectrogram_torch`), Kaldi's 80-bin filterbank the
//! speaker-verification model reads (`torchaudio.compliance.kaldi.fbank`), and resampy's `kaiser_best`
//! resampler that `get_tts_wav` uses for HuBERT's 16 kHz input. Resampling to 32 kHz and on to 16 kHz for the
//! speaker model is torchaudio's, which `kafka_lux::dsp::resample` already matches.

use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

/// `torch.hann_window(n)` (periodic).
pub(crate) fn hann_periodic(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()) as f32)
        .collect()
}

/// `torch.nn.functional.pad(x, (p, p), mode="reflect")`.
fn reflect_pad(x: &[f32], p: usize) -> Vec<f32> {
    let n = x.len();
    let mut out = Vec::with_capacity(n + 2 * p);
    out.extend((1..=p).rev().map(|i| x[i.min(n - 1)]));
    out.extend_from_slice(x);
    out.extend((0..p).map(|i| x[(n - 2 - i.min(n - 2)).min(n - 1)]));
    out
}

/// The magnitude spectrogram of `spectrogram_torch(y, n_fft, sr, hop, win, center=False)`: reflect padding
/// of (n_fft - hop) / 2 each side, a periodic Hann window, `sqrt(re^2 + im^2 + 1e-8)`. Returns
/// (n_fft / 2 + 1, frames) row-major, as the graph takes it, and the frame count.
pub fn spectrogram(y: &[f32], n_fft: usize, hop: usize, win: usize) -> (Vec<f32>, usize) {
    let pad = (n_fft - hop) / 2;
    if y.len() <= pad {
        return (Vec::new(), 0);
    }
    let x = reflect_pad(y, pad);
    if x.len() < n_fft {
        return (Vec::new(), 0);
    }
    let frames = 1 + (x.len() - n_fft) / hop;
    let bins = n_fft / 2 + 1;
    let mut window = vec![0f32; n_fft];
    let off = (n_fft - win) / 2;
    window[off..off + win].copy_from_slice(&hann_periodic(win));
    let fft: Arc<dyn Fft<f32>> = FftPlanner::new().plan_fft_forward(n_fft);
    let mut buf = vec![Complex32::default(); n_fft];
    let mut out = vec![0f32; bins * frames];
    for f in 0..frames {
        for (i, b) in buf.iter_mut().enumerate() {
            *b = Complex32::new(x[f * hop + i] * window[i], 0.0);
        }
        fft.process(&mut buf);
        for k in 0..bins {
            out[k * frames + f] = (buf[k].norm_sqr() + 1e-8).sqrt();
        }
    }
    (out, frames)
}

fn mel(f: f64) -> f64 {
    1127.0 * (1.0 + f / 700.0).ln()
}

/// `torchaudio.compliance.kaldi.fbank(w, num_mel_bins=80, sample_frequency=16000, dither=0)` with its other
/// defaults: 25 ms frames every 10 ms (snip edges), DC removed, pre-emphasis 0.97, Povey window, a 512-point
/// power spectrum, mel bins from 20 Hz to Nyquist, natural log floored at f32's epsilon. (frames, 80).
pub fn kaldi_fbank(w: &[f32]) -> (Vec<f32>, usize) {
    const LEN: usize = 400;
    const SHIFT: usize = 160;
    const NFFT: usize = 512;
    const BINS: usize = 80;
    if w.len() < LEN {
        return (Vec::new(), 0);
    }
    let frames = 1 + (w.len() - LEN) / SHIFT;
    // Povey: hann (symmetric) to the power 0.85.
    let window: Vec<f64> = (0..LEN)
        .map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (LEN - 1) as f64).cos()).powf(0.85))
        .collect();
    // Triangular mel filters over the 256 bins below Nyquist (the Nyquist bin gets none).
    let (lo, hi) = (mel(20.0), mel(8000.0));
    let delta = (hi - lo) / (BINS + 1) as f64;
    let width = 16000.0 / NFFT as f64;
    let banks: Vec<Vec<(usize, f32)>> = (0..BINS)
        .map(|b| {
            let (l, c, r) = (
                lo + b as f64 * delta,
                lo + (b + 1) as f64 * delta,
                lo + (b + 2) as f64 * delta,
            );
            (0..NFFT / 2)
                .filter_map(|i| {
                    let m = mel(width * i as f64);
                    let wgt = ((m - l) / (c - l)).min((r - m) / (r - c));
                    (wgt > 0.0).then_some((i, wgt as f32))
                })
                .collect()
        })
        .collect();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(NFFT);
    let mut buf = vec![Complex32::default(); NFFT];
    let mut power = vec![0f32; NFFT / 2 + 1];
    let mut out = vec![0f32; frames * BINS];
    let eps = f32::EPSILON;
    for f in 0..frames {
        let frame = &w[f * SHIFT..f * SHIFT + LEN];
        let mean = frame.iter().map(|&v| v as f64).sum::<f64>() / LEN as f64;
        let x: Vec<f64> = frame.iter().map(|&v| v as f64 - mean).collect();
        for b in buf.iter_mut() {
            *b = Complex32::default();
        }
        for i in 0..LEN {
            let prev = if i == 0 { x[0] } else { x[i - 1] };
            buf[i] = Complex32::new(((x[i] - 0.97 * prev) * window[i]) as f32, 0.0);
        }
        fft.process(&mut buf);
        for (k, p) in power.iter_mut().enumerate() {
            *p = buf[k].norm_sqr();
        }
        for (b, bank) in banks.iter().enumerate() {
            let e: f32 = bank.iter().map(|&(i, wgt)| power[i] * wgt).sum();
            out[f * BINS + b] = e.max(eps).ln();
        }
    }
    (out, frames)
}

/// Modified Bessel function of the first kind, order 0.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0f64, 1.0f64, 1.0f64);
    while term > 1e-17 * sum {
        term *= (x / (2.0 * k)) * (x / (2.0 * k));
        sum += term;
        k += 1.0;
    }
    sum
}

/// resampy's `kaiser_best` filter as versions 0.3 and later ship it (`sinc_window(num_zeros=50, precision=13,
/// kaiser(beta=12.9846), rolloff=0.9173)`): the half window and its first differences.
fn kaiser_best() -> (Vec<f64>, Vec<f64>, usize) {
    const ZEROS: usize = 50;
    const BITS: usize = 8192;
    const BETA: f64 = 12.984_585_247_040_012;
    const ROLLOFF: f64 = 0.917_347_371_260_876_1;
    let n = BITS * ZEROS;
    let i0b = bessel_i0(BETA);
    let win: Vec<f64> = (0..=n)
        .map(|j| {
            let x = ROLLOFF * j as f64 / BITS as f64;
            let sinc = if x == 0.0 {
                1.0
            } else {
                (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
            };
            let r = j as f64 / n as f64;
            let taper = bessel_i0(BETA * (1.0 - r * r).max(0.0).sqrt()) / i0b;
            ROLLOFF * sinc * taper
        })
        .collect();
    let mut delta: Vec<f64> = win.windows(2).map(|p| p[1] - p[0]).collect();
    delta.push(0.0);
    (win, delta, BITS)
}

/// `resampy.resample(x, sr0, sr1, filter="kaiser_best")` (upstream's `resample(..., match_librosa=True)`):
/// `int(len * sr1 / sr0)` samples.
pub fn resample_kaiser_best(x: &[f32], sr0: u32, sr1: u32) -> Vec<f32> {
    if sr0 == sr1 || x.is_empty() {
        return x.to_vec();
    }
    let (mut win, mut delta, table) = kaiser_best();
    let ratio = sr1 as f64 / sr0 as f64;
    let scale = ratio.min(1.0);
    if ratio < 1.0 {
        win.iter_mut().for_each(|v| *v *= ratio);
        delta.iter_mut().for_each(|v| *v *= ratio);
    }
    let n_orig = x.len();
    let n_out = (n_orig as f64 * ratio) as usize;
    let step = (scale * table as f64) as usize;
    let nwin = win.len();
    (0..n_out)
        .map(|t_out| {
            let t = t_out as f64 / ratio;
            let n = t.floor() as usize;
            let mut y = 0f64;
            let frac = scale * (t - n as f64);
            let index_frac = frac * table as f64;
            let offset = index_frac.floor() as usize;
            let eta = index_frac - offset as f64;
            let i_max = (n + 1).min((nwin - offset) / step);
            for i in 0..i_max {
                let k = offset + i * step;
                y += (win[k] + eta * delta[k]) * x[n - i] as f64;
            }
            let frac = scale - frac;
            let index_frac = frac * table as f64;
            let offset = index_frac.floor() as usize;
            let eta = index_frac - offset as f64;
            let k_max = (n_orig - n - 1).min((nwin - offset) / step);
            for k in 0..k_max {
                let j = offset + k * step;
                y += (win[j] + eta * delta[j]) * x[n + k + 1] as f64;
            }
            y as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectrogram_shape_and_a_tone() {
        let sr = 32000.0;
        let y: Vec<f32> = (0..32000)
            .map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / sr).sin() * 0.5)
            .collect();
        let (s, frames) = spectrogram(&y, 2048, 640, 2048);
        assert_eq!(frames, 1 + (32000 + 1408 - 2048) / 640);
        assert_eq!(s.len(), 1025 * frames);
        // 1 kHz is bin 64 at 32 kHz with 2048 points.
        let col = frames / 2;
        let peak = (0..1025)
            .max_by(|&a, &b| s[a * frames + col].total_cmp(&s[b * frames + col]))
            .unwrap();
        assert_eq!(peak, 64);
    }

    #[test]
    fn fbank_frames_and_floor() {
        let (f, frames) = kaldi_fbank(&vec![0.0; 16000]);
        assert_eq!(frames, 98);
        assert!(f.iter().all(|&v| (v - f32::EPSILON.ln()).abs() < 1e-4));
    }

    /// Three tones, as the values below were made in Python.
    fn tones(n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| i as f64)
            .map(|i| (0.3 * (i * 0.05).sin() + 0.2 * (i * 0.31 + 1.0).sin() + 0.05 * (i * 1.7).sin()) as f32)
            .collect()
    }

    fn close(what: &str, got: &[f32], want: &[f32], within: f32) {
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < within, "{what}: {got:?}, want {want:?}");
        }
    }

    /// resampy 0.4.3's `resample(x, 24000, rate, filter="kaiser_best")`, the ends included.
    #[test]
    fn kaiser_best_matches_resampy() {
        for (rate, len, want) in [
            (
                16000,
                1600,
                [
                    0.158553, 0.2515664, 0.1851685, 0.1732939, 0.01404765, 0.3331843, 0.2211782, 0.1409646,
                ],
            ),
            (
                32000,
                3200,
                [
                    0.1647446, 0.2554215, 0.2447707, -0.4579374, -0.4533009, 0.09462126, 0.1655554, 0.1234817,
                ],
            ),
        ] {
            let y = resample_kaiser_best(&tones(2400), 24000, rate);
            assert_eq!(y.len(), len);
            let got = [0, 1, 2, 799, 800, 1201, len - 2, len - 1].map(|i| y[i]);
            close("resampy", &got, &want, 1e-6);
        }
    }

    /// torchaudio's `compliance.kaldi.fbank(..., num_mel_bins=80, dither=0)`, floored values included.
    #[test]
    fn fbank_matches_torchaudio() {
        let (f, frames) = kaldi_fbank(&tones(16000));
        assert_eq!(frames, 98);
        let at = |frame: usize| [0, 1, 17, 40, 79].map(|b| f[frame * 80 + b]);
        // The quietest bins are rounding noise in both; the loud ones agree to four digits.
        close("fbank", &at(0)[..3], &[-5.894134, -4.168468, -9.000925], 2e-3);
        close("fbank", &at(57)[..3], &[-5.875842, -4.120068, -8.836189], 2e-3);
        close("fbank", &at(57)[3..], &[-15.94238, -15.94238], 0.6);
    }

    /// PyTorch's `stft` with reflect padding and a Hann window, then `sqrt(re^2 + im^2 + 1e-8)`.
    #[test]
    fn spectrogram_matches_pytorch() {
        let (s, frames) = spectrogram(&tones(16000), 2048, 640, 2048);
        assert_eq!((s.len(), frames), (1025 * 25, 25));
        let at = |frame: usize| [0, 16, 101, 554, 1024].map(|bin| s[bin * frames + frame]);
        close(
            "spectrogram",
            &at(0),
            &[9.903242, 93.88763, 93.22861, 14.86214, 0.06323631],
            2e-3,
        );
        close(
            "spectrogram",
            &at(12),
            &[0.01551294, 145.032, 102.2705, 25.38671, 0.0001],
            2e-3,
        );
    }
}

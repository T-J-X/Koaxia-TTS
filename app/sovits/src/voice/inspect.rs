//! Read-only measurements of the original mono samples, before Clip::prepare changes the rate.

use std::io::Read;
use std::path::Path;

use kafka_lux::dsp::{Wav, parse_wav, rms};
use rustfft::{FftPlanner, num_complex::Complex32};

use super::{Clip, fits};
use crate::dsp::hann_periodic;
use crate::{Error, Result};

/// A reference recording, numbered by the caller. No path, transcript or samples in the report.
/// Levels use full scale as zero and a floor of -180 dB for digital silence, as in sovits-say.
#[derive(Debug)]
pub struct ClipReport {
    pub sample_rate: u32,
    pub seconds: f64,
    pub rms_dbfs: f64,
    pub peak_dbfs: f64,
    /// RMS of the quietest and loudest tenths of the 20 ms windows.
    pub quiet_dbfs: f64,
    pub loud_dbfs: f64,
    /// Samples at 99.9% of full scale or higher in magnitude.
    pub near_full_scale: usize,
    /// Runs of three or more equal samples at a positive or negative peak.
    pub flat_peaks: usize,
    /// For comparison with a lower-rate original, power above its Nyquist frequency relative to all power.
    pub above_original_db: Option<f64>,
    pub advice: Vec<&'static str>,
}

fn db(level: f32) -> f64 {
    20.0 * f64::from(level).max(1e-9).log10()
}

impl ClipReport {
    /// Examine a WAV without loading any model. The shared reader's errors include paths, so use its
    /// parser directly. Limit the diagnostic read to a minute of stereo 192 kHz floats plus header room.
    pub fn read(path: &Path, original_rate: Option<u32>) -> Result<Self> {
        const LIMIT: u64 = 96 * 1024 * 1024;
        let mut data = Vec::new();
        std::fs::File::open(path)
            .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut data))
            .map_err(|e| Error::Io("cannot read this clip".into(), e))?;
        if data.len() as u64 > LIMIT {
            return Err(Error::Format("choose a WAV of at most 96 MiB for this check".into()));
        }
        let wav = parse_wav(&data).map_err(Error::Format)?;
        drop(data);
        Self::measure(&wav, original_rate)
    }

    /// Set original_rate only when comparing with an original recording at a known rate.
    /// The measurements never decide whether to encode a clip.
    pub fn measure(wav: &Wav, original_rate: Option<u32>) -> Result<Self> {
        Clip::check_input(wav)?;
        fits(wav, false)?;
        let samples = &wav.samples;
        if samples.is_empty() {
            return Err(Error::Format("the clip has no samples".into()));
        }
        let sample_rate = wav.sample_rate;
        let low = samples.iter().copied().fold(f32::INFINITY, f32::min);
        let high = samples.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let peak = low.abs().max(high.abs());
        let near_full_scale = samples.iter().filter(|s| s.abs() >= 0.999).count();
        // A single full-scale sample can be a clean peak. Look for repeated flat tops, including
        // those left after a clipped recording was turned down. Zero runs in pauses never count.
        let mut flat_peaks = 0;
        let mut sustained_peaks = 0;
        let mut sustained_samples = 0;
        for run in samples.chunk_by(|a, b| a == b) {
            let &[v, _, _, ..] = run else { continue };
            if (v > 0.0 && v == high) || (v < 0.0 && v == low) {
                flat_peaks += 1;
                // At high rates even a clean, rounded waveform can have many identical samples.
                // Count every run, but only use those lasting at least 0.25 ms for the warning.
                if run.len() >= (sample_rate as usize).div_ceil(4_000) {
                    sustained_peaks += 1;
                    sustained_samples += run.len();
                }
            }
        }

        let mut advice = Vec::new();
        if fits(wav, true).is_err() {
            advice.push("For the main clip, choose a complete line of 3 to 10 seconds.");
        }
        // With a peak below -45 dBFS, no window can reach sovits-say's threshold for speech.
        if peak == 0.0 {
            advice.push("This clip is silent in mono. Check the microphone and channels, then record again.");
        } else if low == high {
            advice.push("The mono signal never changes. Check the microphone and channels, then record again.");
        } else if db(peak) < -45.0 {
            advice.push("Even the peak is very quiet. Check the microphone level or choose a clearer take.");
        } else if sustained_peaks >= 3 && sustained_samples >= samples.len().div_ceil(200) {
            advice.push("Repeated flat peaks suggest clipping. Try the original or record again at a lower level.");
        } else if peak > 1.0 {
            advice.push("The peak exceeds full scale. Check the level before saving as PCM.");
        }

        let mut windows: Vec<_> = samples
            .chunks_exact((sample_rate as usize + 25) / 50)
            .map(rms)
            .collect();
        if windows.is_empty() {
            windows.push(rms(samples));
        }
        windows.sort_unstable_by(f32::total_cmp);
        let tenth = windows.len().div_ceil(10);
        Ok(Self {
            sample_rate,
            seconds: samples.len() as f64 / f64::from(sample_rate),
            rms_dbfs: db(rms(samples)),
            peak_dbfs: db(peak),
            quiet_dbfs: db(rms(&windows[..tenth])),
            loud_dbfs: db(rms(&windows[windows.len() - tenth..])),
            near_full_scale,
            flat_peaks,
            above_original_db: original_rate.and_then(|rate| above_original(wav, peak, rate)),
            advice,
        })
    }
}

/// Compare with an actual original, without trying to infer a recording's history from its spectrum.
/// Half-overlapping Hann windows. Count DC and Nyquist once and every other bin with its mirror.
fn above_original(wav: &Wav, peak: f32, original_rate: u32) -> Option<f64> {
    const N: usize = 2048;
    if original_rate == 0 || original_rate >= wav.sample_rate || peak == 0.0 || wav.samples.len() < N {
        return None;
    }
    let window = hann_periodic(N);
    let fft = FftPlanner::<f32>::new().plan_fft_forward(N);
    let mut buf = vec![Complex32::default(); N];
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut total = 0.0;
    let mut above = 0.0;
    let edge = N / 2 * original_rate as usize / wav.sample_rate as usize;
    for frame in wav.samples.windows(N).step_by(N / 2) {
        for ((b, &x), &w) in buf.iter_mut().zip(frame).zip(&window) {
            *b = Complex32::new((x / peak) * w, 0.0);
        }
        fft.process_with_scratch(&mut buf, &mut scratch);
        for (i, bin) in buf[..=N / 2].iter().enumerate() {
            let energy = f64::from(bin.norm_sqr()) * if i == 0 || i == N / 2 { 1.0 } else { 2.0 };
            total += energy;
            if i > edge {
                above += energy;
            }
        }
    }
    (total > 0.0).then(|| 10.0 * (above / total).max(1e-18).log10())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone() -> Wav {
        Wav {
            sample_rate: 24_000,
            samples: (0..72_000)
                .map(|i| (std::f32::consts::TAU * (i % 24) as f32 / 24.0).sin())
                .collect(),
        }
    }

    #[test]
    fn full_scale_is_not_enough_to_call_a_peak_clipped() {
        let mut wav = tone();
        let clean = ClipReport::measure(&wav, None).unwrap();
        assert!((clean.rms_dbfs + 3.0103).abs() < 0.001);
        assert_eq!(clean.near_full_scale, 6000);
        assert_eq!(clean.flat_peaks, 0);
        assert!(clean.advice.is_empty());
        // A single flat peak and a quiet tail. Neither should trigger the warning.
        wav.samples[60_000..].fill(0.0);
        wav.samples[60_000..60_005].fill(1.0);
        let sparse = ClipReport::measure(&wav, None).unwrap();
        assert_eq!(sparse.flat_peaks, 1);
        assert_eq!(sparse.quiet_dbfs, -180.0);
        assert!((sparse.loud_dbfs + 3.0103).abs() < 0.001);
        assert!(sparse.advice.is_empty());
    }

    #[test]
    fn rounding_a_clean_low_tone_at_a_high_rate_can_also_leave_flat_peaks() {
        // 80 Hz at 192 kHz, encoded as PCM16. Rounding alone leaves 11 equal samples at each peak.
        let cycle: Vec<_> = (0..2400)
            .map(|i| ((std::f64::consts::TAU * i as f64 / 2400.0).sin() * 4096.0).round() as f32 / 32768.0)
            .collect();
        let wav = Wav {
            sample_rate: 192_000,
            samples: cycle.repeat(240),
        };
        let report = ClipReport::measure(&wav, None).unwrap();
        assert_eq!(report.flat_peaks, 480);
        assert!(report.advice.is_empty());
    }

    #[test]
    fn repeated_flat_peaks_remain_after_turning_a_clipped_take_down() {
        for gain in [1.0, 0.25] {
            let mut wav = tone();
            for x in &mut wav.samples {
                *x = (2.0 * *x).clamp(-1.0, 1.0) * gain;
            }
            let report = ClipReport::measure(&wav, None).unwrap();
            assert_eq!(report.flat_peaks, 6000);
            assert_eq!(report.near_full_scale == 0, gain < 1.0);
            assert!(report.advice.iter().any(|note| note.contains("clipping")));
        }
    }

    #[test]
    fn quiet_silent_and_invalid_inputs() {
        let mut wav = tone();
        wav.samples.iter_mut().for_each(|x| *x *= 0.001);
        let report = ClipReport::measure(&wav, None).unwrap();
        assert!(report.advice[0].contains("very quiet"));
        wav.samples.fill(0.0);
        let report = ClipReport::measure(&wav, Some(16_000)).unwrap();
        assert!(report.advice[0].contains("silent"));
        assert_eq!(report.above_original_db, None);
        wav.samples[0] = 1.2;
        let report = ClipReport::measure(&wav, None).unwrap();
        assert!(report.advice[0].contains("exceeds full scale"));
        wav.samples[0] = f32::NAN;
        assert!(ClipReport::measure(&wav, None).is_err());
        wav.samples.clear();
        assert!(ClipReport::measure(&wav, None).is_err());
        wav.samples.push(0.25);
        assert!(ClipReport::measure(&wav, None).unwrap().advice[0].contains("3 to 10"));
        wav.sample_rate = 0;
        assert!(ClipReport::measure(&wav, None).is_err());
    }

    #[test]
    fn measured_power_above_the_original_band_does_not_make_a_quality_judgement() {
        let mut wav = tone();
        // A 16 kHz original sets an 8 kHz limit. The pure 1 kHz tone has no energy there.
        let power = |w: &Wav, rate| ClipReport::measure(w, Some(rate)).unwrap().above_original_db;
        assert!(power(&wav, 16_000).unwrap() < -100.0);
        // Equal energy at 1 and 9 kHz puts half the power above the original's limit.
        for (i, x) in wav.samples.iter_mut().enumerate() {
            let high = (std::f32::consts::TAU * (i % 8) as f32 * 3.0 / 8.0).sin();
            *x = (*x + high) / 2.0;
        }
        let report = ClipReport::measure(&wav, Some(16_000)).unwrap();
        assert!((report.above_original_db.unwrap() + 3.0103).abs() < 0.001);
        assert!(report.advice.is_empty());
        assert_eq!(power(&wav, 24_000), None);
    }
}

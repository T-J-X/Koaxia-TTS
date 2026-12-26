//! A phase-continuous pulse/noise source and a short symmetric, time-varying
//! FIR filter. Inference and synthesis advance one phone at a time. No FFT,
//! waveform lookup, teacher or full utterance buffer on the streaming path.

use std::collections::VecDeque;
use std::f32::consts::{LN_2, PI, TAU};
use std::io;

use crate::model::{ANCHORS, CEPSTRA, Model, OUTPUTS, STRIDE};
use crate::text::Phone;

const RATE: usize = 24_000;
pub const FRAME: usize = RATE / 50;
const BANDS: usize = 65; // every 125 Hz from DC to the teacher's 8 kHz Nyquist
const TAPS: usize = 96; // 191 taps after reflection, 95 samples of filter delay
const LENGTH: usize = 2 * TAPS - 1;
const END_PHONES: usize = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rendering {
    #[default]
    Original,
    Centered,
    PitchContrast,
    CenteredContrast,
    EnergyFir,
    VoicedContour,
}

/// Anchors are targets at the center of each interval. Bridge the previous
/// half-interval and the next, even if the phone duration changes. Round
/// center times up to whole samples and carry the exact remainder forward.
fn centered_interval(tail: &mut usize, width: usize) -> usize {
    let lead = width.div_ceil(2);
    std::mem::replace(tail, width - lead) + lead
}

pub struct Basis {
    spectrum: [[f32; BANDS]; CEPSTRA],
    response: [[f32; TAPS]; BANDS],
    correction: [f32; TAPS],
}

impl Basis {
    pub fn new() -> Self {
        let spectrum = std::array::from_fn(|j| {
            std::array::from_fn(|k| {
                if j == 0 {
                    1.
                } else {
                    2. * (PI * (j * k) as f32 / (BANDS - 1) as f32).cos()
                }
            })
        });
        let n = (TAPS * 2) as f32;
        let taper: [f32; TAPS] = std::array::from_fn(|j| 0.5 + 0.5 * (TAU * j as f32 / n).cos());
        let response = std::array::from_fn(|k| {
            std::array::from_fn(|j| {
                let edge = if k == 0 || k == BANDS - 1 { 1. } else { 2. };
                // The center tap is accumulated twice by the symmetric convolution.
                let center = if j == 0 { 0.5 } else { 1. };
                edge * center * taper[j] * (TAU * (j * k) as f32 / n).cos() / n
            })
        });
        Self {
            spectrum,
            response,
            correction: taper.map(|w| 2. - w),
        }
    }

    fn kernel(&self, cepstrum: &[f32]) -> [f32; TAPS] {
        let mut log_gains = [0.; BANDS];
        for (&coefficient, row) in cepstrum.iter().zip(&self.spectrum) {
            for (value, basis) in log_gains.iter_mut().zip(row) {
                *value += coefficient * basis;
            }
        }
        let mut h = [0.; TAPS];
        for (log_gain, row) in log_gains.into_iter().zip(&self.response) {
            // Adjust white excitation power per Hz from 16 to 24 kHz.
            let gain = 1.5_f32.sqrt() * log_gain.clamp(-14., 1.).exp();
            for (tap, basis) in h.iter_mut().zip(row) {
                *tap += gain * basis;
            }
        }
        h
    }

    /// One residual correction to the Hann taper: w(2-w) = 1 - (1-w)^2.
    /// Match the original FIR's energy for white excitation at this anchor.
    /// The mirrored convolution uses twice the stored center coefficient.
    fn correct_taper(&self, h: &mut [f32; TAPS]) {
        let mut before = 0.;
        let mut after = 0.;
        for (j, (tap, factor)) in h.iter_mut().zip(&self.correction).enumerate() {
            let weight = if j == 0 { 4. } else { 2. };
            before += weight * *tap * *tap;
            *tap *= *factor;
            after += weight * *tap * *tap;
        }
        if after > 0. {
            let scale = (before / after).sqrt();
            for tap in h {
                *tap *= scale;
            }
        }
    }
}

struct Source {
    phase: f32,
    carry: f32,
    seed: u32,
    pitch: f32,
    pitch_log_mean: Option<f32>,
    voicing: f32,
    kernel: [f32; TAPS],
    history: [f32; 2 * LENGTH],
    cursor: usize,
}

impl Source {
    fn new() -> Self {
        Self {
            phase: 0.75,
            carry: 0.,
            seed: 1234,
            pitch: 180.,
            pitch_log_mean: None,
            voicing: 0.,
            kernel: [0.; TAPS],
            history: [0.; 2 * LENGTH],
            cursor: 0,
        }
    }

    /// Expand learned deviations from recent voiced pitch. Ignore unvoiced
    /// anchors and initialize at the first voiced one after each pause.
    /// This does not feed the manual punctuation curve back into the mean.
    fn contrast(&mut self, log_pitch: f32, voicing: f32, interval: usize) -> f32 {
        if voicing < 0.5 {
            return log_pitch;
        }
        let center = self.pitch_log_mean.get_or_insert(log_pitch);
        let delta = log_pitch - *center;
        let elapsed = interval as f32 / RATE as f32;
        *center += delta * voicing * elapsed / (0.35 + elapsed);
        let limit = 2. * LN_2 / 12.;
        log_pitch + voicing * (0.6 * delta).clamp(-limit, limit)
    }

    fn excite(&mut self) -> f32 {
        let step = self.pitch / RATE as f32;
        let mut pulse = self.carry - step.sqrt();
        self.carry = 0.;
        self.phase += step;
        if self.phase >= 1. {
            self.phase -= 1.;
            // Fractional pulse timing to reduce high-frequency pitch jitter.
            let fraction = self.phase / step;
            pulse += fraction / step.sqrt();
            self.carry = (1. - fraction) / step.sqrt();
        }
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let noise = self.seed as i32 as f32 * (3_f32.sqrt() / 2147483648.);
        let voiced = self.voicing.clamp(0., 1.);
        pulse * voiced + noise * (1. - voiced * voiced).sqrt()
    }

    fn block(&mut self, n: usize, pitch: f32, voiced: f32, target: [f32; TAPS], sink: &mut Sink<'_>) -> io::Result<()> {
        let step = 1. / n as f32;
        let delta: [f32; TAPS] = std::array::from_fn(|i| (target[i] - self.kernel[i]) * step);
        let dp = (pitch - self.pitch) * step;
        let dv = (voiced - self.voicing) * step;
        for _ in 0..n {
            self.pitch += dp;
            self.voicing += dv;
            let value = self.excite();
            // Mirrored history gives a contiguous FIR window even on wrap.
            self.history[self.cursor] = value;
            self.history[self.cursor + LENGTH] = value;
            let center = self.cursor + TAPS - 1;
            let mut sample = 0.;
            for (i, (h, change)) in self.kernel.iter_mut().zip(&delta).enumerate() {
                *h += change;
                sample += *h * (self.history[center - i] + self.history[center + i]);
            }
            self.cursor = if self.cursor == 0 { LENGTH - 1 } else { self.cursor - 1 };
            // Fixed headroom, no utterance-level normalisation or lookahead.
            sink.push(((sample * 0.5).clamp(-1., 1.) * 32767.) as i16)?;
        }
        self.pitch = pitch;
        self.voicing = voiced;
        self.kernel = target;
        Ok(())
    }
}

struct Sink<'a> {
    output: &'a mut dyn FnMut(&[i16]) -> io::Result<()>,
    frame: [i16; FRAME],
    pending: usize,
}

impl Sink<'_> {
    fn push(&mut self, sample: i16) -> io::Result<()> {
        self.frame[self.pending] = sample;
        self.pending += 1;
        if self.pending == FRAME {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.pending > 0 {
            (self.output)(&self.frame[..self.pending])?;
            self.pending = 0;
        }
        Ok(())
    }
}

fn pitch_ratio(next: &[Phone]) -> f32 {
    // Explicit experimental phrasing, independent of the learned contour.
    for (i, segment) in next.iter().take(END_PHONES).enumerate() {
        if segment.id == 0 {
            let semitones = match segment.pause {
                b'?' => 4.,
                b'!' => 2.,
                b',' => 1.,
                _ => -1.5,
            };
            return (semitones * (END_PHONES - i) as f32 / 60.).exp2();
        }
    }
    1.
}

fn anchor_width(log_seconds: f32) -> usize {
    (log_seconds.exp().clamp(0.02, 0.26) * RATE as f32 / ANCHORS as f32).round() as usize
}

fn voiced_weight(samples: usize, voicing: f32) -> f32 {
    let v = voicing.clamp(0., 1.);
    samples as f32 * v * v
}

fn phone_weight(prediction: &[f32; OUTPUTS]) -> f32 {
    let n = anchor_width(prediction[0]);
    prediction[1..]
        .as_chunks::<STRIDE>()
        .0
        .iter()
        .map(|anchor| voiced_weight(n, anchor[1]))
        .sum()
}

fn contour_semitones(mark: u8, u: f32) -> f32 {
    let s = u * u * (3. - 2. * u);
    match mark {
        b'?' => 4. * s,
        b'!' => 32. * u * u * (1. - u) * (1. - u) - 1.5 * s,
        b',' => s,
        _ => -1.5 * s,
    }
}

/// Only the final five phones need a shared clock. Hold at most four
/// future predictions, never across a pause. Every phone is predicted once.
struct VoicedContour {
    pending: VecDeque<[f32; OUTPUTS]>,
    mark: u8,
    total: f32,
    elapsed: f32,
}

impl VoicedContour {
    fn new() -> Self {
        Self {
            pending: VecDeque::with_capacity(END_PHONES - 1),
            mark: 0,
            total: 0.,
            elapsed: 0.,
        }
    }

    fn prediction(&mut self, next: &[Phone], mut predict: impl FnMut(usize) -> [f32; OUTPUTS]) -> [f32; OUTPUTS] {
        if let Some(cached) = self.pending.pop_front() {
            return cached;
        }
        self.total = 0.;
        self.elapsed = 0.;
        let current = predict(0);
        if let Some(distance) = next.iter().take(END_PHONES).position(|phone| phone.id == 0) {
            self.mark = next[distance].pause;
            self.total = phone_weight(&current);
            for offset in 1..=distance {
                let future = predict(offset);
                self.total += phone_weight(&future);
                self.pending.push_back(future);
            }
        }
        current
    }

    fn ratio(&mut self, samples: usize, voicing: f32, fallback: f32) -> f32 {
        if self.total == 0. {
            return fallback;
        }
        let weight = voiced_weight(samples, voicing);
        let u = ((self.elapsed + 0.5 * weight) / self.total).clamp(0., 1.);
        self.elapsed += weight;
        (contour_semitones(self.mark, u) / 12.).exp2()
    }
}

pub fn render(
    model: &Model<'_>,
    basis: &Basis,
    line: &[u8],
    rendering: Rendering,
    output: &mut dyn FnMut(&[i16]) -> io::Result<()>,
) -> io::Result<()> {
    let plan = model.dictionary.plan(line)?;
    let mut sink = Sink {
        output,
        frame: [0; FRAME],
        pending: 0,
    };
    let mut source = Source::new();
    let mut tail = 0;
    let mut contour = (rendering == Rendering::VoicedContour).then(VoicedContour::new);
    for i in 1..plan.len() {
        let phone = plan[i];
        if phone.id == 0 {
            if tail > 0 {
                // Hold the last target through the end of its interval.
                // Keep the original five-ms release and all pauses intact.
                source.block(tail, source.pitch, source.voicing, source.kernel, &mut sink)?;
                tail = 0;
            }
            source.block(RATE / 200, source.pitch, 0., [0.; TAPS], &mut sink)?;
            if i + 1 < plan.len() {
                let ms = if matches!(phone.pause, b',' | b';' | b':') {
                    120
                } else {
                    220
                };
                for _ in 0..ms * RATE / 1000 {
                    sink.push(0)?;
                }
                source = Source::new();
            }
            continue;
        }
        // The plan always has a final sentinel and a leading pause.
        let predict = |offset: usize| {
            let j = i + offset;
            model.predict(plan[j - 1], plan[j], plan[j + 1])
        };
        let next = &plan[i + 1..];
        let y = match &mut contour {
            Some(clock) => clock.prediction(next, predict),
            None => predict(0),
        };
        let n = anchor_width(y[0]);
        let fallback = pitch_ratio(next);
        for anchor in y[1..].as_chunks::<STRIDE>().0 {
            let interval = if matches!(rendering, Rendering::Centered | Rendering::CenteredContrast) {
                centered_interval(&mut tail, n)
            } else {
                n
            };
            let voiced = anchor[1].clamp(0., 1.);
            let ratio = match &mut contour {
                Some(clock) => clock.ratio(interval, voiced, fallback),
                None => fallback,
            };
            let log_pitch = if matches!(rendering, Rendering::PitchContrast | Rendering::CenteredContrast) {
                source.contrast(anchor[0], voiced, interval)
            } else {
                anchor[0]
            };
            let pitch = (log_pitch.exp() * ratio).clamp(95., 360.);
            let mut h = basis.kernel(&anchor[2..]);
            if rendering == Rendering::EnergyFir {
                basis.correct_taper(&mut h);
            }
            source.block(interval, pitch, voiced, h, &mut sink)?;
        }
    }
    sink.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contour_uses_weighted_midpoints_and_skips_unvoiced_time() {
        let mut clock = VoicedContour::new();
        clock.mark = b'?';
        clock.total = 240.;
        let semitones = |ratio: f32| 12. * ratio.log2();
        // 120 samples at full voicing and 480 at half voicing have
        // equal weight. Their midpoints are 1/4 and 3/4 of the clock.
        assert!((semitones(clock.ratio(120, 1., 1.)) - 0.625).abs() < 1e-5);
        assert!((semitones(clock.ratio(600, 0., 1.)) - 2.).abs() < 1e-5);
        assert!((semitones(clock.ratio(480, 0.5, 1.)) - 3.375).abs() < 1e-5);
        assert_eq!(clock.elapsed, clock.total);
    }

    #[test]
    fn contour_predicts_each_phone_once_and_stops_at_the_pause() {
        let mut clock = VoicedContour::new();
        let mut next = [Phone::default(); 6];
        for phone in &mut next[..5] {
            phone.id = 1;
        }
        next[5].pause = b'?';
        let mut calls = 0;
        for i in 0..6 {
            let row = clock.prediction(&next[i..], |offset| {
                calls += 1;
                let mut y = [0.; OUTPUTS];
                y[0] = 0.060_f32.ln();
                for anchor in y[1..].as_chunks_mut::<STRIDE>().0 {
                    anchor[0] = (i + offset) as f32;
                    anchor[1] = 1.;
                }
                y
            });
            assert_eq!(row[1], i as f32);
            assert_eq!(calls, if i == 0 { 1 } else { 6 });
            assert!(clock.pending.len() < END_PHONES);
        }
        assert!(clock.pending.is_empty());
        assert_eq!(clock.mark, b'?');
        assert_eq!(clock.total, 7200.);
        // A new one-phone phrase has no voiced samples. No previous
        // phrase's weight may survive, and no division by zero is needed.
        clock.prediction(&[Phone::default()], |_| [0.; OUTPUTS]);
        assert_eq!(clock.total, 0.);
        assert_eq!(clock.ratio(80, 0., 1.125), 1.125);
    }

    #[test]
    fn question_rises_and_exclamation_peaks_then_falls() {
        for mark in [b'?', b'!', b'.', b','] {
            assert_eq!(contour_semitones(mark, 0.), 0.);
        }
        assert_eq!(contour_semitones(b'?', 1.), 4.);
        assert_eq!(contour_semitones(b'!', 0.5), 1.25);
        assert_eq!(contour_semitones(b'!', 1.), -1.5);
        assert_eq!(contour_semitones(b'.', 1.), -1.5);
        assert_eq!(contour_semitones(b',', 1.), 1.);
    }

    fn impulse_energy(h: &[f32; TAPS]) -> f64 {
        (0..LENGTH)
            .map(|i| {
                let lag = i.abs_diff(TAPS - 1);
                let value = f64::from(h[lag]) * if lag == 0 { 2. } else { 1. };
                value * value
            })
            .sum()
    }

    #[test]
    fn corrected_taper_preserves_mirrored_energy_and_silence() {
        let basis = Basis::new();
        let mut silence = [0.; TAPS];
        basis.correct_taper(&mut silence);
        assert_eq!(silence, [0.; TAPS]);

        let mut h = [0.; TAPS];
        h[0] = 0.5;
        h[TAPS / 2] = 0.25;
        let energy = impulse_energy(&h);
        assert!((energy - 1.125).abs() < 1e-9);
        basis.correct_taper(&mut h);
        assert!((impulse_energy(&h) / energy - 1.).abs() < 1e-6);
        // At half the window radius w = 0.5, so the relative gain is 1.5.
        assert!((h[TAPS / 2] / h[0] - 0.75).abs() < 1e-6);
    }

    #[test]
    fn single_bin_fixture_recovers_contrast_at_equal_energy() {
        let basis = Basis::new();
        let original = basis.response[16];
        let mut corrected = original;
        basis.correct_taper(&mut corrected);
        let at_bin = |h: &[f32; TAPS], bin: f32| {
            h.iter()
                .enumerate()
                .map(|(j, tap)| 2. * tap * (TAU * j as f32 * bin / (2 * TAPS) as f32).cos())
                .sum::<f32>()
        };
        assert!((impulse_energy(&corrected) / impulse_energy(&original) - 1.).abs() < 1e-5);
        assert!((at_bin(&original, 16.) - 0.5).abs() < 1e-5);
        assert!(at_bin(&corrected, 16.) > at_bin(&original, 16.));
        assert!(at_bin(&corrected, 17.).abs() < at_bin(&original, 17.).abs());
        // One correction introduces a second-neighbor sidelobe. Bound it.
        assert!(at_bin(&corrected, 18.).abs() < 1. / 16.);
    }

    #[test]
    fn midpoint_times_conserve_samples_across_width_changes() {
        let mut tail = 0;
        let mut total = 0;
        for (width, center) in [(101, 51), (101, 152), (80, 242), (97, 331)] {
            total += centered_interval(&mut tail, width);
            assert_eq!(total, center);
        }
        assert_eq!(total + tail, 101 + 101 + 80 + 97);
    }

    #[test]
    fn pitch_contrast_is_causal_and_bounded() {
        let mut source = Source::new();
        let low = 120_f32.ln();
        let high = 220_f32.ln();
        assert_eq!(source.contrast(high, 0.1, 240), high);
        assert_eq!(source.contrast(low, 1., 240), low);
        let rise = source.contrast(high, 1., 240);
        assert!(((rise - high) * 12. / LN_2 - 2.).abs() < 1e-5);
        for _ in 0..400 {
            source.contrast(high, 1., 240);
        }
        assert!((source.contrast(high, 1., 240) - high).abs() < 0.001);
        let fall = source.contrast(low, 1., 240);
        assert!(((fall - low) * 12. / LN_2 + 2.).abs() < 1e-5);
        assert_eq!(Source::new().contrast(high, 1., 240), high);
    }

    #[test]
    fn flat_envelope_reconstructs_the_teacher_band() {
        let mut cepstrum = [0.; CEPSTRA];
        cepstrum[0] = 0.5_f32.ln();
        let kernel = Basis::new().kernel(&cepstrum);
        let response = |hz: f32| {
            kernel
                .iter()
                .enumerate()
                .map(|(lag, gain)| 2. * gain * (TAU * hz * lag as f32 / RATE as f32).cos())
                .sum::<f32>()
        };
        assert!((response(1000.) - 0.5 * 1.5_f32.sqrt()).abs() < 1e-4);
        assert!(response(11000.).abs() < 1e-4);
    }
}

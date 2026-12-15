//! PCM conversion for the fallback voice: whatever format its engine writes (Piper's 22050 Hz,
//! a Windows voice's 16 kHz, 8 or 16 bits, mono or stereo) to the 24 kHz 16-bit mono this voice
//! told SAPI it writes. Streaming: input arrives in pieces of any size.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputFormat {
    pub rate: u32,
    pub channels: u16,
    pub bits: u16,
}

impl InputFormat {
    pub fn supported(&self) -> bool {
        self.rate >= 4000 && self.rate <= 192_000 && (1..=8).contains(&self.channels) && matches!(self.bits, 8 | 16)
    }

    fn frame_bytes(&self) -> usize {
        self.channels as usize * (self.bits as usize / 8)
    }
}

/// Converts and resamples (linear interpolation; plenty for a fallback voice).
pub struct Converter {
    format: InputFormat,
    out_rate: u32,
    gain: f32,
    pending: Vec<u8>,
    /// Position of the next output sample, in input samples, relative to `previous`.
    position: f64,
    previous: Option<f32>,
}

impl Converter {
    pub fn new(format: InputFormat, out_rate: u32, gain: f32) -> Self {
        Converter {
            format,
            out_rate,
            gain,
            pending: Vec::new(),
            position: 0.0,
            previous: None,
        }
    }

    fn mono(&self, frame: &[u8]) -> f32 {
        let channels = self.format.channels as usize;
        let sum: f32 = match self.format.bits {
            8 => frame.iter().map(|&b| (b as f32 - 128.0) / 128.0).sum(),
            _ => frame
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&p| i16::from_le_bytes(p) as f32 / 32768.0)
                .sum(),
        };
        sum / channels as f32
    }

    /// Feeds raw bytes; returns the output samples they complete.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<i16> {
        self.pending.extend_from_slice(bytes);
        let frame = self.format.frame_bytes();
        let whole = self.pending.len() / frame * frame;
        let input: Vec<f32> = self.pending[..whole]
            .chunks_exact(frame)
            .map(|f| self.mono(f))
            .collect();
        self.pending.drain(..whole);
        let step = self.format.rate as f64 / self.out_rate as f64;
        let mut out = Vec::with_capacity((input.len() as f64 / step) as usize + 2);
        for sample in input {
            let Some(previous) = self.previous else {
                // The very first input sample is the first output sample.
                self.previous = Some(sample);
                out.push(to_i16(sample * self.gain));
                self.position = step;
                continue;
            };
            // Output samples between `previous` (at 0) and `sample` (at 1).
            while self.position <= 1.0 {
                let t = self.position as f32;
                out.push(to_i16((previous + (sample - previous) * t) * self.gain));
                self.position += step;
            }
            self.position -= 1.0;
            self.previous = Some(sample);
        }
        out
    }
}

fn to_i16(x: f32) -> i16 {
    (x * 32767.0).round().clamp(-32768.0, 32767.0) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, seconds: f32, freq: f32) -> Vec<i16> {
        (0..(rate as f32 * seconds) as usize)
            .map(|i| ((2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin() * 16000.0) as i16)
            .collect()
    }

    fn bytes(samples: &[i16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    fn crossings_per_second(samples: &[i16], rate: u32) -> f32 {
        let c = samples.windows(2).filter(|w| (w[0] >= 0) != (w[1] >= 0)).count();
        c as f32 / 2.0 / (samples.len() as f32 / rate as f32)
    }

    #[test]
    fn resamples_22050_to_24000_keeping_pitch_and_length() {
        let input = sine(22050, 1.0, 440.0);
        let mut conv = Converter::new(
            InputFormat {
                rate: 22050,
                channels: 1,
                bits: 16,
            },
            24000,
            1.0,
        );
        let mut out = Vec::new();
        for piece in bytes(&input).chunks(777) {
            out.extend(conv.push(piece));
        }
        assert!((out.len() as i64 - 24000).abs() <= 2, "{}", out.len());
        assert!((crossings_per_second(&out, 24000) - 440.0).abs() < 3.0);
    }

    #[test]
    fn stereo_8bit_and_gain() {
        let fmt = InputFormat {
            rate: 24000,
            channels: 2,
            bits: 8,
        };
        let mut conv = Converter::new(fmt, 24000, 0.5);
        // left at +64 (0.5), right at -64 (-0.5): mono 0; then twice both at +64.
        let out = conv.push(&[192, 64, 192, 192, 192, 192]);
        assert_eq!(out, vec![0, to_i16(0.25), to_i16(0.25)]);
    }

    #[test]
    fn same_rate_is_identity() {
        let input = sine(24000, 0.1, 300.0);
        let mut conv = Converter::new(
            InputFormat {
                rate: 24000,
                channels: 1,
                bits: 16,
            },
            24000,
            1.0,
        );
        let out = conv.push(&bytes(&input));
        assert_eq!(out.len(), input.len());
        assert!(out.iter().zip(&input).all(|(a, b)| (*a as i32 - *b as i32).abs() <= 1));
    }

    #[test]
    fn supported_formats() {
        assert!(
            InputFormat {
                rate: 22050,
                channels: 1,
                bits: 16
            }
            .supported()
        );
        assert!(
            !InputFormat {
                rate: 22050,
                channels: 1,
                bits: 32
            }
            .supported()
        );
        assert!(
            !InputFormat {
                rate: 0,
                channels: 1,
                bits: 16
            }
            .supported()
        );
    }
}

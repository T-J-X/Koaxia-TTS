//! Streaming time stretch (WSOLA) for WoW's speed setting: a port of `server/kafkatts/stretch.py`.
//! `server/tests/voice_vectors.json` holds both to the same sound.
//!
//! Playing the sound faster would raise her pitch. This cuts it into overlapping windows and lays them down closer
//! together (faster) or further apart (slower), each moved a little so that its wave lines up with what is already
//! there. Pitch and timbre stay.

use std::f64::consts::TAU;

/// 40 ms at 24 kHz.
const FRAME: usize = 960;
const HOP: usize = FRAME / 2;
/// How far a window may move: 12 ms.
const SEARCH: i64 = 288;

/// WoW's speed (-10 to 10) as a factor of the pace: 0.4 to 2.5 (`rate_to_speed`).
pub fn speed_of(rate: i64) -> f64 {
    3f64.powf(rate.clamp(-10, 10) as f64 / 10.0).clamp(0.4, 2.5)
}

/// One sentence's stretch. All positions count samples of the input from its start.
pub struct Wsola {
    speed: f64,
    window: Vec<f32>,
    buffer: Vec<f32>,
    /// Where `buffer` begins.
    offset: i64,
    /// Where the next window would come from if it did not move.
    position: f64,
    /// Where the last one came from.
    previous: Option<i64>,
    tail: Vec<f32>,
    taken: usize,
    given: usize,
}

impl Wsola {
    pub fn new(speed: f64) -> Wsola {
        // Two of them, half a window apart, add up to 1.
        let window = (0..FRAME).map(|n| (0.5 - 0.5 * (TAU * n as f64 / FRAME as f64).cos()) as f32);
        Wsola {
            speed,
            window: window.collect(),
            buffer: Vec::new(),
            offset: 0,
            position: 0.0,
            previous: None,
            tail: vec![0.0; HOP],
            taken: 0,
            given: 0,
        }
    }

    /// At her own pace the sound goes through as it is.
    fn unchanged(&self) -> bool {
        (self.speed - 1.0).abs() < 1e-3
    }

    /// Takes `samples` and gives what can be laid down by now.
    pub fn push(&mut self, samples: &[f32]) -> Vec<f32> {
        if self.unchanged() {
            return samples.to_vec();
        }
        self.taken += samples.len();
        let out = self.lay_down(samples);
        self.given += out.len();
        out
    }

    /// The rest, once the input has ended: the whole output is then `input / speed` long.
    pub fn flush(&mut self) -> Vec<f32> {
        if self.unchanged() {
            return Vec::new();
        }
        let whole = (self.taken as f64 / self.speed).round_ties_even() as usize;
        let mut out = self.lay_down(&[0.0; FRAME + 2 * SEARCH as usize]);
        out.append(&mut self.tail);
        out.resize(whole.saturating_sub(self.given), 0.0);
        self.given = whole;
        out
    }

    fn lay_down(&mut self, samples: &[f32]) -> Vec<f32> {
        self.buffer.extend_from_slice(samples);
        let mut out = Vec::new();
        while self.offset + self.buffer.len() as i64 >= self.needed() {
            self.step(&mut out);
        }
        out
    }

    fn nominal(&self) -> i64 {
        self.position.round_ties_even() as i64
    }

    /// How much input the next window needs, wherever it moves to.
    fn needed(&self) -> i64 {
        let need = self.nominal() + SEARCH + FRAME as i64;
        self.previous.map_or(need, |p| need.max(p + (HOP + FRAME) as i64))
    }

    fn from(&self, position: i64, len: usize) -> &[f32] {
        let at = (position - self.offset) as usize;
        &self.buffer[at..at + len]
    }

    /// Where, near its place, the next window continues the last one best.
    fn best(&self) -> i64 {
        let nominal = self.nominal();
        let Some(previous) = self.previous else {
            return nominal;
        };
        let target = self.from(previous + HOP as i64, HOP);
        if target.iter().all(|&s| s == 0.0) {
            return nominal;
        }
        let first = self.offset.max(nominal - SEARCH);
        let mut best = (first, f32::NEG_INFINITY);
        for at in first..=nominal + SEARCH {
            let there = self.from(at, HOP);
            let (mut alike, mut energy) = (0.0f32, 0.0f32);
            for (a, b) in there.iter().zip(target) {
                alike += a * b;
                energy += a * a;
            }
            let fit = alike / (energy.sqrt() + 1e-6);
            if fit > best.1 {
                best = (at, fit);
            }
        }
        best.0
    }

    fn step(&mut self, out: &mut Vec<f32>) {
        let start = self.best();
        let frame: Vec<f32> = self
            .from(start, FRAME)
            .iter()
            .zip(&self.window)
            .map(|(s, w)| s * w)
            .collect();
        out.extend(frame[..HOP].iter().zip(&self.tail).map(|(new, old)| new + old));
        self.tail = frame[HOP..].to_vec();
        self.previous = Some(start);
        self.position += HOP as f64 * self.speed;
        // What no later window can reach goes.
        let keep = (self.position as i64 - SEARCH).min(start + HOP as i64) - 1;
        if keep > self.offset {
            self.buffer.drain(..(keep - self.offset) as usize);
            self.offset = keep;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stretched(sound: &[f32], speed: f64) -> Vec<f32> {
        let mut w = Wsola::new(speed);
        let mut out: Vec<f32> = sound.chunks(1111).flat_map(|c| w.push(c)).collect(); // odd pieces, as a voice gives them
        out.extend(w.flush());
        out
    }

    #[test]
    fn a_tone_keeps_its_pitch_and_loudness_at_every_speed() {
        let tone: Vec<f32> = (0..48_000)
            .map(|i| (0.5 * (TAU * 220.0 * f64::from(i) / 24_000.0).sin()) as f32)
            .collect();
        for rate in [-10, -3, 4, 10, 99] {
            let speed = speed_of(rate);
            let out = stretched(&tone, speed);
            assert_eq!(out.len(), (48_000.0 / speed).round_ties_even() as usize);
            let mid = &out[out.len() / 4..3 * out.len() / 4];
            let turns = mid.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
            let pitch = turns as f64 / 2.0 / (mid.len() as f64 / 24_000.0);
            assert!((pitch - 220.0).abs() < 3.0, "{pitch} Hz at {rate}");
            let loud = (mid.iter().map(|s| s * s).sum::<f32>() / mid.len() as f32).sqrt();
            assert!((loud - 0.3536).abs() < 0.03, "{loud} at {rate}");
        }
        assert_eq!((speed_of(-10), speed_of(0), speed_of(10)), (0.4, 1.0, 2.5));
        assert_eq!(stretched(&tone, 1.0), tone);
        // A sound shorter than one window, and none at all.
        assert_eq!(stretched(&tone[..100], 2.5).len(), 40);
        assert!(stretched(&[], 0.4).is_empty());
    }

    /// The same sound from stretch.py, a sample here and there (test_audio.py checks the file against it).
    #[test]
    fn it_gives_what_stretch_py_gives() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../server/tests/voice_vectors.json");
        let data: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut noise = 1u32;
        let sound: Vec<f32> = (0..24_000)
            .map(|i| {
                noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
                let t = f64::from(i) / 24_000.0;
                let voice = (TAU * (120.0 + 60.0 * t) * t).sin() * (0.5 + 0.4 * (TAU * 3.0 * t).sin());
                (0.5 * voice + 0.1 * (f64::from(noise) / f64::from(1u32 << 30) - 1.0)) as f32
            })
            .collect();
        let cases = data["stretch"].as_array().unwrap();
        assert!(cases.len() >= 4);
        for case in cases {
            let rate = case["rate"].as_i64().unwrap();
            let out = stretched(&sound, speed_of(rate));
            assert_eq!(out.len() as u64, case["length"].as_u64().unwrap(), "{rate}");
            for (i, want) in case["every_499th"].as_array().unwrap().iter().enumerate() {
                let got = out[i * 499];
                assert!(
                    (f64::from(got) - want.as_f64().unwrap()).abs() < 1e-3,
                    "{rate}: {i}: {got} {want}"
                );
            }
        }
    }
}

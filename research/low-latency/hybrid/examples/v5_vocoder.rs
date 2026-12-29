//! Public Turbo waveform stage only. The complete mel is already available.
//! Run offline with a local vocoder directory and the hash from its parent replay.
#![forbid(unsafe_code)]

use std::{collections::BTreeMap, env, fs, ops::Range, path::Path, time::Instant};

use kafka_lux::engine::{output, runtime, runtime_version};
use ort::{
    session::{Session, builder::GraphOptimizationLevel},
    value::TensorRef,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Read;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const BANDS: usize = 100;
const HOP: usize = 480;
const WINDOW: usize = 128;
const HALO: usize = 12;
const ROUNDS: usize = 20;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    frames: usize,
    window: usize,
    halo: usize,
    files: BTreeMap<String, String>,
}

fn sha256(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(64);
    for v in Sha256::digest(bytes) {
        write!(hex, "{v:02x}").expect("writing to a String is infallible");
    }
    hex
}

fn checked(path: &Path, digest: &str, limit: u64) -> Result<Vec<u8>> {
    let info = path.symlink_metadata()?;
    if !info.is_file() || info.len() == 0 || info.len() > limit {
        return Err("expected a bounded regular input".into());
    }
    let mut data = Vec::with_capacity(info.len() as usize);
    fs::File::open(path)?.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 != info.len() || sha256(&data) != digest {
        return Err("changed waveform input".into());
    }
    Ok(data)
}

fn samples(dir: &Path, receipt: &Receipt, name: &str, count: usize) -> Result<Vec<f32>> {
    let digest = receipt.files.get(name).ok_or("missing sample digest")?;
    let data = checked(&dir.join(name), digest, (count * 4) as u64)?;
    if data.len() != count * 4 {
        return Err("wrong sample count".into());
    }
    let (bytes, _) = data.as_chunks::<4>();
    let values = bytes.iter().copied().map(f32::from_le_bytes).collect::<Vec<_>>();
    if values.iter().any(|x| !x.is_finite()) {
        return Err("non-finite sample".into());
    }
    Ok(values)
}

/// No partial output at a synthetic right edge. At the real edge even the
/// last convolution must see the same zeros as the unpadded graph.
fn piece(at: usize, frames: usize) -> (Range<usize>, Range<usize>) {
    let from = at.saturating_sub(HALO);
    let end = frames.min(from + WINDOW);
    let upto = if end == frames { frames } else { end - HALO };
    (from..end, (at - from) * HOP..(upto - from) * HOP)
}

fn waveform(graph: &mut Session, mel: &[f32], fixed: bool, mut emit: impl FnMut(&[f32]) -> Result<()>) -> Result<()> {
    if mel.is_empty() || !mel.len().is_multiple_of(BANDS) {
        return Err("invalid mel dimensions".into());
    }
    let frames = mel.len() / BANDS;
    let mut at = 0;
    let mut block = vec![0.; if fixed { BANDS * WINDOW } else { 0 }];
    while at < frames {
        let (read, keep) = if fixed {
            piece(at, frames)
        } else {
            (0..frames, 0..frames * HOP)
        };
        let width = if fixed { WINDOW } else { frames };
        let mut mask = [0f32; WINDOW];
        let values = if fixed {
            mask[..read.len()].fill(1.);
            for (dst, band) in block.chunks_exact_mut(width).zip(mel.chunks_exact(frames)) {
                dst[..read.len()].copy_from_slice(&band[read.clone()]);
                // Leave any earlier tail in the tensor. Only the valid mask can hide it.
            }
            &block[..]
        } else {
            mel
        };
        let input = TensorRef::from_array_view(([1, BANDS, width], values))?;
        let outputs = if fixed {
            graph.run(ort::inputs![
                "mel" => input, "real" => TensorRef::from_array_view(([1, 1, width], &mask[..]))?,
            ])?
        } else {
            graph.run(ort::inputs!["mel" => input])?
        };
        let (shape, wave) = output(&outputs, "audio")?;
        if shape != [1, 1, (width * HOP) as i64]
            || wave.len() != width * HOP
            || wave.iter().any(|x| !(-1.0..=1.0).contains(x))
            || wave[read.len() * HOP..].iter().any(|&x| x != 0.)
        {
            return Err("invalid V5 samples, masking or output shape".into());
        }
        at += keep.len() / HOP;
        emit(&wave[keep])?;
    }
    Ok(())
}

#[derive(Default)]
struct Times {
    first_ms: Vec<f64>,
    wall_ms: Vec<f64>,
    continuous_ms: Vec<f64>,
    worst_error: f32,
    blocks: usize,
}

fn rank(values: &mut [f64]) -> [f64; 2] {
    values.sort_unstable_by(f64::total_cmp);
    [50, 95].map(|n| values[(values.len() * n).div_ceil(100) - 1])
}

impl Times {
    fn run(&mut self, graph: &mut Session, mel: &[f32], expected: &[f32], fixed: bool) -> Result<()> {
        let mut pcm = Vec::with_capacity(expected.len());
        let mut blocks = 0;
        let mut start = 0.0_f64;
        let began = Instant::now();
        waveform(graph, mel, fixed, |samples| {
            let previous = pcm.len();
            pcm.extend_from_slice(samples);
            let arrival = 1000. * began.elapsed().as_secs_f64();
            start = start.max(arrival - previous as f64 / 48.);
            if blocks == 0 {
                self.first_ms.push(arrival);
            }
            blocks += 1;
            Ok(())
        })?;
        self.wall_ms.push(1000. * began.elapsed().as_secs_f64());
        self.continuous_ms.push(start);
        if pcm.len() != expected.len() || blocks == 0 || self.blocks != 0 && self.blocks != blocks {
            return Err("changed waveform length or delivery count".into());
        }
        self.blocks = blocks;
        for (sample, wanted) in pcm.iter().zip(expected) {
            self.worst_error = self.worst_error.max((sample - wanted).abs());
        }
        if self.worst_error > 0.005 {
            return Err("outside the waveform parity tolerance".into());
        }
        Ok(())
    }

    fn summary(&mut self, frames: usize) -> Value {
        let rtf = self.wall_ms.iter().sum::<f64>() / (frames * 10 * self.wall_ms.len()) as f64;
        let stalls = self
            .first_ms
            .iter()
            .zip(&self.continuous_ms)
            .filter(|(a, b)| b > a)
            .count();
        json!({"blocks": self.blocks, "peak_abs": self.worst_error, "rtf": rtf,
            "would_stall": stalls, "continuous_ms_p50_p95": rank(&mut self.continuous_ms),
            "first_ms_p50_p95": rank(&mut self.first_ms), "wall_ms_p50_p95": rank(&mut self.wall_ms)})
    }
}

/// Exercise both sides of the first two window boundaries with shorter real inputs.
/// Shorter mels have their own edge, so use the dynamic graph as that oracle.
fn boundaries(graphs: &mut [Session; 2], mel: &[f32], frames: usize) -> Result<Value> {
    let mut peak = 0f32;
    let mut tested = Vec::new();
    for len in [1, HALO, WINDOW - HALO, WINDOW - 1, WINDOW, WINDOW + 1, 232, 233] {
        if len > frames {
            continue;
        }
        let prefix = mel
            .chunks_exact(frames)
            .flat_map(|band| &band[..len])
            .copied()
            .collect::<Vec<_>>();
        let mut reference = Vec::new();
        waveform(&mut graphs[0], &prefix, false, |x| {
            reference.extend_from_slice(x);
            Ok(())
        })?;
        let mut timed = Times::default();
        timed.run(&mut graphs[1], &prefix, &reference, true)?;
        peak = peak.max(timed.worst_error);
        tested.push(len);
    }
    let mut received = 0;
    let stopped = waveform(&mut graphs[1], mel, true, |_| {
        received += 1;
        Err("stop".into())
    });
    if received != 1 || stopped.err().is_none_or(|e| e.to_string() != "stop") {
        return Err("consumer cancellation was lost".into());
    }
    Ok(json!({"frames": tested, "peak_abs": peak, "callbacks_before_cancel": received}))
}

fn main() -> Result<()> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let [dir, digest] = args.as_slice() else {
        return Err("usage: v5_vocoder <private directory> <vocoder receipt sha256>".into());
    };
    let dir = Path::new(dir);
    let receipt: Receipt = serde_json::from_slice(&checked(
        &dir.join("receipt.json"),
        digest.to_str().unwrap_or(""),
        4096,
    )?)?;
    let frames = receipt.frames;
    if !(233..=4096).contains(&frames) || receipt.halo != HALO || receipt.window != WINDOW || receipt.files.len() != 4 {
        return Err("incompatible vocoder fixture".into());
    }
    let mel = samples(dir, &receipt, "mel.f32", frames * BANDS)?;
    let expected = samples(dir, &receipt, "audio.f32", frames * HOP)?;
    let env = runtime(None)?;
    let open = |name: &str| -> Result<Session> {
        let path = dir.join(name);
        let pin = receipt.files.get(name).ok_or("missing graph digest")?;
        let data = checked(&path, pin, 70_000_000)?;
        // Match the app's CPU builder while loading exactly the bytes we verified.
        let mut builder = Session::builder(&env)?
            .with_optimization_level(GraphOptimizationLevel::All)
            .map_err(|e| e.to_string())?
            .with_intra_threads(2)
            .map_err(|e| e.to_string())?;
        Ok(builder.commit_from_memory(&data)?)
    };
    let mut graphs = [open("whole.onnx")?, open("window.onnx")?];
    let mut times = [Times::default(), Times::default()];
    for n in 0..=ROUNDS {
        for i in [n % 2, 1 - n % 2] {
            let mut warm = Times::default();
            let log = if n == 0 { &mut warm } else { &mut times[i] };
            log.run(&mut graphs[i], &mel, &expected, i == 1)?;
        }
    }
    let edges = boundaries(&mut graphs, &mel, frames)?;
    let result = json!({"frames": frames, "rounds": ROUNDS, "runtime": runtime_version(), "boundaries": edges,
        "receipt_sha256": digest.to_str(), "device": "CPU", "threads": 2, "sample_rate": 48000,
        "whole": times[0].summary(frames), "window": times[1].summary(frames)});
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_input_is_rejected() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let bytes = fs::read(&here).unwrap();
        assert_eq!(
            sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let pin = sha256(&bytes);
        assert_eq!(checked(&here, &pin, 4096).unwrap(), bytes);
        assert!(checked(&here, &"0".repeat(64), 4096).is_err());
        assert!(checked(&here, &pin, 1).is_err());
    }

    #[test]
    fn every_sample_keeps_its_context() {
        for frames in 1..=4096 {
            let mut at = 0;
            while at < frames {
                let (read, keep) = piece(at, frames);
                assert!(read.len() <= WINDOW && read.end <= frames && !keep.is_empty());
                assert_eq!(keep.start + read.start * HOP, at * HOP);
                assert!(keep.len().is_multiple_of(HOP));
                assert_eq!(read.start, at.saturating_sub(HALO));
                at += keep.len() / HOP;
                assert!(at <= frames);
                assert_eq!(read.end, (at + HALO).min(frames));
            }
        }
    }
}

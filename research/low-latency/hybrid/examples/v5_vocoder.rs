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
const CORE: usize = WINDOW - 2 * HALO;
const MAX_CORE: usize = CORE + 3 * 16;

#[derive(Clone, Copy, PartialEq)]
enum Plan {
    Whole,
    Window,
    Growing,
    Trim,
}

impl Plan {
    fn graph(self) -> &'static str {
        match self {
            Self::Window => "window.onnx",
            Self::Whole | Self::Growing | Self::Trim => "whole.onnx",
        }
    }

    fn scratch_frames(self) -> usize {
        match self {
            Self::Whole => 0,
            Self::Window | Self::Trim => WINDOW,
            Self::Growing => MAX_CORE + 2 * HALO,
        }
    }
}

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
fn piece(plan: Plan, at: usize, frames: usize, emitted: usize) -> (Range<usize>, Range<usize>) {
    let from = at.saturating_sub(HALO);
    let end = match plan {
        Plan::Whole => frames,
        // Trim keeps the masked schedule and uses only real input on the final call.
        Plan::Window | Plan::Trim => frames.min(from + WINDOW),
        // Keep the first two calls short. Amortize the overlap on later calls.
        Plan::Growing => {
            let core = (CORE + 16 * emitted.saturating_sub(1)).min(MAX_CORE);
            frames.min(at + core + HALO)
        }
    };
    let upto = if end == frames { frames } else { end - HALO };
    (from..end, (at - from) * HOP..(upto - from) * HOP)
}

fn waveform(graph: &mut Session, mel: &[f32], plan: Plan, mut emit: impl FnMut(&[f32]) -> Result<()>) -> Result<()> {
    if mel.is_empty() || !mel.len().is_multiple_of(BANDS) {
        return Err("invalid mel dimensions".into());
    }
    let frames = mel.len() / BANDS;
    let mut at = 0;
    let mut block = vec![0.; BANDS * plan.scratch_frames()];
    let mut emitted = 0;
    while at < frames {
        let (read, keep) = piece(plan, at, frames, emitted);
        let width = if plan == Plan::Window { WINDOW } else { read.len() };
        let values = if plan == Plan::Whole {
            mel
        } else {
            let values = &mut block[..BANDS * width];
            for (dst, band) in values.chunks_exact_mut(width).zip(mel.chunks_exact(frames)) {
                dst[..read.len()].copy_from_slice(&band[read.clone()]);
                // Only the fixed graph gets a dirty tail, masked at every layer.
            }
            &values[..]
        };
        let input = TensorRef::from_array_view(([1, BANDS, width], values))?;
        let outputs = if plan == Plan::Window {
            let mut mask = [0f32; WINDOW];
            mask[..read.len()].fill(1.);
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
        emitted += 1;
    }
    Ok(())
}

#[derive(Default)]
struct Times {
    first_ms: Vec<f64>,
    wall_ms: Vec<f64>,
    continuous_ms: Vec<f64>,
    arrivals: Vec<Vec<(f64, usize)>>,
    worst_error: f32,
    blocks: usize,
}

fn rank(values: &[f64]) -> [f64; 2] {
    let mut values = values.to_vec();
    values.sort_unstable_by(f64::total_cmp);
    [50, 95].map(|n| values[(values.len() * n).div_ceil(100) - 1])
}

impl Times {
    fn run(&mut self, graph: &mut Session, mel: &[f32], expected: &[f32], plan: Plan) -> Result<()> {
        let mut pcm = Vec::with_capacity(expected.len());
        let mut arrivals = Vec::with_capacity(mel.len().div_ceil(BANDS * CORE));
        let mut start = 0.0_f64;
        let began = Instant::now();
        waveform(graph, mel, plan, |samples| {
            let previous = pcm.len();
            pcm.extend_from_slice(samples);
            let arrival = 1000. * began.elapsed().as_secs_f64();
            start = start.max(arrival - previous as f64 / 48.);
            arrivals.push((arrival, previous));
            Ok(())
        })?;
        self.wall_ms.push(1000. * began.elapsed().as_secs_f64());
        self.continuous_ms.push(start);
        let blocks = arrivals.len();
        if pcm.len() != expected.len() || blocks == 0 || self.blocks != 0 && self.blocks != blocks {
            return Err("changed waveform length or delivery count".into());
        }
        self.first_ms.push(arrivals[0].0);
        self.arrivals.push(arrivals);
        self.blocks = blocks;
        for (sample, wanted) in pcm.iter().zip(expected) {
            self.worst_error = self.worst_error.max((sample - wanted).abs());
        }
        if self.worst_error > 0.005 {
            return Err("outside the waveform parity tolerance".into());
        }
        Ok(())
    }

    fn observations(&self) -> Value {
        json!({"blocks": self.blocks, "peak_abs": self.worst_error, "first_ms": self.first_ms,
            "continuous_ms": self.continuous_ms, "wall_ms": self.wall_ms, "arrivals_ms_samples":self.arrivals})
    }

    fn summary(&self, frames: usize) -> Value {
        let rtf = self.wall_ms.iter().sum::<f64>() / (frames * 10 * self.wall_ms.len()) as f64;
        let stalls = self
            .first_ms
            .iter()
            .zip(&self.continuous_ms)
            .filter(|(a, b)| b > a)
            .count();
        json!({"blocks": self.blocks, "peak_abs": self.worst_error, "rtf": rtf,
            "would_stall": stalls, "continuous_ms_p50_p95": rank(&self.continuous_ms),
            "first_ms_p50_p95": rank(&self.first_ms), "wall_ms_p50_p95": rank(&self.wall_ms)})
    }
}

/// Exercise all streaming schedules on real inputs spanning their first few window boundaries.
/// Shorter mels have their own edge, so use the dynamic graph as that oracle.
fn boundaries(graphs: &mut [Session; 2], mel: &[f32], frames: usize) -> Result<Value> {
    let mut peak = 0f32;
    let mut tested = Vec::new();
    for len in [
        1, HALO, 115, 116, 117, 127, 128, 129, 220, 221, 232, 233, 340, 341, 476, 477,
    ] {
        if len > frames {
            continue;
        }
        let prefix = mel
            .chunks_exact(frames)
            .flat_map(|band| &band[..len])
            .copied()
            .collect::<Vec<_>>();
        let mut reference = Vec::new();
        waveform(&mut graphs[0], &prefix, Plan::Whole, |x| {
            reference.extend_from_slice(x);
            Ok(())
        })?;
        for (i, plan) in [(0, Plan::Growing), (0, Plan::Trim), (1, Plan::Window)] {
            let mut timed = Times::default();
            timed.run(&mut graphs[i], &prefix, &reference, plan)?;
            peak = peak.max(timed.worst_error);
        }
        tested.push(len);
    }
    for (i, plan) in [(0, Plan::Growing), (0, Plan::Trim), (1, Plan::Window)] {
        let mut received = 0;
        let stopped = waveform(&mut graphs[i], mel, plan, |_| {
            received += 1;
            Err("stop".into())
        });
        if received != 1 || stopped.err().is_none_or(|e| e.to_string() != "stop") {
            return Err("consumer cancellation was lost".into());
        }
    }
    Ok(json!({"frames": tested, "peak_abs": peak, "callbacks_before_cancel": 1}))
}

fn main() -> Result<()> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let usage = "usage: v5_vocoder <private directory> <vocoder receipt sha256> [whole|window|trim|growing|check]";
    let [dir, digest, rest @ ..] = args.as_slice() else {
        return Err(usage.into());
    };
    let dir = Path::new(dir);
    let receipt: Receipt = serde_json::from_slice(&checked(
        &dir.join("receipt.json"),
        digest.to_str().unwrap_or(""),
        4096,
    )?)?;
    let frames = receipt.frames;
    if !(233..=4096).contains(&frames)
        || receipt.halo != HALO
        || receipt.window != WINDOW
        || !receipt
            .files
            .keys()
            .map(String::as_str)
            .eq(["audio.f32", "mel.f32", "whole.onnx", "window.onnx"])
    {
        return Err("incompatible vocoder fixture".into());
    }
    let mel = samples(dir, &receipt, "mel.f32", frames * BANDS)?;
    let expected = samples(dir, &receipt, "audio.f32", frames * HOP)?;
    let load = Instant::now();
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
    if let [arm] = rest
        && arm != "check"
    {
        let plan = match arm.to_str() {
            Some("whole") => Plan::Whole,
            Some("window") => Plan::Window,
            Some("trim") => Plan::Trim,
            Some("growing") => Plan::Growing,
            _ => return Err(usage.into()),
        };
        let mut graph = open(plan.graph())?;
        let load_ms = 1000. * load.elapsed().as_secs_f64();
        let mut first = Times::default();
        first.run(&mut graph, &mel, &expected, plan)?;
        let mut warm = Times::default();
        for _ in 0..4 {
            warm.run(&mut graph, &mel, &expected, plan)?;
        }
        let result = json!({"frames":frames, "sample_rate":48000, "runtime":runtime_version(),
            "device":"CPU", "threads":2, "arm":arm.to_str(), "receipt_sha256":digest.to_str(),
            "load_ms":load_ms, "after_load":first.observations(), "warm":warm.observations()});
        println!("{result}");
        return Ok(());
    }
    if rest.len() > 1 {
        return Err(usage.into());
    }
    let mut graphs = [open("whole.onnx")?, open("window.onnx")?];
    if !rest.is_empty() {
        let mut full = BTreeMap::new();
        for (name, i, plan) in [
            ("whole", 0, Plan::Whole),
            ("window", 1, Plan::Window),
            ("trim", 0, Plan::Trim),
            ("growing", 0, Plan::Growing),
        ] {
            let mut times = Times::default();
            times.run(&mut graphs[i], &mel, &expected, plan)?;
            full.insert(name, times.observations());
        }
        let edges = boundaries(&mut graphs, &mel, frames)?;
        let result = json!({"frames":frames,"receipt_sha256":digest.to_str(), "full":full,"boundaries":edges});
        println!("{result}");
        return Ok(());
    }
    let mut times = [Times::default(), Times::default()];
    for n in 0..=ROUNDS {
        for i in [n % 2, 1 - n % 2] {
            let mut warm = Times::default();
            let log = if n == 0 { &mut warm } else { &mut times[i] };
            log.run(&mut graphs[i], &mel, &expected, [Plan::Whole, Plan::Window][i])?;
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
    fn the_growing_plan_is_bounded_and_uses_the_true_end() {
        let mut at = 0;
        for (i, (input, output)) in [(116, 104), (128, 104), (144, 120), (160, 136), (100, 88)]
            .into_iter()
            .enumerate()
        {
            let (read, keep) = piece(Plan::Growing, at, 552, i);
            assert_eq!(read.len(), input);
            assert_eq!(keep.len(), output * HOP);
            at += output;
        }
        assert_eq!(at, 552);
    }

    #[test]
    fn trimming_keeps_boundaries_on_the_unpadded_graph() {
        assert_eq!(Plan::Trim.graph(), Plan::Whole.graph());
        assert_eq!(Plan::Trim.scratch_frames(), WINDOW);
        let mut at = 0;
        for (i, width) in [128, 128, 128, 128, 128, 32].into_iter().enumerate() {
            let (read, keep) = piece(Plan::Trim, at, 552, i);
            assert_eq!(read.len(), width);
            assert_eq!((read, keep.clone()), piece(Plan::Window, at, 552, i));
            at += keep.len() / HOP;
        }
        assert_eq!(at, 552);
    }

    #[test]
    fn summary_keeps_arrivals_paired() {
        let times = Times {
            first_ms: vec![1200., 800.],
            continuous_ms: vec![1200., 1300.],
            wall_ms: vec![5000., 5400.],
            ..Default::default()
        };
        assert_eq!(times.summary(552)["would_stall"], 1);
        assert_eq!(times.first_ms, [1200., 800.]);
        assert_eq!(times.summary(552)["continuous_ms_p50_p95"], json!([1200., 1300.]));
    }

    #[test]
    fn every_sample_keeps_its_context() {
        for plan in [Plan::Window, Plan::Growing, Plan::Trim] {
            for frames in 1..=4096 {
                let mut at = 0;
                let mut emitted = 0;
                while at < frames {
                    let (read, keep) = piece(plan, at, frames, emitted);
                    assert!(read.len() <= plan.scratch_frames() && read.end <= frames && !keep.is_empty());
                    emitted += 1;
                    assert_eq!(keep.start + read.start * HOP, at * HOP);
                    assert!(keep.len().is_multiple_of(HOP));
                    assert_eq!(read.start, at.saturating_sub(HALO));
                    at += keep.len() / HOP;
                    assert!(at <= frames);
                    assert_eq!(read.end, (at + HALO).min(frames));
                }
                assert_eq!(at, frames);
            }
        }
    }
}

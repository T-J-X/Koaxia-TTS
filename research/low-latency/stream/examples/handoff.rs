//! A paired, model-free measurement. Every sample is checked at the consumer.
//! Run with cargo run --release --locked -p koaxia_stream --example handoff.

#![forbid(unsafe_code)]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use koaxia_stream::{Event, MAX_FRAME_SAMPLES, QUEUE_DEPTH, SAMPLE_RATE, Worker, pcm16};
use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(10);
const TAKES: usize = 100;
const ROUNDS: usize = 2;
const MODES: [&str; 3] = ["copy", "move", "fuse"];

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Default)]
struct Times {
    first: Vec<Duration>,
    whole: Vec<Duration>,
}

fn percentiles(times: &mut [Duration]) -> Value {
    times.sort_unstable();
    let us = |p: usize| {
        let elapsed = times[(times.len() * p).div_ceil(100) - 1];
        elapsed.as_secs_f64() * 1e6
    };
    json!({"p50": us(50), "p95": us(95), "p99": us(99), "max": us(100)})
}

impl Times {
    fn take(&mut self, worker: &Worker<()>, mode: &str, expected: &[i16]) -> Result<()> {
        let start = Instant::now();
        let line = worker.submit(mode.to_owned())?;
        let mut offset = 0;
        loop {
            match line.recv_timeout(TIMEOUT)? {
                Event::Pcm(frame) => {
                    if offset == 0 {
                        self.first.push(start.elapsed());
                    }
                    let end = offset + frame.len();
                    if frame.is_empty() || expected.get(offset..end) != Some(frame.as_slice()) {
                        return Err("PCM changed".into());
                    }
                    offset = end;
                }
                Event::Done(done) => {
                    done?;
                    if offset != expected.len() {
                        return Err("missing samples".into());
                    }
                    self.whole.push(start.elapsed());
                    return Ok(());
                }
            }
        }
    }

    fn report(&mut self) -> Value {
        json!({
            "takes": self.first.len(),
            "first_pcm_us": percentiles(&mut self.first),
            "complete_us": percentiles(&mut self.whole),
        })
    }
}

fn paired(seconds: usize, block_ms: usize) -> Result<Value> {
    let n = seconds * SAMPLE_RATE as usize;
    let block = block_ms * SAMPLE_RATE as usize / 1000;
    let source: Vec<f32> = (0..n).map(|i| ((i * 53 + 11) as i16) as f32 / 32768.0).collect();
    let expected = pcm16(&source);
    let worker = Worker::spawn(move |mode, out| {
        for part in source.chunks(block) {
            let sent = match mode.as_str() {
                "copy" => out.send_slice(&pcm16(part)),
                "move" => out.send(pcm16(part)),
                "fuse" => out.send_f32(part),
                _ => return Err("unknown case".into()),
            };
            sent.map_err(|e| e.to_string())?;
        }
        Ok(())
    })?;

    let mut warm = Times::default();
    for mode in MODES {
        warm.take(&worker, mode, &expected)?;
    }
    let mut total = MODES.map(|_| Times::default());
    let mut blocks = Vec::new();
    for _ in 0..ROUNDS {
        for (i, mode) in MODES.iter().enumerate() {
            let mut times = Times::default();
            for _ in 0..TAKES {
                times.take(&worker, mode, &expected)?;
            }
            blocks.push(json!({"mode": mode, "times": times.report()}));
            total[i].first.extend(times.first);
            total[i].whole.extend(times.whole);
        }
    }
    worker.shutdown(TIMEOUT)?;
    // Large owned buffers still need splitting. Include that negative control.
    let copied = source_copy_samples(n, block) * size_of::<i16>();
    Ok(json!({
        "seconds": seconds, "block_ms": block_ms,
        "copy": total[0].report(), "move": total[1].report(), "fuse": total[2].report(),
        "copy_payload_bytes": n * size_of::<i16>(), "move_copied_payload_bytes": copied,
        "fuse_copied_payload_bytes": 0,
        "rounds": blocks,
    }))
}

fn source_copy_samples(n: usize, block: usize) -> usize {
    (0..n)
        .step_by(block)
        .map(|start| block.min(n - start))
        .filter(|&m| m > MAX_FRAME_SAMPLES)
        .sum()
}

/// The first two frames fill the queue. Interrupt at the attempt to send
/// the third. A delayed callback still cannot write to the new line.
fn interrupt() -> Result<Value> {
    let (full, filled) = mpsc::sync_channel(1);
    let worker = Worker::spawn(move |mode, out| {
        if mode == "fill" {
            for _ in 0..QUEUE_DEPTH {
                out.send(vec![1; 960]).map_err(|e| e.to_string())?;
            }
            full.send(()).map_err(|e| e.to_string())?;
            out.send(vec![2; 960]).map_err(|e| e.to_string())?;
        } else {
            out.send(vec![3; 960]).map_err(|e| e.to_string())?;
        }
        Ok(())
    })?;
    let mut times = Times::default();
    let mut warm = Times::default();
    for i in 0..=1000 {
        let old = worker.submit("fill".into())?;
        filled.recv_timeout(TIMEOUT)?;
        let measure = if i == 0 { &mut warm } else { &mut times };
        measure.take(&worker, "next", &[3; 960])?;
        if old.recv_timeout(Duration::ZERO) != Err(koaxia_stream::Error::Cancelled) {
            return Err("stale frame or completion".into());
        }
    }
    worker.shutdown(TIMEOUT)?;
    Ok(times.report())
}

fn peak_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let row = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    row.split_whitespace().nth(1)?.parse().ok()
}

fn main() -> Result<()> {
    let mut pairs = Vec::new();
    for (seconds, block_ms) in [(1, 40), (5, 40), (15, 40), (5, 10), (5, 500), (5, 960), (5, 5000)] {
        pairs.push(paired(seconds, block_ms)?);
    }
    let stress = interrupt()?;
    let report = json!({
        "sample_rate": SAMPLE_RATE, "queue_depth": QUEUE_DEPTH,
        "frame_limit": MAX_FRAME_SAMPLES, "pairs": pairs, "interrupt": stress,
        "process_peak_rss_kib": peak_kib(),
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

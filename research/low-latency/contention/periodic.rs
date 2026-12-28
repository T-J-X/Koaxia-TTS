//! One CPU workload and a blocked control reader for bench.py. No audio or model.
#![forbid(unsafe_code)]

use std::{
    env,
    io::{self, Read, Write},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

const PERIOD_NS: u64 = 16_666_667;
const CELLS: usize = 16_384;

// Deterministic dependent updates to a 64 KiB working set. Always do the same
// work per completed tick, even when preempted. The final state is observable.
fn step(cells: &mut [u32; CELLS], mut state: u32, work: u32) -> u32 {
    for _ in 0..work {
        let cell = &mut cells[state as usize % CELLS];
        state = state
            .rotate_left(7)
            .wrapping_add(*cell)
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        *cell ^= state;
    }
    state
}

// Keep the original phase. Drop releases that passed during a late tick
// instead of running a catch-up burst. Meeting a deadline exactly is fine.
fn advance(due: u64, finished: u64) -> (u64, u64) {
    let periods = finished.saturating_sub(due).div_ceil(PERIOD_NS).max(1);
    (due + periods * PERIOD_NS, periods - 1)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let work: u32 = args
        .next()
        .and_then(|x| x.into_string().ok())
        .ok_or("missing work count")?
        .parse()?;
    if !(1..=10_000_000).contains(&work) || args.next().is_some() {
        return Err("expected one work count in 1..=10000000".into());
    }
    // The first byte starts the run. Closing stdin wakes the timer even if
    // the controller dies. The reader is blocked throughout the trial.
    let (start, control) = mpsc::channel();
    let reader = thread::Builder::new().spawn(move || -> io::Result<()> {
        let mut input = io::stdin().lock();
        let mut byte = [0];
        input.read_exact(&mut byte)?;
        if start.send(()).is_ok() {
            let _ = input.read(&mut byte)?;
        }
        Ok(())
    })?;
    let mut cells = [0; CELLS];
    let mut state = 1;
    let mut due = 0_u64;
    let mut ticks = Vec::new();
    control.recv().map_err(|_| "missing start signal on stdin")?;
    let origin = Instant::now();
    let elapsed = || origin.elapsed().as_nanos() as u64;
    while let Err(RecvTimeoutError::Timeout) = control.recv_timeout(Duration::from_nanos(due.saturating_sub(elapsed())))
    {
        let wake = elapsed();
        state = step(&mut cells, state, work);
        let end = elapsed();
        if end > 3_600_000_000_000 {
            return Err("probe exceeded one hour".into());
        }
        let (next, skipped) = advance(due, end);
        ticks.push((wake.saturating_sub(due), end.saturating_sub(due), skipped));
        due = next;
    }
    let duration = elapsed();
    reader.join().map_err(|_| "control reader failed")??;
    // No printing or file I/O during measurement.
    let mut out = io::BufWriter::new(io::stdout().lock());
    writeln!(out, "{PERIOD_NS} {duration} {state}")?;
    for (wake, response, skipped) in ticks {
        writeln!(out, "{wake} {response} {skipped}")?;
    }
    out.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deadlines_keep_phase_and_skip_expired_slots() {
        let p = PERIOD_NS;
        assert_eq!(advance(p, p + 1), (2 * p, 0));
        assert_eq!(advance(p, 2 * p), (2 * p, 0));
        assert_eq!(advance(p, 2 * p + 1), (3 * p, 1));
        assert_eq!(advance(p, 4 * p + 1), (5 * p, 3));
    }

    #[test]
    fn same_sequence_regardless_of_batching() {
        let mut a = [0; CELLS];
        let mut b = a;
        let state = step(&mut a, 1, 40_000);
        let mid = step(&mut b, 1, 20_000);
        assert_eq!(step(&mut b, mid, 20_000), state);
        assert_eq!(a, b);
        assert_ne!(state, 1);
    }
}

//! V5's grow-as-playback-gets-ahead idea applied to V2 Pro. No V5 weights
//! in this path. The producer can run ahead by at most one second of tokens.
//! The reference and serial controls use the same PCM queue as the experiment.

use std::{
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use kafka_lux::dsp::Resampler;
use kafka_sovits::{
    EngineOptions, FIRST_CHUNK, Settings, SovitsConfig, SovitsEngine, Stop, Voice,
    text::{FrontEnd, fragments, with_stop},
};
use koaxia_stream::{Output, SAMPLE_RATE};

use crate::{
    Mode, Result, Stats,
    acoustic::{Decoder, Sentence},
    check, ms,
    semantic::Semantic,
};

pub fn reference(
    mut engine: Box<SovitsEngine>,
    chunks: bool,
) -> impl FnMut(String, &Output<'_>) -> Result<Stats> + Send {
    engine.faster.chunks = chunks.then_some(FIRST_CHUNK);
    move |text, out| {
        let stop = Stop::watching(out.stop_flag());
        let mut converter = Resampler::new(32000, SAMPLE_RATE);
        let mut stats = Stats::default();
        let said = engine.say_streaming(&text, &stop, &mut |f| {
            let pcm = converter.next(&f.audio, !f.more);
            if out.send_f32(&pcm).is_err() {
                stop.stop();
            }
            stats.chunks.push(pcm.len());
        })?;
        check(&stop)?;
        for f in said.fragments {
            if f.cut {
                return Err("reference reached the token cap".into());
            }
            stats.tokens.push(f.tokens);
            stats.text_ms += ms(f.text_time);
            stats.prefill_ms += ms(f.prefill_time);
            stats.step_ms.extend(f.step_times.into_iter().map(ms));
            stats.decoder_ms += ms(f.vits_time);
        }
        Ok(stats)
    }
}

pub struct Hybrid {
    text: FrontEnd,
    semantic: Semantic,
    decoder: Decoder,
    mode: Mode,
    seed: u64,
    first: usize,
}

impl Hybrid {
    pub fn load(folder: &Path, split: &Path, mode: Mode, opts: &EngineOptions, first: usize) -> Result<Self> {
        let cfg = SovitsConfig::load(folder)?;
        if cfg.version != "v2Pro" || cfg.sample_rate != 32000 || cfg.inter_channels != 192 || cfg.gin_channels != 1024 {
            return Err("this experiment requires V2 Pro at 32 kHz".into());
        }
        let voice = Voice::read(&folder.join("voice.json"))?;
        voice.check(&cfg)?;
        let text = FrontEnd::load(folder)?;
        let transcript = text.phones(&with_stop(voice.transcript.trim()));
        if !transcript.has_sound() {
            return Err("empty transcript".into());
        }
        let (gpt_threads, wave_threads) = if mode.overlaps() {
            // The waveform decoder needs more CPU time per second of speech.
            // Reserve one producer thread with two or three cores available.
            let gpt = opts.threads / 2;
            (gpt, opts.threads - gpt)
        } else {
            (opts.threads, opts.threads)
        };
        let decoder = Decoder::load(split, &voice.ge, cfg.noise_scale, wave_threads)?;
        let semantic = Semantic::load(folder, &cfg, voice, transcript.ids, gpt_threads, opts.int8)?;
        Ok(Self {
            text,
            semantic,
            decoder,
            mode,
            seed: opts.seed.ok_or("set a seed")?,
            first,
        })
    }

    pub fn render(&mut self, text: String, out: &Output<'_>) -> Result<Stats> {
        let stop = Stop::watching(out.stop_flag());
        let mut stats = Stats::default();
        for (i, piece) in fragments(&text, Settings::default().split).iter().enumerate() {
            check(&stop)?;
            let t = Instant::now();
            let phones = self.text.phones(piece);
            stats.text_ms += ms(t.elapsed());
            if !phones.has_sound() {
                continue;
            }
            let seed = self.seed.wrapping_add(i as u64);
            let ids = phones.ids.as_slice();
            let mut blocks = Blocks::new(self.mode, self.first, &stop, out, &mut stats);
            let semantic = &mut self.semantic;
            let decoder = &mut self.decoder;
            let token_stats = if self.mode.overlaps() {
                // Prepare the text conditioning in parallel with the GPT prefill.
                // On all early exits the receiver drops before the scoped join.
                thread::scope(|scope| -> Result<Stats> {
                    let (tx, rx) = mpsc::sync_channel(24);
                    let producer_stop = stop.clone();
                    let producer = thread::Builder::new()
                        .name("semantic".into())
                        .spawn_scoped(scope, move || {
                            semantic.generate(ids, seed, &producer_stop, |token| {
                                tx.send(token).map_err(|_| "acoustic stream closed".into())
                            })
                        })?;
                    let mut line = blocks.begin(decoder, ids, seed)?;
                    loop {
                        match rx.recv_timeout(Duration::from_secs(10)) {
                            Ok(token) => blocks.accept(decoder, &mut line, token)?,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            Err(mpsc::RecvTimeoutError::Timeout) => return Err("semantic producer timeout".into()),
                        }
                    }
                    let report = producer.join().map_err(|_| "semantic thread failed")??;
                    blocks.flush(decoder, &mut line, true)?;
                    Ok(report)
                })?
            } else {
                let mut line = blocks.begin(decoder, ids, seed)?;
                let report = semantic.generate(ids, seed, &stop, |token| blocks.accept(decoder, &mut line, token))?;
                blocks.flush(decoder, &mut line, true)?;
                report
            };
            blocks.stats.tokens.push(blocks.tokens);
            stats.prefill_ms += token_stats.prefill_ms;
            stats.step_ms.extend(token_stats.step_ms);
        }
        if stats.tokens.is_empty() {
            return Err("the line contained no speech".into());
        }
        Ok(stats)
    }
}

struct Blocks<'a, 'b> {
    mode: Mode,
    stop: &'a Stop,
    out: &'a Output<'b>,
    stats: &'a mut Stats,
    tokens: Vec<i64>,
    next: usize,
    size: usize,
    first_pcm: Option<Instant>,
    emitted: usize,
    last: Instant,
    cost: f64,
}

impl<'a, 'b> Blocks<'a, 'b> {
    fn new(mode: Mode, first: usize, stop: &'a Stop, out: &'a Output<'b>, stats: &'a mut Stats) -> Self {
        Self {
            mode,
            stop,
            out,
            stats,
            tokens: Vec::new(),
            next: first + crate::acoustic::FUTURE,
            size: first,
            first_pcm: None,
            emitted: 0,
            last: Instant::now(),
            cost: 0.0,
        }
    }

    fn begin(&mut self, decoder: &mut Decoder, ids: &[i64], seed: u64) -> Result<Sentence> {
        let t = Instant::now();
        check(self.stop)?;
        let state = decoder.begin(ids, seed)?;
        self.stats.condition_ms += ms(t.elapsed());
        Ok(state)
    }

    fn accept(&mut self, decoder: &mut Decoder, line: &mut Sentence, token: i64) -> Result<()> {
        check(self.stop)?;
        self.tokens.push(token);
        if self.mode != Mode::Split && self.tokens.len() == self.next {
            self.flush(decoder, line, false)?;
        }
        Ok(())
    }

    fn flush(&mut self, decoder: &mut Decoder, line: &mut Sentence, last: bool) -> Result<()> {
        let (samples, duration) = line.render(decoder, &self.tokens, last, self.stop, self.out)?;
        self.stats.decoder_ms += ms(duration);
        self.stats.chunks.push(samples);
        self.emitted += samples;
        if !last {
            let now = Instant::now();
            let elapsed = (now - self.last).as_secs_f64();
            let first = self.first_pcm.get_or_insert(now);
            let remaining = self.emitted as f64 / SAMPLE_RATE as f64 - (now - *first).as_secs_f64();
            // Includes waits, waveform work and downstream backpressure.
            // The first interval also includes prefill, deliberately conservative.
            self.cost = (self.cost * 0.8).max(elapsed / self.size as f64);
            self.size = next_size(
                self.size,
                (self.mode == Mode::Adaptive).then_some((remaining, self.cost)),
            );
            self.next += self.size;
            self.last = now;
        }
        Ok(())
    }
}

/// Fixed growth gives repeatable takes. Adaptive growth uses only the
/// available playout lead, reserving 100 ms and a 25% cost margin.
fn next_size(size: usize, budget: Option<(f64, f64)>) -> usize {
    let limit = (size + size.div_ceil(2)).min(64);
    match budget {
        None => limit,
        Some((lead, cost)) => (((lead - 0.1) / (cost * 1.25).max(1e-6)) as usize).clamp(8, limit),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn growth_backs_off_before_the_buffer_runs_out() {
        assert_eq!(next_size(20, None), 30);
        assert_eq!(next_size(60, None), 64);
        assert_eq!(next_size(32, Some((-0.1, 0.1))), 8);
        assert_eq!(next_size(20, Some((0.6, 0.02))), 20);
        assert_eq!(next_size(20, Some((8.0, 0.01))), 30);
    }
}

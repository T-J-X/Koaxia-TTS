//! V5's grow-as-playback-gets-ahead idea applied to V2 Pro. No V5 weights
//! in this path. The token queue holds 24 items. In staged mode a single
//! latent block can wait between workers while the next is being prepared.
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
use koaxia_stream::{Output, Phrases, SAMPLE_RATE};

use crate::{
    FirstBlock, Mode, Result, Stats,
    acoustic::{Block, Decoder, Sentence, Vocoder},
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
    producer: Producer,
    vocoder: Vocoder,
}

struct Producer {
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
        let acoustic_threads = if mode == Mode::Staged {
            gpt_threads
        } else {
            wave_threads
        };
        let (decoder, vocoder) = Decoder::load(split, &voice.ge, cfg.noise_scale, acoustic_threads, wave_threads)?;
        let semantic = Semantic::load(folder, &cfg, voice, transcript.ids, gpt_threads, opts.int8)?;
        let producer = Producer {
            text,
            semantic,
            decoder,
            mode,
            seed: opts.seed.ok_or("set a seed")?,
            first,
        };
        Ok(Self { producer, vocoder })
    }

    pub fn render(&mut self, text: String, out: &Output<'_>) -> Result<Stats> {
        let mut budget = Budget::default();
        if !out.streaming() {
            return self.render_text(&text, out, &mut budget)?.require_speech();
        }
        // This path accepts clean text only. Defer incomplete punctuation,
        // abbreviations and bytes to the next delivery. No unstable word
        // may enter the phoneme graph or the autoregressive history.
        let mut phrases = Phrases::default();
        let mut total = Stats::default();
        while let Some(bytes) = out.next_bytes(Duration::from_secs(10))? {
            for phrase in phrases.push_bytes(&bytes)? {
                total.append(self.render_text(&phrase, out, &mut budget)?);
            }
        }
        for phrase in phrases.finish()? {
            total.append(self.render_text(&phrase, out, &mut budget)?);
        }
        total.require_speech()
    }

    fn render_text(&mut self, text: &str, out: &Output<'_>, budget: &mut Budget) -> Result<Stats> {
        let stop = Stop::watching(out.stop_flag());
        check(&stop)?;
        let pieces = fragments(text, Settings::default().split);
        if pieces.is_empty() {
            return Ok(Stats::default());
        }
        let offset = budget.start(&pieces)?;
        let Self { producer, vocoder } = self;
        let mut resample = Resampler::new(32000, SAMPLE_RATE);
        let mut wave_ms = 0.0;
        let mut first_wave = None;
        let mut chunks = Vec::new();
        let mut emit = |block| -> Result<Option<(usize, Instant)>> {
            let (samples, duration, ready) = vocoder.render(block, &mut resample, &stop, out)?;
            first_wave.get_or_insert(ms(duration));
            wave_ms += ms(duration);
            chunks.push(samples);
            Ok(Some((samples, ready)))
        };
        let mut stats = if producer.mode == Mode::Staged {
            // Move the queue boundary across the acoustic model. The producer
            // now predicts the next latents during waveform synthesis, including
            // phonemes and prefill for the next sentence. One waiting block.
            thread::scope(|scope| -> Result<Stats> {
                let (tx, rx) = mpsc::sync_channel(1);
                let halted = stop.clone();
                let task = thread::Builder::new()
                    .name("latents".into())
                    .spawn_scoped(scope, move || {
                        producer.predict(&pieces, offset, &halted, budget, &mut |block| {
                            tx.send(block).map_err(|_| "waveform stream closed")?;
                            Ok(None)
                        })
                    })?;
                loop {
                    match rx.recv_timeout(Duration::from_secs(30)) {
                        Ok(block) => {
                            emit(block)?;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => return Err("latent producer timeout".into()),
                    }
                }
                task.join().map_err(|_| "latent thread failed")?
            })?
        } else {
            producer.predict(&pieces, offset, &stop, budget, &mut emit)?
        };
        stats.wave_ms = wave_ms;
        stats.decoder_ms += wave_ms;
        if let Some(ref mut first) = stats.initial {
            first.wave_ms = first_wave.ok_or("first waveform missing")?;
        }
        stats.chunks = chunks;
        Ok(stats)
    }
}

impl Stats {
    fn require_speech(self) -> Result<Self> {
        if self.tokens.is_empty() {
            return Err("the line contained no speech".into());
        }
        Ok(self)
    }

    fn append(&mut self, piece: Self) {
        if self.initial.is_none() {
            self.initial = piece.initial;
        }
        self.tokens.extend(piece.tokens);
        self.chunks.extend(piece.chunks);
        self.text_ms += piece.text_ms;
        self.prefill_ms += piece.prefill_ms;
        self.step_ms.extend(piece.step_ms);
        self.condition_ms += piece.condition_ms;
        self.decoder_ms += piece.decoder_ms;
        self.wave_ms += piece.wave_ms;
    }
}

// A scheduled block has no playback timestamp until the consumer sends it.
type Submit<'a> = dyn FnMut(Block) -> Result<Option<(usize, Instant)>> + 'a;

impl Producer {
    fn predict(
        &mut self,
        pieces: &[String],
        offset: usize,
        stop: &Stop,
        budget: &mut Budget,
        submit: &mut Submit<'_>,
    ) -> Result<Stats> {
        let mut stats = Stats::default();
        for (i, piece) in pieces.iter().enumerate() {
            check(stop)?;
            let t = Instant::now();
            let phones = self.text.phones(piece);
            stats.text_ms += ms(t.elapsed());
            if !phones.has_sound() {
                continue;
            }
            budget.accept(phones.ids.len())?;
            let seed = self.seed.wrapping_add((offset + i) as u64);
            let ids = phones.ids.as_slice();
            let mut blocks = Blocks::new(self.mode, self.first, stop, submit, &mut stats);
            let semantic = &mut self.semantic;
            let decoder = &mut self.decoder;
            let token_stats = if matches!(self.mode, Mode::Pipeline | Mode::Adaptive) {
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
                let report = semantic.generate(ids, seed, stop, |token| blocks.accept(decoder, &mut line, token))?;
                blocks.flush(decoder, &mut line, true)?;
                report
            };
            blocks.stats.tokens.push(blocks.tokens);
            stats.prefill_ms += token_stats.prefill_ms;
            stats.step_ms.extend(token_stats.step_ms);
        }
        // A committed punctuation-only phrase can precede speakable text.
        // The caller checks for speech once, at the end of the request.
        Ok(stats)
    }
}

struct Blocks<'a, 'b> {
    mode: Mode,
    stop: &'a Stop,
    submit: &'a mut Submit<'b>,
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
    fn new(mode: Mode, first: usize, stop: &'a Stop, submit: &'a mut Submit<'b>, stats: &'a mut Stats) -> Self {
        Self {
            mode,
            stop,
            submit,
            stats,
            tokens: Vec::new(),
            next: first + crate::acoustic::PREROLL + crate::acoustic::FUTURE,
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
        let begin = Instant::now();
        let block = line.predict(decoder, &self.tokens, last, self.stop)?;
        let acoustic_ms = ms(begin.elapsed());
        self.stats.decoder_ms += acoustic_ms;
        if self.stats.initial.is_none() {
            // The initial wait includes prompt prefill, text projections and
            // the first tokens. These can overlap, so time the interval once.
            self.stats.initial = Some(FirstBlock {
                codes: self.tokens.len(),
                fill_ms: ms(begin - self.last),
                acoustic_ms,
                wave_ms: 0.0,
            });
        }
        let result = (self.submit)(block)?;
        if last {
            return Ok(());
        }
        let budget = if self.mode == Mode::Adaptive {
            let (samples, ready) = result.ok_or("adaptive sizing requires synchronous playback feedback")?;
            self.emitted += samples;
            let now = Instant::now();
            // Only the first callback paid for prompt prefill. Charging it
            // again to every predicted token forces short, costly windows
            // even on an idle host. Start with decoder time. Later intervals
            // include producer waits and downstream backpressure as well.
            let elapsed = (now - self.first_pcm.map_or(begin, |_| self.last)).as_secs_f64();
            let first = self.first_pcm.get_or_insert(ready);
            let remaining = self.emitted as f64 / SAMPLE_RATE as f64 - (now - *first).as_secs_f64();
            self.cost = (self.cost * 0.8).max(elapsed / self.size as f64);
            self.last = now;
            Some((remaining, self.cost))
        } else {
            None
        };
        self.size = next_size(self.size, budget);
        self.next += self.size;
        Ok(())
    }
}

/// Fixed growth gives repeatable takes. Adaptive growth uses only the
/// available playout lead, reserving 100 ms and a 25% cost margin.
fn next_size(size: usize, budget: Option<(f64, f64)>) -> usize {
    let limit = (size + size.div_ceil(2)).min(64);
    let Some((lead, cost)) = budget else {
        return limit;
    };
    // Discrete choices reduce boundary changes from small fluctuations.
    // Halve repeatedly until the estimate fits or reach the minimum.
    let affordable = (lead - 0.1) / (cost * 1.25).max(1e-6);
    if affordable >= limit as f64 {
        return limit;
    }
    let mut next = size;
    while next > 8 && affordable < next as f64 {
        next = next.div_ceil(2).max(8);
    }
    next
}

// A wire byte limit alone does not bound the quadratic attention graphs.
// Normalization can expand even a short sequence of digits substantially.
#[derive(Default)]
struct Budget {
    fragments: usize,
    phones: usize,
}

impl Budget {
    fn start(&mut self, pieces: &[String]) -> Result<usize> {
        if pieces.len() > 12 - self.fragments || pieces.iter().any(|s| s.chars().count() > 512) {
            return Err("too many fragments or excessively long fragment".into());
        }
        let offset = self.fragments;
        self.fragments += pieces.len();
        Ok(offset)
    }

    fn accept(&mut self, phones: usize) -> Result<()> {
        if phones > 512 || phones > 1536 - self.phones {
            return Err("too many phonemes for one request".into());
        }
        self.phones += phones;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_silent_phrase_does_not_end_the_line() {
        assert!(Stats::default().require_speech().is_err());
        let mut whole = Stats::default();
        whole.append(Stats::default());
        whole.append(Stats {
            tokens: vec![vec![19]],
            ..Stats::default()
        });
        assert!(whole.require_speech().is_ok());
    }

    #[test]
    fn normalization_and_sentence_limits_are_independent() {
        let mut total = Budget::default();
        assert!(total.start(&vec!["ok.".into(); 13]).is_err());
        assert!(total.start(&["x".repeat(513)]).is_err());
        assert_eq!(total.start(&["x".repeat(512)]).unwrap(), 0);
        assert_eq!(total.start(&vec!["ok.".into(); 11]).unwrap(), 1);
        assert!(total.start(&["next.".into()]).is_err());
        assert!(total.accept(513).is_err());
        for _ in 0..3 {
            total.accept(512).unwrap();
        }
        assert!(total.accept(1).is_err());
    }
    #[test]
    fn growth_backs_off_before_the_buffer_runs_out() {
        assert_eq!(next_size(20, None), 30);
        assert_eq!(next_size(60, None), 64);
        assert_eq!(next_size(32, Some((-0.1, 0.1))), 8);
        assert_eq!(next_size(12, Some((0.2, 0.1))), 8);
        assert_eq!(next_size(12, Some((0.48, 0.02))), 12);
        assert_eq!(next_size(20, Some((0.6, 0.02))), 20);
        assert_eq!(next_size(20, Some((8.0, 0.01))), 30);
        assert_eq!(next_size(64, Some((0.35, 0.02))), 8);
        assert_eq!(next_size(64, Some((0.58, 0.02))), 16);
    }
}

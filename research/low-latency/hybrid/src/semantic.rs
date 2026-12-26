//! CPU-only producer. Use the growing V2 Pro graph and the shipping sampler.
//! Ownership of every K/V output moves directly into the next call. The only
//! tensor copied out of the graph here is the small logits vector.

use std::{path::Path, time::Instant};

use kafka_lux::engine::{runtime, session};
use kafka_sovits::{Device, Settings, SovitsConfig, Stop, Voice, sampler::Sampler};
use ort::{
    session::{Session, SessionInputValue},
    value::{DynValue, Tensor, TensorRef},
};

use crate::{Result, Stats, check, ms};

pub struct Semantic {
    graph: Session,
    transcript: Vec<i64>,
    prompt: Vec<i64>,
    maximum: usize,
}

const LAYERS: usize = 24;
const EOS: usize = 1024;

impl Semantic {
    pub fn load(
        folder: &Path,
        cfg: &SovitsConfig,
        voice: Voice,
        transcript: Vec<i64>,
        threads: usize,
        int8: bool,
    ) -> Result<Self> {
        if (cfg.layers, cfg.heads, cfg.hidden, cfg.vocab) != (LAYERS, 16, 512, EOS + 1) {
            return Err("unexpected V2 Pro transformer dimensions".into());
        }
        let path = folder.join(if int8 { "t2s_int8.onnx" } else { "t2s.onnx" });
        let graph = session(&runtime(None)?, &path, Device::Cpu, threads)?;
        // Positional inputs avoid a name lookup and a new IO binding on every token.
        let cache: Vec<_> = ["k", "v"]
            .iter()
            .flat_map(|k| (0..LAYERS).map(move |i| format!("{k}{i}")))
            .collect();
        let inputs = ["phones", "tokens", "start"]
            .into_iter()
            .chain(cache.iter().map(String::as_str));
        let outputs = std::iter::once("logits".to_owned()).chain(cache.iter().map(|x| format!("{x}_out")));
        if !inputs.eq(graph.inputs().iter().map(|x| x.name())) || !outputs.eq(graph.outputs().iter().map(|x| x.name()))
        {
            return Err("unexpected V2 Pro cache ordering".into());
        }
        Ok(Self {
            graph,
            transcript,
            prompt: voice.prompt,
            maximum: 50 * cfg.max_sec,
        })
    }

    /// Same stopping and sampling rules as app/sovits/src/gpt.rs. A cut is a
    /// failed experiment. Never pass off a partially emitted take as complete.
    pub fn generate(
        &mut self,
        ids: &[i64],
        seed: u64,
        stop: &Stop,
        mut emit: impl FnMut(i64) -> Result<()>,
    ) -> Result<Stats> {
        check(stop)?;
        let mut stats = Stats::default();
        let phones = [self.transcript.as_slice(), ids].concat();
        let mut previous = self.prompt.clone();
        let limit = self.maximum.min(75 + 6 * ids.len()).min(1499);
        let mut sampler = Sampler::new(seed, EOS + 1);
        let settings = Settings::default().sampling;
        // Match the reference clocks. Prefill includes the first graph and
        // empty caches. Later steps include the preceding draw, never emit.
        let mut t = Instant::now();
        let mut draw = std::time::Duration::ZERO;
        let mut cache = (0..2 * LAYERS)
            .map(|_| Tensor::from_array(([1, 16, 0, 32], Vec::<f32>::new())).map(Tensor::into_dyn))
            .collect::<ort::Result<Vec<DynValue>>>()?;
        for step in 0..=limit {
            check(stop)?;
            let mut logits = {
                let (text, codes, pos) = if step == 0 {
                    (phones.as_slice(), previous.as_slice(), 0)
                } else {
                    (&[][..], &previous[previous.len() - 1..], previous.len() - 1)
                };
                let at = [pos as i64];
                let mut input: Vec<SessionInputValue<'_>> = Vec::with_capacity(3 + 2 * LAYERS);
                input.push(TensorRef::from_array_view(([1, text.len()], text))?.into());
                input.push(TensorRef::from_array_view(([1, codes.len()], codes))?.into());
                input.push(TensorRef::from_array_view(([1], &at[..]))?.into());
                input.extend(cache.drain(..).map(SessionInputValue::from));
                let mut y = self.graph.run(input.as_slice())?.into_iter();
                let (_, logits) = y.next().ok_or("missing logits")?;
                cache.extend(y.map(|(_, v)| v));
                logits.try_extract_tensor::<f32>()?.1.to_vec()
            };
            if logits.len() != EOS + 1 || !logits.iter().all(|x| x.is_finite()) {
                return Err("invalid transformer output".into());
            }
            if step == 0 {
                stats.prefill_ms = ms(t.elapsed());
            } else {
                stats.step_ms.push(ms(draw + t.elapsed()));
            }
            let drawing = Instant::now();
            let live = if step < 11 { EOS } else { EOS + 1 };
            let x = &mut logits[..live];
            let token = sampler.sample(x, &previous, &settings);
            let lead = (0..live).fold(0, |a, b| if x[b] > x[a] { b } else { a });
            if token == EOS || lead == EOS {
                return Ok(stats);
            }
            if step == limit {
                return Err("token cap reached".into());
            }
            previous.push(token as i64);
            draw = drawing.elapsed();
            emit(token as i64)?;
            t = Instant::now();
        }
        Err("token generation failed".into())
    }
}

//! The text-to-semantic model (`t2s.onnx`): one graph, run once over the reference clip and the line, then
//! once for each 40 ms token, in the order upstream's `Text2SemanticDecoder.infer_panel_naive` works.

use std::time::{Duration, Instant};

use kafka_lux::engine::output;
use ort::memory::{AllocationDevice, AllocatorType, MemoryInfo, MemoryType};
use ort::session::Session;
use ort::value::{DynValue, Tensor};

use crate::config::SovitsConfig;
use crate::sampler::{Sampler, Sampling};
use crate::{Device, Error, Result, Stop};

/// The most tokens upstream makes for one line (`range(1500)`): a minute of speech.
const MAX_STEPS: usize = 1500;
/// Upstream bars the end token for the first 11 steps (at least 0.4 s of speech).
const MIN_STEPS: usize = 11;

/// A line's semantic tokens (25 a second), and what they took.
#[derive(Debug, Clone)]
pub struct Generated {
    pub tokens: Vec<i64>,
    /// The first call, over the clip's and the line's phonemes and the clip's tokens.
    pub prefill: Duration,
    /// Every token after it, one call each.
    pub steps: Vec<Duration>,
}

pub struct Gpt {
    session: Session,
    device: Device,
    /// The caches' input and output names: `k0`, `k0_out`, ... then `v0`, `v0_out`, ...
    names: Vec<(String, String)>,
    /// (1, heads, 0, head size): a cache before the first call.
    empty: [usize; 4],
    vocab: usize,
    /// What the last line took so far, also when it was stopped: its first call, and each token after it.
    pub(crate) pace: (Duration, Vec<Duration>),
    /// Upstream's `early_stop_num`.
    longest: usize,
}

impl Gpt {
    pub fn new(session: Session, device: Device, cfg: &SovitsConfig) -> Result<Self> {
        let names: Vec<(String, String)> = ["k", "v"]
            .iter()
            .flat_map(|c| (0..cfg.layers).map(move |i| (format!("{c}{i}"), format!("{c}{i}_out"))))
            .collect();
        let has = |outlets: &[ort::value::Outlet], name: &str| outlets.iter().any(|o| o.name() == name);
        for (input, out) in &names {
            if !has(session.inputs(), input) || !has(session.outputs(), out) {
                return Err(Error::Format(format!(
                    "t2s.onnx has no cache {input:?}: export it again"
                )));
            }
        }
        if session.inputs().len() != names.len() + 3 {
            return Err(Error::Format(
                "t2s.onnx has more layers than sovits-onnx.json says".into(),
            ));
        }
        Ok(Gpt {
            session,
            device,
            names,
            empty: [1, cfg.heads, 0, cfg.hidden / cfg.heads],
            vocab: cfg.vocab,
            pace: Default::default(),
            longest: 50 * cfg.max_sec,
        })
    }

    /// One call: the logits after the last new position, and the caches with the new positions added. The
    /// caches are ONNX Runtime's own values, bound where the graph runs, so on a GPU they stay in its memory
    /// from call to call; only the logits come back.
    fn call(
        &mut self,
        phones: &[i64],
        tokens: &[i64],
        start: usize,
        cache: &[DynValue],
    ) -> Result<(Vec<f32>, Vec<DynValue>)> {
        let mut binding = self.session.create_binding()?;
        binding.bind_input("phones", &Tensor::from_array(([1, phones.len()], phones.to_vec()))?)?;
        binding.bind_input("tokens", &Tensor::from_array(([1, tokens.len()], tokens.to_vec()))?)?;
        binding.bind_input("start", &Tensor::from_array(([1usize], vec![start as i64]))?)?;
        for ((name, _), value) in self.names.iter().zip(cache) {
            binding.bind_input(name.as_str(), value)?;
        }
        let cpu = MemoryInfo::new(AllocationDevice::CPU, 0, AllocatorType::Device, MemoryType::CPUOutput)?;
        let here = match self.device {
            Device::Cpu => cpu.clone(),
            Device::Cuda => MemoryInfo::new(AllocationDevice::CUDA, 0, AllocatorType::Device, MemoryType::Default)?,
            Device::DirectMl | Device::DirectMlSoftware => MemoryInfo::new(
                AllocationDevice::DIRECTML,
                0,
                AllocatorType::Device,
                MemoryType::Default,
            )?,
        };
        binding.bind_output_to_device("logits", &cpu)?;
        for (_, name) in &self.names {
            binding.bind_output_to_device(name.as_str(), &here)?;
        }
        let mut outputs = self.session.run_binding(&binding)?;
        let logits = output(&outputs, "logits")?.1.to_vec();
        if logits.len() != self.vocab {
            let n = logits.len();
            return Err(Error::Runtime(format!("logits have {n} values, want {}", self.vocab)));
        }
        // A half-precision graph can overflow on some devices: an error now, not a minute of one token.
        if logits.iter().any(|v| !v.is_finite()) {
            return Err(Error::Runtime("the GPT gave values that are not numbers".into()));
        }
        let cache = self
            .names
            .iter()
            .map(|(_, name)| {
                outputs
                    .remove(name)
                    .ok_or_else(|| Error::Runtime(format!("t2s gave no {name:?}")))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok((logits, cache))
    }

    /// The semantic tokens of a line: `phones` are the clip's transcript's then the line's, `prompt` the
    /// clip's own tokens. `stop` is asked before every call.
    pub fn generate(
        &mut self,
        phones: &[i64],
        prompt: &[i64],
        sampling: &Sampling,
        seed: u64,
        stop: &Stop,
    ) -> Result<Generated> {
        if phones.is_empty() || prompt.is_empty() {
            return Err(Error::Format("a line needs phonemes and a voice's prompt".into()));
        }
        self.pace = Default::default();
        stop.check()?;
        let eos = self.vocab - 1;
        let mut sampler = Sampler::new(seed, self.vocab);
        let mut tokens = prompt.to_vec();

        let t = Instant::now();
        let empty = (0..self.names.len())
            .map(|_| Ok(Tensor::from_array((self.empty, Vec::<f32>::new()))?.into_dyn()))
            .collect::<Result<Vec<DynValue>>>()?;
        let (mut logits, mut cache) = self.call(phones, prompt, 0, &empty)?;
        self.pace.0 = t.elapsed();

        let mut step = 0;
        loop {
            let t = Instant::now();
            // The end token is the last of the vocabulary: out of reach for the first steps.
            let live = if step < MIN_STEPS { eos } else { self.vocab };
            let logits_now = &mut logits[..live];
            let token = sampler.sample(logits_now, &tokens, sampling);
            // Upstream stops when the end token leads after the repetition penalty, drawn or not.
            let leads = (0..live).fold(0, |best, i| if logits_now[i] > logits_now[best] { i } else { best });
            if token == eos || leads == eos {
                break;
            }
            tokens.push(token as i64);
            if tokens.len() - prompt.len() > self.longest || step + 1 == MAX_STEPS {
                // Upstream keeps the last `step` tokens of a line that never ended: all but the first.
                tokens.remove(prompt.len());
                break;
            }
            stop.check()?;
            step += 1;
            (logits, cache) = self.call(&[], &tokens[tokens.len() - 1..], tokens.len() - 1, &cache)?;
            self.pace.1.push(t.elapsed());
        }
        let tokens = tokens.split_off(prompt.len());
        if tokens.is_empty() {
            return Err(Error::Runtime("the model said nothing for this line".into()));
        }
        let (prefill, steps) = std::mem::take(&mut self.pace);
        Ok(Generated { tokens, prefill, steps })
    }
}

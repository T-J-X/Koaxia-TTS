//! The text-to-semantic model: once over the reference clip and the line, then once for each 40 ms token, in the order
//! upstream's `Text2SemanticDecoder.infer_panel_naive` works.
//!
//! It comes in two layouts. `t2s.onnx` is one graph whose caches grow with every token: the lightest on a processor.
//! `t2s_start.onnx` and `t2s_step.onnx` keep caches of a fixed length ([`ROOMS`]), so that no shape changes from token
//! to token: DirectML builds its program again for each new one.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kafka_lux::engine::{output, session_with};
use ort::environment::Environment;
use ort::memory::{AllocationDevice, Allocator, AllocatorType, MemoryInfo, MemoryType};
use ort::session::{IoBinding, Session, SessionOutputs};
use ort::value::{DynTensor, DynValue, Outlet, Tensor, TensorElementType};

use crate::config::SovitsConfig;
use crate::sampler::{Sampler, Sampling};
use crate::{Device, Error, Result, Stop};

/// The most tokens upstream makes for one line (`range(1500)`): a minute of speech.
const MAX_STEPS: usize = 1500;
/// Upstream bars the end token for the first 11 steps (at least 0.4 s of speech).
const MIN_STEPS: usize = 11;
/// The cache lengths the step graph is for: the clip's tokens, every phoneme and the line's tokens. A line takes the
/// shortest that is ready and holds it.
const ROOMS: [usize; 2] = [1024, 2048];
/// On DirectML the phonemes are padded to a multiple of this, so that most lines start with the shapes of the one before.
const PADDED: usize = 128;
/// The room kept at load for the line itself: about 60 phonemes and what they may come to.
const USUAL_LINE: usize = 60;

/// The most tokens a line of `phones` phonemes may take: six for each, over twice a slow speaker's, and three seconds.
/// A voice that loses its way stops there instead of after a minute.
pub(crate) fn token_limit(phones: usize) -> usize {
    75 + 6 * phones
}

/// A line's semantic tokens (25 a second), and what they took.
#[derive(Debug, Clone)]
pub struct Generated {
    pub tokens: Vec<i64>,
    /// The voice did not end the line: it took all the tokens a line may take.
    pub cut: bool,
    /// The first call, over the clip's and the line's phonemes and the clip's tokens.
    pub prefill: Duration,
    /// Every token after it, one call each.
    pub steps: Vec<Duration>,
}

pub struct Gpt {
    graphs: Graphs,
    vocab: usize,
    /// What the last line took so far, also when it was stopped: its first call, and each token after it.
    pub(crate) pace: (Duration, Vec<Duration>),
    /// Upstream's `early_stop_num`.
    longest: usize,
}

enum Graphs {
    Growing(Growing),
    Fixed(Fixed),
}

/// The caches' input and output names: `k0`, `k0_out`, ... then `v0`, `v0_out`, ...
fn cache_names(layers: usize) -> Vec<(String, String)> {
    ["k", "v"]
        .iter()
        .flat_map(|c| (0..layers).map(move |i| (format!("{c}{i}"), format!("{c}{i}_out"))))
        .collect()
}

fn on_cpu() -> Result<MemoryInfo<'static>> {
    Ok(MemoryInfo::new(
        AllocationDevice::CPU,
        0,
        AllocatorType::Device,
        MemoryType::CPUOutput,
    )?)
}

/// Where a graph on `device` keeps its caches.
fn memory_of(device: Device) -> Result<MemoryInfo<'static>> {
    let on = match device {
        Device::Cpu => return on_cpu(),
        Device::Cuda => AllocationDevice::CUDA,
        Device::DirectMl | Device::DirectMlSoftware => AllocationDevice::DIRECTML,
    };
    Ok(MemoryInfo::new(on, 0, AllocatorType::Device, MemoryType::Default)?)
}

/// Refuses a graph without these caches, or with more inputs than them and `others`.
fn check_caches(
    file: &str,
    names: &[(String, String)],
    inputs: Option<&[Outlet]>,
    outputs: &[Outlet],
    others: usize,
) -> Result<()> {
    let has = |outlets: &[Outlet], name: &str| outlets.iter().any(|o| o.name() == name);
    for (input, out) in names {
        if inputs.is_some_and(|i| !has(i, input)) || !has(outputs, out) {
            return Err(Error::Format(format!("{file} has no cache {input:?}: export it again")));
        }
    }
    if outputs.len() != names.len() + 1 || inputs.is_some_and(|i| i.len() != names.len() + others) {
        return Err(Error::Format(format!(
            "{file} has more layers than sovits-onnx.json says"
        )));
    }
    Ok(())
}

fn ints<const N: usize>(shape: [usize; N], values: Vec<i64>) -> Result<Tensor<i64>> {
    Ok(Tensor::from_array((shape, values))?)
}

/// One graph with caches that grow.
struct Growing {
    session: Session,
    here: MemoryInfo<'static>,
    names: Vec<(String, String)>,
    /// (1, heads, 0, head size): a cache before the first call.
    empty: [usize; 4],
    /// After the last call.
    cache: Vec<DynValue>,
}

impl Growing {
    fn new(session: Session, device: Device, cfg: &SovitsConfig) -> Result<Self> {
        let names = cache_names(cfg.layers);
        check_caches("t2s.onnx", &names, Some(session.inputs()), session.outputs(), 3)?;
        Ok(Growing {
            session,
            here: memory_of(device)?,
            names,
            empty: [1, cfg.heads, 0, cfg.hidden / cfg.heads],
            cache: Vec::new(),
        })
    }

    /// One call: the logits after the last new position, and the caches with the new positions added. The
    /// caches are ONNX Runtime's own values, bound where the graph runs, so on a GPU they stay in its memory
    /// from call to call; only the logits come back.
    fn call(&mut self, phones: &[i64], tokens: &[i64], start: usize) -> Result<Vec<f32>> {
        if start == 0 {
            self.cache = (0..self.names.len())
                .map(|_| Ok(Tensor::from_array((self.empty, Vec::<f32>::new()))?.into_dyn()))
                .collect::<Result<_>>()?;
        }
        let mut binding = self.session.create_binding()?;
        binding.bind_input("phones", &ints([1, phones.len()], phones.to_vec())?)?;
        binding.bind_input("tokens", &ints([1, tokens.len()], tokens.to_vec())?)?;
        binding.bind_input("start", &ints([1], vec![start as i64])?)?;
        for ((name, _), value) in self.names.iter().zip(&self.cache) {
            binding.bind_input(name.as_str(), value)?;
        }
        binding.bind_output_to_device("logits", &on_cpu()?)?;
        for (_, name) in &self.names {
            binding.bind_output_to_device(name.as_str(), &self.here)?;
        }
        let mut outputs = self.session.run_binding(&binding)?;
        let logits = logits_of(&outputs)?;
        self.cache = self
            .names
            .iter()
            .map(|(_, name)| {
                outputs
                    .remove(name)
                    .ok_or_else(|| Error::Runtime(format!("t2s gave no {name:?}")))
            })
            .collect::<Result<_>>()?;
        Ok(logits)
    }
}

/// The start graph, and the step graph at each cache length used so far.
struct Fixed {
    step_file: PathBuf,
    env: Environment,
    device: Device,
    threads: usize,
    names: Vec<(String, String)>,
    /// (1, heads, room, head size), with `room` still 0.
    shape: [usize; 4],
    start: Session,
    rooms: Vec<Room>,
    /// The least that the phonemes are padded to on DirectML: the transcript and a usual line.
    least: usize,
    /// The line's: which of `rooms`, the cache's next free place, and which of the two bindings is next.
    now: usize,
    place: usize,
    turn: usize,
}

/// The step graph at one cache length, with every cache bound once. A graphics card reads one set of buffers and writes
/// the other, and the two change places at every token. The processor needs only one: the graph's first use of a cache
/// is the write into it, which ONNX Runtime does in place when both are the same memory.
struct Room {
    places: usize,
    session: Session,
    start: IoBinding,
    steps: Vec<IoBinding>,
    /// The clip's tokens as `start` has them bound. A voice's are the same for every line, so they are bound once.
    prompt: Vec<i64>,
}

impl Fixed {
    /// `given` is how many tokens and phonemes the voice puts before every line. The room for a usual line of it is made
    /// ready now, a longer one when a line needs it.
    fn new(
        [start_file, step_file]: [PathBuf; 2],
        env: &Environment,
        device: Device,
        threads: usize,
        cfg: &SovitsConfig,
        [prompt, transcript]: [usize; 2],
    ) -> Result<Self> {
        let names = cache_names(cfg.layers);
        let start = session_with(env, &start_file, device, threads, &[])?;
        check_caches("t2s_start.onnx", &names, None, start.outputs(), 4)?;
        let mut graphs = Fixed {
            step_file,
            env: env.clone(),
            device,
            threads,
            names,
            shape: [1, cfg.heads, 0, cfg.hidden / cfg.heads],
            start,
            rooms: Vec::new(),
            least: (transcript + USUAL_LINE).next_multiple_of(PADDED),
            now: 0,
            place: 0,
            turn: 0,
        };
        let usual = prompt + transcript + USUAL_LINE + token_limit(USUAL_LINE);
        graphs.now = graphs.room_for(usual.max(prompt + graphs.padded(1)))?;
        Ok(graphs)
    }

    /// The shortest ready room with this many places, or a longer one made ready. So a short line never waits for a
    /// room of its own, and DirectML does not build the start graph again between a short line and an ordinary one.
    fn room_for(&mut self, places: usize) -> Result<usize> {
        let ready = self.rooms.iter().enumerate().filter(|(_, r)| r.places >= places);
        if let Some((i, _)) = ready.min_by_key(|(_, r)| r.places) {
            return Ok(i);
        }
        let Some(places) = ROOMS.into_iter().find(|&r| r >= places) else {
            return Err(too_long());
        };
        let room = [("room", places as i64)];
        let session = session_with(&self.env, &self.step_file, self.device, self.threads, &room)?;
        check_caches(
            "t2s_step.onnx",
            &self.names,
            Some(session.inputs()),
            session.outputs(),
            4,
        )?;
        let shape = [1, self.shape[1], places, self.shape[3]];
        let kind = |outlets: &[Outlet], name: &str| {
            let outlet = outlets.iter().find(|o| o.name() == name);
            outlet
                .and_then(|o| o.dtype().tensor_type())
                .unwrap_or(TensorElementType::Float32)
        };
        let memory = Allocator::new(&session, memory_of(self.device)?)?;
        let mut sets: Vec<Vec<DynTensor>> = (0..if self.device == Device::Cpu { 1 } else { 2 })
            .map(|_| {
                self.names
                    .iter()
                    .map(|(name, _)| Ok(DynTensor::new(&memory, kind(session.inputs(), name), shape)?))
                    .collect()
            })
            .collect::<Result<_>>()?;
        let count = sets.len();
        let mut steps = Vec::new();
        for turn in 0..count {
            let mut binding = session.create_binding()?;
            for ((name, _), cache) in self.names.iter().zip(&sets[turn]) {
                binding.bind_input(name.as_str(), cache)?;
            }
            binding.bind_output_to_device("logits", &on_cpu()?)?;
            for ((_, name), cache) in self.names.iter().zip(&mut sets[(turn + 1) % count]) {
                binding.bind_output(name.as_str(), cache)?;
            }
            steps.push(binding);
        }
        let mut start = self.start.create_binding()?;
        start.bind_input("room", &ints([1], vec![places as i64])?)?;
        start.bind_output_to_device("logits", &on_cpu()?)?;
        for ((_, name), cache) in self.names.iter().zip(&mut sets[0]) {
            start.bind_output(name.as_str(), cache)?;
        }
        self.rooms.push(Room {
            places,
            session,
            start,
            steps,
            prompt: Vec::new(),
        });
        Ok(self.rooms.len() - 1)
    }

    /// The phonemes with their padding.
    fn padded(&self, phones: usize) -> usize {
        match self.device {
            Device::DirectMl | Device::DirectMlSoftware => phones.next_multiple_of(PADDED).max(self.least),
            Device::Cpu | Device::Cuda => phones,
        }
    }

    /// A line's first call. `most` is how many tokens it may take, and its room has places for them all, or is the
    /// longest there is: people take under half of `most`, so a long sentence still fits in that.
    fn first(&mut self, phones: &[i64], prompt: &[i64], most: usize) -> Result<Vec<f32>> {
        let padded = self.padded(phones.len());
        let used = prompt.len() + phones.len();
        let longest = ROOMS[ROOMS.len() - 1];
        if used + MIN_STEPS > longest {
            return Err(too_long());
        }
        let padded = padded.min(longest - prompt.len());
        self.now = self.room_for((used + most).min(longest).max(prompt.len() + padded))?;
        let room = &mut self.rooms[self.now];
        let mut filled = phones.to_vec();
        filled.resize(padded, 0);
        room.start.bind_input("phones", &ints([1, padded], filled)?)?;
        room.start.bind_input("real", &ints([1], vec![phones.len() as i64])?)?;
        if room.prompt != prompt {
            room.prompt.clear(); // a binding that fails leaves none that counts
            room.start
                .bind_input("tokens", &ints([1, prompt.len()], prompt.to_vec())?)?;
            room.prompt = prompt.to_vec();
        }
        (self.place, self.turn) = (used, 0);
        logits_of(&self.start.run_binding(&room.start)?)
    }

    /// A line's next call: `token` is the last one made, and `at` its place among the clip's tokens and the line's.
    fn next(&mut self, token: i64, at: usize) -> Result<Vec<f32>> {
        let room = &mut self.rooms[self.now];
        if self.place >= room.places {
            return Err(too_long());
        }
        let hidden: Vec<bool> = (0..room.places).map(|i| i > self.place).collect();
        let turn = self.turn;
        self.turn = (turn + 1) % room.steps.len();
        let binding = &mut room.steps[turn];
        binding.bind_input("token", &ints([1, 1], vec![token])?)?;
        binding.bind_input("at", &ints([1], vec![at as i64])?)?;
        binding.bind_input("place", &ints([1], vec![self.place as i64])?)?;
        binding.bind_input("hidden", &Tensor::from_array(([1, 1, 1, room.places], hidden))?)?;
        self.place += 1;
        logits_of(&room.session.run_binding(binding)?)
    }
}

fn too_long() -> Error {
    Error::Format("the line is too long to say in one go".into())
}

fn logits_of(outputs: &SessionOutputs<'_>) -> Result<Vec<f32>> {
    let logits = output(outputs, "logits")?.1.to_vec();
    // A half-precision graph can overflow on some devices: an error now, not a minute of one token.
    if logits.iter().any(|v| !v.is_finite()) {
        return Err(Error::Runtime("the GPT gave values that are not numbers".into()));
    }
    Ok(logits)
}

impl Gpt {
    /// The GPT of a folder on one device. `fixed` asks for the layout with caches of a fixed length, or against it; left
    /// out, a graphics card takes it where the folder has it, and the processor does not. `given` is how many tokens
    /// and how many phonemes the voice puts before every line.
    pub(crate) fn load(
        folder: &Path,
        env: &Environment,
        device: Device,
        opts: &crate::EngineOptions,
        cfg: &SovitsConfig,
        given: [usize; 2],
    ) -> Result<Self> {
        let end = if opts.fp16 { "_fp16.onnx" } else { ".onnx" };
        let files = ["t2s_start", "t2s_step"].map(|name| folder.join(format!("{name}{end}")));
        let there = files.iter().all(|f| f.is_file());
        // Half precision has no other layout, and int8 is for the processor, which is faster with caches that grow.
        let asked = match opts {
            crate::EngineOptions { fp16: true, .. } => Some(true),
            crate::EngineOptions { int8: true, .. } => Some(false),
            _ => opts.fixed_cache,
        };
        let fixed = match asked {
            Some(true) if !there => {
                let [start, step] = files.each_ref().map(|f| crate::name_of(f));
                return Err(Error::Format(format!(
                    "the folder has no {start} and {step}: export the model again with --two-graphs{}",
                    if opts.fp16 { " --fp16" } else { "" }
                )));
            }
            Some(asked) => asked,
            None => device != Device::Cpu && there,
        };
        let graphs = if fixed {
            Graphs::Fixed(Fixed::new(files, env, device, opts.threads, cfg, given)?)
        } else {
            let file = if opts.int8 { "t2s_int8.onnx" } else { "t2s.onnx" };
            let session = session_with(env, &folder.join(file), device, opts.threads, &[])?;
            Graphs::Growing(Growing::new(session, device, cfg)?)
        };
        Ok(Gpt {
            graphs,
            vocab: cfg.vocab,
            pace: Default::default(),
            longest: 50 * cfg.max_sec,
        })
    }

    /// Whether its caches have a fixed length.
    pub fn is_fixed(&self) -> bool {
        matches!(self.graphs, Graphs::Fixed(_))
    }

    fn sized(&self, logits: Vec<f32>) -> Result<Vec<f32>> {
        if logits.len() != self.vocab {
            let n = logits.len();
            return Err(Error::Runtime(format!("logits have {n} values, want {}", self.vocab)));
        }
        Ok(logits)
    }

    /// The semantic tokens of a line: `phones` are the clip's transcript's then the line's, `prompt` the
    /// clip's own tokens. It takes at most `limit` tokens. `stop` is asked before every call.
    pub fn generate(
        &mut self,
        phones: &[i64],
        prompt: &[i64],
        limit: usize,
        sampling: &Sampling,
        seed: u64,
        stop: &Stop,
    ) -> Result<Generated> {
        self.generate_with_callback(phones, prompt, limit, sampling, seed, stop, |_| Ok(()))
    }

    /// [`Gpt::generate`], telling `on_tokens` the line's tokens so far after each one that is kept, so that their
    /// sound can be made while the rest are. Its time is not a token's: `steps` and `pace` leave it out. An error
    /// from it ends the line. A line that is cut loses its first token after the last call, as upstream's does.
    #[expect(clippy::too_many_arguments, reason = "generate's seven, and the callback")]
    pub fn generate_with_callback(
        &mut self,
        phones: &[i64],
        prompt: &[i64],
        limit: usize,
        sampling: &Sampling,
        seed: u64,
        stop: &Stop,
        mut on_tokens: impl FnMut(&[i64]) -> Result<()>,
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
        let longest = self.longest.min(limit);
        let logits = match &mut self.graphs {
            Graphs::Growing(g) => g.call(phones, prompt, 0)?,
            // The last token is never put in: one more than `longest` is made.
            Graphs::Fixed(g) => g.first(phones, prompt, longest)?,
        };
        let mut logits = self.sized(logits)?;
        self.pace.0 = t.elapsed();

        let mut step = 0;
        let cut = loop {
            let t = Instant::now();
            // The end token is the last of the vocabulary: out of reach for the first steps.
            let live = if step < MIN_STEPS { eos } else { self.vocab };
            let logits_now = &mut logits[..live];
            let token = sampler.sample(logits_now, &tokens, sampling);
            // Upstream stops when the end token leads after the repetition penalty, drawn or not.
            let leads = (0..live).fold(0, |best, i| if logits_now[i] > logits_now[best] { i } else { best });
            if token == eos || leads == eos {
                break false;
            }
            tokens.push(token as i64);
            if tokens.len() - prompt.len() > longest || step + 1 == MAX_STEPS {
                // Upstream keeps the last `step` tokens of a line that never ended: all but the first.
                tokens.remove(prompt.len());
                break true;
            }
            let drawn = t.elapsed();
            on_tokens(&tokens[prompt.len()..])?;
            let t = Instant::now();
            stop.check()?;
            step += 1;
            let at = tokens.len() - 1;
            let made = match &mut self.graphs {
                Graphs::Growing(g) => g.call(&[], &tokens[at..], at)?,
                Graphs::Fixed(g) => g.next(tokens[at], at)?,
            };
            logits = self.sized(made)?;
            self.pace.1.push(drawn + t.elapsed());
        };
        let tokens = tokens.split_off(prompt.len());
        if tokens.is_empty() {
            return Err(Error::Runtime("the model said nothing for this line".into()));
        }
        let (prefill, steps) = std::mem::take(&mut self.pace);
        Ok(Generated {
            tokens,
            cut,
            prefill,
            steps,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_is_over_what_people_say() {
        // 14 phonemes a second is an ordinary pace and 7 a very slow one, at 25 tokens a second.
        for phones in [1, 35, 200] {
            assert!(token_limit(phones) >= 25 * phones / 7 + 25, "{phones}");
        }
        // A usual line of a voice with a 10 s clip fits the shorter room.
        assert!(265 + 120 + USUAL_LINE + token_limit(USUAL_LINE) <= ROOMS[0]);
    }
}

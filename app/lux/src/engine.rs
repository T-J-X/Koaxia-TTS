//! The engine: three ONNX Runtime sessions and the steps between them, as `LuxTTSBackend.say`.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ort::environment::Environment;
use ort::ep;
use ort::session::Session;
use ort::session::builder::{GraphOptimizationLevel, SessionBuilder};
use ort::value::{Tensor, TensorRef};

use crate::card::Card;
use crate::clauses;
use crate::config::{GRAPHS, LuxConfig};
use crate::dsp::{self, Istft, N_BINS, N_MELS, Prompt};
use crate::noise::TorchRng;
use crate::phonemize::Phonemizer;
use crate::solver;
use crate::tokens::TokenTable;
use crate::{Error, Result};

/// Which execution provider to ask ONNX Runtime for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// CUDA, then DirectML (Windows), then the CPU: the first that the loaded runtime supports.
    Auto,
    Cpu,
    Cuda,
    DirectMl,
    /// DirectML on Windows' software renderer. Never what a player gets: it lets a machine without a card (CI) run the
    /// graphs through DirectML.
    DirectMlSoftware,
}

impl std::str::FromStr for Provider {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "auto" => Ok(Provider::Auto),
            "cpu" => Ok(Provider::Cpu),
            "cuda" | "gpu" => Ok(Provider::Cuda),
            "directml" | "dml" => Ok(Provider::DirectMl),
            "directml-software" => Ok(Provider::DirectMlSoftware),
            other => Err(format!(
                "unknown provider {other:?} (auto, cpu, cuda, directml, directml-software)"
            )),
        }
    }
}

/// Where the graphs run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    Cpu,
    Cuda,
    DirectMl,
    DirectMlSoftware,
}

impl Device {
    pub fn name(self) -> &'static str {
        match self {
            Device::Cpu => "CPU",
            Device::Cuda => "CUDA",
            Device::DirectMl => "DirectML",
            Device::DirectMlSoftware => "DirectML in software",
        }
    }

    /// The graphics card this device is on this PC. `None` for the processor, and where Windows does not say.
    pub fn card(self) -> Option<Card> {
        match self {
            Device::Cpu => None,
            Device::Cuda => Card::cuda(),
            Device::DirectMl => Card::fast(),
            Device::DirectMlSoftware => Card::software(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct EngineOptions {
    pub provider: Provider,
    /// Threads inside each graph call; 0 leaves ONNX Runtime's default (one per physical core).
    pub threads: usize,
    /// Use the `*_int8.onnx` graphs (dynamic int8 weights).
    pub int8: bool,
    /// Seed the noise of every line, as the Python backend does with 1234. `None`: a new seed each line.
    pub seed: Option<u64>,
    /// The ONNX Runtime library (`onnxruntime.dll` / `libonnxruntime.so`). `None`: `ORT_DYLIB_PATH`, then
    /// the file beside the running exe.
    pub runtime: Option<PathBuf>,
    /// GPT-SoVITS only: the `*_fp16.onnx` graphs (half precision), for graphics cards. It goes before `int8`.
    pub fp16: bool,
    /// GPT-SoVITS only: the GPT's graphs with caches of a fixed length (`true`) or the one that grows (`false`).
    /// `None`: what suits the device. The GPT of `fp16` has only the first, that of `int8` only the second.
    pub fixed_cache: Option<bool>,
    /// GPT-SoVITS only, format 3: mask and pad the decoder's inputs to fixed lengths and make sound in windows.
    /// Independent of the GPT's caches. Off unless requested.
    pub padded_decoder: bool,
    /// Clause streaming in [`LuxEngine::say_streaming`] (`LuxStream`, as the Python worker): on by default.
    pub stream: bool,
}

impl Default for EngineOptions {
    fn default() -> Self {
        EngineOptions {
            provider: Provider::Auto,
            threads: 0,
            int8: false,
            seed: Some(1234),
            runtime: None,
            fp16: false,
            fixed_cache: None,
            padded_decoder: false,
            stream: true,
        }
    }
}

/// One spoken line.
#[derive(Debug, Clone)]
pub struct Synthesis {
    /// 24 kHz mono, -1..1.
    pub audio: Vec<f32>,
    /// Mel frames of the line, without the prompt (93.75 a second: 256 samples each). Not the server's
    /// 12.5-a-second frames of `pacing.py`: those are `audio.len() / 1920`.
    pub mel_frames: usize,
    /// Time from phoneme ids to audio (phonemizing not included).
    pub elapsed: Duration,
}

impl Synthesis {
    pub fn seconds(&self) -> f64 {
        self.audio.len() as f64 / dsp::SAMPLE_RATE as f64
    }

    /// Seconds of speech per second of work (the Python backend's "speed"); 1 / real-time factor.
    pub fn speed(&self) -> f64 {
        self.seconds() / self.elapsed.as_secs_f64().max(1e-6)
    }
}

/// One line said by [`LuxEngine::say_streaming`].
#[derive(Debug, Clone)]
pub struct Streamed {
    /// Samples sent, joins included.
    pub samples: usize,
    /// From the call to the first piece sent.
    pub first_audio: Duration,
    pub elapsed: Duration,
    /// 1 when made whole, 2 when streamed as its first clause and the rest.
    pub clauses: usize,
}

/// Every intermediate of one line, for the parity tests.
#[derive(Debug, Clone)]
pub struct Trace {
    /// (frames incl. prompt, 100)
    pub text_condition: Vec<f32>,
    /// (line frames, 100): the solver's output without the prompt.
    pub features: Vec<f32>,
    pub audio: Vec<f32>,
}

/// The ONNX Runtime library this process loaded (kept from the moment ort has it: ort cannot load another)
/// and its environment (kept once built). A load or build that failed is tried again on the next call.
struct Runtime {
    lib: Option<PathBuf>,
    version: Option<String>,
    env: Option<Environment>,
}

static RUNTIME: Mutex<Runtime> = Mutex::new(Runtime {
    lib: None,
    version: None,
    env: None,
});

/// Where ONNX Runtime is looked for when no path is given.
pub fn default_runtime_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("ORT_DYLIB_PATH") {
        return Some(PathBuf::from(p));
    }
    let name = if cfg!(windows) {
        "onnxruntime.dll"
    } else {
        "libonnxruntime.so"
    };
    let beside = std::env::current_exe().ok()?.parent()?.join(name);
    beside.is_file().then_some(beside)
}

/// Loads ONNX Runtime once per process, for every in-process engine (LuxTTS and GPT-SoVITS). `None` takes
/// whatever is loaded (or the default library); a later call naming another library is refused, since a process
/// holds one ONNX Runtime: switching builds, CPU to DirectML say, takes a restart of the process.
pub fn runtime(path: Option<&Path>) -> Result<Environment> {
    let mut rt = RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
    let same_file = |a: &Path, b: &Path| match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    };
    if let (Some(loaded), Some(wanted)) = (&rt.lib, path)
        && !same_file(wanted, loaded)
    {
        return Err(Error::Runtime(format!(
            "ONNX Runtime is already loaded from {}; using {} takes a restart",
            loaded.display(),
            wanted.display()
        )));
    }
    if let Some(env) = &rt.env {
        return Ok(env.clone());
    }
    let lib = match &rt.lib {
        Some(lib) => lib.clone(),
        None => {
            let lib = path
                .map(Path::to_path_buf)
                .or_else(default_runtime_path)
                .ok_or_else(|| {
                    Error::Runtime(
                        "ONNX Runtime was not found: put onnxruntime.dll beside the exe or set \
                         ORT_DYLIB_PATH"
                            .into(),
                    )
                })?;
            let lib = std::path::absolute(&lib).unwrap_or(lib);
            if !lib.is_file() {
                return Err(Error::Runtime(format!(
                    "ONNX Runtime was not found at {}",
                    lib.display()
                )));
            }
            #[cfg(windows)]
            load_with_its_folder(&lib)?;
            lib
        }
    };
    // Once this succeeds ort holds the library for the life of the process, whatever happens next.
    let builder = ort::init_from(&lib).map_err(|e| Error::Runtime(format!("cannot load {}: {e}", lib.display())))?;
    rt.lib = Some(lib.clone());
    rt.version = library_version(&lib);
    let env = builder
        .with_name("kafka-lux")
        .with_telemetry(false) // (Microsoft's own builds report how they are used, unless told not to)
        .build()
        .map_err(|e| Error::Runtime(format!("cannot start ONNX Runtime from {}: {e}", lib.display())))?;
    rt.env = Some(env.clone());
    Ok(env)
}

/// The version of the ONNX Runtime this process loaded ("1.24.4").
pub fn runtime_version() -> Option<String> {
    RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).version.clone()
}

/// `OrtApiBase.GetVersionString` of a library that is loaded already.
fn library_version(lib: &Path) -> Option<String> {
    type Base = unsafe extern "system" fn() -> *const ort::sys::OrtApiBase;
    // SAFETY: ort has loaded this very library and called the same function with the same signature. The string is a
    // constant inside the library, copied before this handle is dropped, and ort keeps its own.
    unsafe {
        let library = libloading::Library::new(lib).ok()?;
        let base = library.get::<Base>(b"OrtGetApiBase\0").ok()?();
        let text = (base.as_ref()?.GetVersionString)();
        Some(std::ffi::CStr::from_ptr(text).to_str().ok()?.to_string())
    }
}

/// Windows looks for a DLL's dependencies beside the exe, in System32 and on PATH, not beside the DLL: an
/// ONNX Runtime in another folder (a DirectML build, say) would pick up System32's older DirectML.dll, or
/// fail. Loading it first with `LOAD_WITH_ALTERED_SEARCH_PATH` resolves every dependency from its own
/// folder; ort's load of the same path then gets this module.
#[cfg(windows)]
fn load_with_its_folder(lib: &Path) -> Result<()> {
    use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library};
    // SAFETY: loading a DLL runs its initialisation; this is the ONNX Runtime library that ort loads next
    // in any case. The path is absolute, as the flag requires.
    let library = unsafe { Library::load_with_flags(lib, LOAD_WITH_ALTERED_SEARCH_PATH) }
        .map_err(|e| Error::Runtime(format!("cannot load {}: {e}", lib.display())))?;
    // Kept for the life of the process, as ort keeps its own handle.
    std::mem::forget(library);
    Ok(())
}

/// One named f32 output, or an error naming it (a graph from another export may name its outputs otherwise).
pub fn output<'a>(outputs: &'a ort::session::SessionOutputs<'_>, name: &str) -> Result<(&'a [i64], &'a [f32])> {
    let value = outputs
        .get(name)
        .ok_or_else(|| Error::Format(format!("the graph has no output named {name:?}")))?;
    let (shape, data) = value.try_extract_tensor::<f32>()?;
    Ok((&shape[..], data))
}

fn rt(e: impl std::fmt::Display) -> Error {
    crate::failure(&e.to_string())
}

/// The most of a card's memory one graph may keep in hand on CUDA. A voice is to stay under 2 GB beside a game, and
/// without a limit ONNX Runtime takes what it can.
const CUDA_LIMIT: usize = 2 << 30;

/// CUDA for a voice beside a game. cuDNN picks its convolutions by rule: ONNX Runtime's default tries every way there is
/// again for each new length of a line. Memory grows in powers of two, ONNX Runtime's default: grown by exactly what is
/// asked for, a cache that is longer at every token finds no freed piece it fits in, and the limit is reached in a line.
fn cuda() -> ep::ExecutionProviderDispatch {
    ep::CUDA::default()
        .with_conv_algorithm_search(ep::cuda::ConvAlgorithmSearch::Heuristic)
        .with_memory_limit(CUDA_LIMIT)
        .build()
        .error_on_failure()
}

/// DirectML on the card Windows calls the fast one: left to itself with a number, a laptop would take its slow one.
fn directml() -> ep::ExecutionProviderDispatch {
    let dml = ep::DirectML::default();
    match Card::fast() {
        Some(card) => dml.with_device_id(card.index as i32),
        None => dml.with_performance_preference(ep::directml::PerformancePreference::HighPerformance),
    }
    .build()
    .error_on_failure()
}

#[cfg(windows)]
fn on_software(mut b: SessionBuilder) -> Result<SessionBuilder> {
    use ort::AsPointer;
    let lib = RUNTIME.lock().unwrap_or_else(|p| p.into_inner()).lib.clone();
    let lib = lib.ok_or_else(|| Error::Runtime("ONNX Runtime is not loaded".into()))?;
    crate::card::software_directml(b.ptr_mut(), &lib)?;
    Ok(b)
}

#[cfg(not(windows))]
fn on_software(_: SessionBuilder) -> Result<SessionBuilder> {
    Err(Error::Runtime("DirectML is only on Windows".into()))
}

/// One graph on one device, with the options every engine here uses (all graph optimisations; DirectML's
/// memory pattern off).
pub fn session(env: &Environment, path: &Path, device: Device, threads: usize) -> Result<Session> {
    session_with(env, path, device, threads, &[])
}

/// [`session`] with some of the graph's free dimensions set, by name. DirectML then builds its program while loading.
pub fn session_with(
    env: &Environment,
    path: &Path,
    device: Device,
    threads: usize,
    sizes: &[(&str, i64)],
) -> Result<Session> {
    open_graph(builder(env, path, device, threads, sizes)?, path)
}

/// The backup always runs on two CPU threads. Only the test app can ask them
/// to sleep between operations in the paired Windows measurement.
pub(crate) fn backup_session(env: &Environment, path: &Path) -> Result<Session> {
    let b = builder(env, path, Device::Cpu, 2, &[])?;
    #[cfg(feature = "test-hooks")]
    let b = match std::env::var_os("KAFKA_TTS_TEST_BACKUP_SPIN") {
        None => b,
        Some(mode) if mode == "off" => b.with_intra_op_spinning(false).map_err(rt)?,
        Some(_) => return Err(Error::Format("invalid backup scheduling test".into())),
    };
    open_graph(b, path)
}

fn builder(
    env: &Environment,
    path: &Path,
    device: Device,
    threads: usize,
    sizes: &[(&str, i64)],
) -> Result<SessionBuilder> {
    if !path.is_file() {
        return Err(Error::Format(format!("missing {}", crate::file_name(path))));
    }
    let mut b = Session::builder(env)?
        .with_optimization_level(GraphOptimizationLevel::All)
        .map_err(rt)?;
    if threads > 0 {
        b = b.with_intra_threads(threads).map_err(rt)?;
    }
    for &(name, size) in sizes {
        b = b.with_dimension_override(name, size).map_err(rt)?;
    }
    Ok(match device {
        Device::Cpu => b,
        Device::Cuda => b.with_execution_providers([cuda()]).map_err(rt)?,
        // DirectML needs the memory pattern off and sequential execution (the default).
        Device::DirectMl => b
            .with_memory_pattern(false)
            .map_err(rt)?
            .with_execution_providers([directml()])
            .map_err(rt)?,
        Device::DirectMlSoftware => on_software(b.with_memory_pattern(false).map_err(rt)?)?,
    })
}

fn open_graph(mut b: SessionBuilder, path: &Path) -> Result<Session> {
    b.commit_from_file(path)
        .map_err(|e| crate::load_failure(path, &e.to_string()))
}

/// The devices to try, in order, for a provider choice.
pub fn candidates(p: Provider) -> &'static [Device] {
    match p {
        Provider::Auto if cfg!(windows) => &[Device::Cuda, Device::DirectMl, Device::Cpu],
        Provider::Auto => &[Device::Cuda, Device::Cpu],
        Provider::Cpu => &[Device::Cpu],
        Provider::Cuda => &[Device::Cuda],
        Provider::DirectMl => &[Device::DirectMl],
        Provider::DirectMlSoftware => &[Device::DirectMlSoftware],
    }
}

/// Safety factor on the predicted time to make the rest of a streamed sentence (`STREAM_MARGIN` in luxtts.py).
const STREAM_MARGIN: f64 = 1.25;
/// A gap this short reads as a slightly longer comma pause (`STREAM_SLACK_S`).
const STREAM_SLACK_S: f64 = 0.15;

fn scalar_f32(v: f32) -> Result<Tensor<f32>> {
    Ok(Tensor::from_array(((), vec![v]))?)
}

pub struct LuxEngine {
    te: Session,
    fm: Session,
    voc: Session,
    cfg: LuxConfig,
    tokens: TokenTable,
    prompt: Prompt,
    prompt_ids: Vec<i64>,
    device: Device,
    seed: Option<u64>,
    lines: u64,
    istft: Istft,
    stream: bool,
    stream_always: bool,
    /// Seconds per mel frame processed (prompt plus line), from the lines made so far.
    frame_cost: Option<f64>,
}

impl LuxEngine {
    /// [`LuxEngine::load`] with the reference transcript as text, phonemized by `phonemizer`.
    pub fn load_with_text(
        model_dir: &Path,
        ref_wav: &Path,
        ref_text: &str,
        phonemizer: &mut dyn Phonemizer,
        opts: &EngineOptions,
    ) -> Result<Self> {
        if ref_text.trim().is_empty() {
            return Err(Error::Format("the reference clip's transcript is empty".into()));
        }
        let ref_phonemes = phonemizer.phonemize(ref_text.trim())?;
        Self::load(model_dir, ref_wav, &ref_phonemes, opts)
    }

    /// Loads the graphs from `model_dir` (`text_encoder.onnx`, `fm_decoder.onnx`, `vocos.onnx`,
    /// `tokens.txt`, `luxtts-onnx.json`) and the reference clip with its transcript's phonemes. The
    /// transcript must be the clip's: the model times every line from the clip's frames per phoneme, so a
    /// missing one is an error, not a stand-in (Python's backend falls back to "Hello.", which mistimes).
    pub fn load(model_dir: &Path, ref_wav: &Path, ref_phonemes: &str, opts: &EngineOptions) -> Result<Self> {
        let cfg = LuxConfig::load(model_dir)?;
        let tokens = TokenTable::load(&model_dir.join("tokens.txt"))?;
        let prompt = dsp::prompt_features(&dsp::read_wav(ref_wav)?, cfg.target_rms, cfg.feat_scale)?;
        if prompt.frames >= cfg.max_frames / 2 {
            return Err(Error::Format(format!(
                "the reference clip is too long ({} frames)",
                prompt.frames
            )));
        }
        if ref_phonemes.trim().is_empty() {
            return Err(Error::Format("the reference clip's transcript has no phonemes".into()));
        }
        let prompt_ids = tokens.ids(ref_phonemes);
        let env = runtime(opts.runtime.as_deref())?;
        let sfx = if opts.int8 { "_int8" } else { "" };
        let files = GRAPHS.map(|n| model_dir.join(format!("{n}{sfx}.onnx")));
        let mut last_err = None;
        for &device in candidates(opts.provider) {
            let built = (|| {
                Ok::<_, Error>((
                    session(&env, &files[0], device, opts.threads)?,
                    session(&env, &files[1], device, opts.threads)?,
                    session(&env, &files[2], device, opts.threads)?,
                ))
            })();
            match built {
                Ok((te, fm, voc)) => {
                    return Ok(LuxEngine {
                        te,
                        fm,
                        voc,
                        cfg,
                        tokens,
                        prompt,
                        prompt_ids,
                        device,
                        seed: opts.seed,
                        lines: 0,
                        istft: Istft::new(),
                        stream: opts.stream,
                        stream_always: false,
                        frame_cost: None,
                    });
                }
                Err(e @ Error::Format(_)) => return Err(e),
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| Error::Runtime("no execution provider".into())))
    }

    pub fn device(&self) -> Device {
        self.device
    }

    pub fn prompt_frames(&self) -> usize {
        self.prompt.frames
    }

    /// Text to audio: phonemes from `phonemizer` (out of process), then [`LuxEngine::speak_phonemes`].
    pub fn say(&mut self, text: &str, phonemizer: &mut dyn Phonemizer) -> Result<Synthesis> {
        let phonemes = phonemizer.phonemize(text)?;
        self.speak_phonemes(&phonemes)
    }

    pub fn speak_phonemes(&mut self, phonemes: &str) -> Result<Synthesis> {
        let ids = self.tokens.ids(phonemes);
        let t0 = Instant::now();
        let trace = self.run(&ids, None)?;
        Ok(Synthesis {
            mel_frames: trace.features.len() / N_MELS,
            audio: trace.audio,
            elapsed: t0.elapsed(),
        })
    }

    /// The whole line with every intermediate; `noise` replaces the seeded draw when given.
    pub fn run(&mut self, ids: &[i64], noise: Option<&[f32]>) -> Result<Trace> {
        match noise {
            Some(v) => self.run_with(ids, &mut |n| {
                if v.len() == n {
                    Ok(v.to_vec())
                } else {
                    Err(Error::Format(format!("noise has {} values, want {n}", v.len())))
                }
            }),
            None => {
                let mut rng = TorchRng::new(self.line_seed());
                self.run_with(ids, &mut |n| Ok(rng.randn(n)))
            }
        }
    }

    /// The seed of a line: the configured one, or a new one each line.
    fn line_seed(&mut self) -> u64 {
        self.lines += 1;
        self.seed.unwrap_or_else(|| {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            nanos ^ self.lines.wrapping_mul(0x9e37_79b9_7f4a_7c15)
        })
    }

    /// One piece of text through the graphs, its noise from `draw(n)`; notes the cost per frame.
    fn run_with(&mut self, ids: &[i64], draw: &mut dyn FnMut(usize) -> Result<Vec<f32>>) -> Result<Trace> {
        let t0 = Instant::now();
        let p = self.prompt.frames;
        let outputs = self.te.run(ort::inputs![
            "tokens" => TensorRef::from_array_view(([1usize, ids.len()], ids))?,
            "prompt_tokens" => TensorRef::from_array_view(([1usize, self.prompt_ids.len()], &self.prompt_ids[..]))?,
            "prompt_features_len" => Tensor::from_array(((), vec![p as i64]))?,
            "speed" => scalar_f32(self.cfg.speed)?,
        ])?;
        let (shape, data) = output(&outputs, "text_condition")?;
        if shape.len() != 3 || shape[0] != 1 || shape[2] != N_MELS as i64 {
            return Err(Error::Runtime(format!("text_condition has shape {shape:?}")));
        }
        let total = shape[1] as usize;
        let text_condition = data.to_vec();
        drop(outputs);
        if total > self.cfg.max_frames {
            return Err(Error::Format(format!(
                "the line is too long ({total} frames, at most {})",
                self.cfg.max_frames
            )));
        }
        if total <= p + 1 {
            return Err(Error::Runtime(format!(
                "no frames for the line ({total} with a {p}-frame prompt)"
            )));
        }

        let n = total * N_MELS;
        let mut x = draw(n)?;

        let shape3 = [1usize, total, N_MELS];
        let speech = solver::speech_condition(&self.prompt.features, total, N_MELS);
        let ts = solver::time_steps(self.cfg.num_steps, self.cfg.t_shift);
        for s in 0..self.cfg.num_steps {
            let outputs = self.fm.run(ort::inputs![
                "t" => scalar_f32(ts[s])?,
                "x" => TensorRef::from_array_view((shape3, &x[..]))?,
                "text_condition" => TensorRef::from_array_view((shape3, &text_condition[..]))?,
                "speech_condition" => TensorRef::from_array_view((shape3, &speech[..]))?,
                "guidance_scale" => scalar_f32(self.cfg.guidance_scale)?,
            ])?;
            let (_, v) = output(&outputs, "v")?;
            if v.len() != n {
                return Err(Error::Runtime(format!("v has {} values, want {n}", v.len())));
            }
            solver::step(&mut x, v, ts[s], ts[s + 1], s + 1 == self.cfg.num_steps);
        }
        let features = &x[p * N_MELS..];
        let frames = total - p;

        let outputs = self.voc.run(ort::inputs![
            "features" => TensorRef::from_array_view(([1usize, frames, N_MELS], features))?,
        ])?;
        let (_, re) = output(&outputs, "spec_re")?;
        let (_, im) = output(&outputs, "spec_im")?;
        if re.len() != N_BINS * frames || im.len() != N_BINS * frames {
            return Err(Error::Runtime("the vocoder's spectrum has the wrong size".into()));
        }
        let samples = self.istft.run(re, im, frames);
        drop(outputs);
        let gain = if self.prompt.rms < self.cfg.target_rms {
            self.prompt.rms / self.cfg.target_rms
        } else {
            1.0
        };
        let audio = samples.iter().map(|&s| s.clamp(-1.0, 1.0) * gain).collect();
        let cost = t0.elapsed().as_secs_f64() / total as f64;
        self.frame_cost = Some(self.frame_cost.map_or(cost, |c| 0.7 * c + 0.3 * cost));
        Ok(Trace {
            text_condition,
            features: features.to_vec(),
            audio,
        })
    }

    /// Mel frames the model makes for `n_tokens` (ZipVoice's duration rule: the prompt's frames per token).
    fn line_frames(&self, n_tokens: usize) -> usize {
        let per_token = self.prompt.frames as f64 / self.prompt_ids.len().max(1) as f64;
        (per_token * n_tokens as f64 / self.cfg.speed as f64).ceil() as usize
    }

    /// Split at the first clause whatever the pacing says (for measuring).
    pub fn force_streaming(&mut self, on: bool) {
        self.stream_always = on;
    }

    /// The token ids to make, in order: the whole line, or (clause streaming) its first clause and then the
    /// rest, split at the earliest clause whose rest will be ready before the head (plus `banked_s` of audio
    /// already queued) has played at `playback` times real time, by the cost measured so far. The rest's
    /// length is estimated from the whole line's tokens. `LuxTTSBackend.plan_pieces`.
    fn plan_pieces(
        &self,
        text: &str,
        phonemizer: &mut dyn Phonemizer,
        playback: f32,
        banked_s: f32,
    ) -> Result<Vec<Vec<i64>>> {
        let whole = self.tokens.ids(&phonemizer.phonemize(text)?);
        if !self.stream || (self.frame_cost.is_none() && !self.stream_always) {
            return Ok(vec![whole]);
        }
        for i in clauses::clause_splits(text, clauses::MIN_CHARS) {
            let (head, rest) = clauses::split_at(text, i);
            let head_ids = self.tokens.ids(&phonemizer.phonemize(head)?);
            let head_s = (self.line_frames(head_ids.len()) * dsp::HOP) as f64
                / dsp::SAMPLE_RATE as f64
                / f64::from(playback.max(1e-3));
            let rest_tokens = whole.len().saturating_sub(head_ids.len()).max(1);
            let rest_s = self.frame_cost.unwrap_or(0.0)
                * (self.prompt.frames + self.line_frames(rest_tokens)) as f64
                * STREAM_MARGIN;
            if self.stream_always || rest_s <= head_s + f64::from(banked_s) + STREAM_SLACK_S {
                let rest_ids = self.tokens.ids(&phonemizer.phonemize(rest)?);
                return Ok(vec![head_ids, rest_ids]);
            }
        }
        Ok(vec![whole])
    }

    /// Text to audio as the Python worker's `LuxTTSBackend.say` makes it: whole, or (clause streaming) its
    /// first clause sent as soon as it is made and then the rest, when the measured speed says the rest is
    /// ready before the first clause has played. `emit` gets each piece in order; the noise continues from
    /// one piece to the next as PyTorch's does, so the takes match the Python worker's.
    pub fn say_streaming(
        &mut self,
        text: &str,
        phonemizer: &mut dyn Phonemizer,
        playback: f32,
        banked_s: f32,
        emit: &mut dyn FnMut(&[f32]),
    ) -> Result<Streamed> {
        let t0 = Instant::now();
        let pieces = self.plan_pieces(text, phonemizer, playback, banked_s)?;
        let mut rng = TorchRng::new(self.line_seed());
        let (mut first_audio, mut samples) = (None, 0);
        for (index, ids) in pieces.iter().enumerate() {
            let trace = self.run_with(ids, &mut |n| Ok(rng.randn(n)))?;
            let audio = match (pieces.len(), index) {
                (1, _) => trace.audio,
                (_, 0) => dsp::join_head(&trace.audio),
                _ => dsp::join_rest(&trace.audio),
            };
            first_audio.get_or_insert_with(|| t0.elapsed());
            emit(&audio);
            samples += audio.len();
        }
        Ok(Streamed {
            samples,
            first_audio: first_audio.unwrap_or_default(),
            elapsed: t0.elapsed(),
            clauses: pieces.len(),
        })
    }

    /// Two short lines, as `LuxTTSBackend.warm_up`, so the first real line does not pay for allocation.
    pub fn warm_up(&mut self) -> Result<()> {
        for ph in ["wˈɔːɹmɪŋ ˈʌp.", "həlˈoʊ ðˈɛɹ, hˌaʊ dˈʌz ðɪs sˈaʊnd?"] {
            self.speak_phonemes(ph)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn providers_parse_and_fall_back_to_the_cpu() {
        assert_eq!("DirectML".parse::<Provider>().unwrap(), Provider::DirectMl);
        assert_eq!("gpu".parse::<Provider>().unwrap(), Provider::Cuda);
        assert!("tpu".parse::<Provider>().is_err());
        assert_eq!(candidates(Provider::Auto).last(), Some(&Device::Cpu));
        assert_eq!(candidates(Provider::Cpu), &[Device::Cpu]);
    }

    #[test]
    fn missing_model_folder_is_a_clear_error() {
        let e = LuxEngine::load(
            Path::new("/nonexistent"),
            Path::new("/nonexistent.wav"),
            "həlˈoʊ",
            &EngineOptions::default(),
        );
        assert!(matches!(e, Err(Error::Io(..))), "{:?}", e.err());
    }
}

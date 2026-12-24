//! The live readout (owner, 2026-12-11): CPU use, GPU use and dedicated GPU memory, and the model the
//! server has loaded. A compact strip on every tab, the detail on the Models tab.
//!
//! Read natively, with no helper process: CPU from `GetSystemTimes` deltas, the GPU from the Windows GPU
//! performance counters through PDH (any vendor, the numbers Task Manager shows), the adapter's name and
//! its dedicated memory from DXGI, and the model from `/health` through `server_api`. The Windows calls
//! are in `win::sysstats`; this file is the maths, tested on Linux with recorded counter samples.
//!
//! GPU use, the way Task Manager counts it: `\GPU Engine(*)\Utilization Percentage` has one instance per
//! process and engine (`pid_1234_luid_0x00000000_0x0000D1A5_phys_0_eng_0_engtype_3D`). Each engine's use is
//! the sum over its processes; the adapter's is its busiest 3D or compute engine (adding engines together
//! would pass 100% on a GPU that draws and computes at once). Dedicated memory in use is
//! `\GPU Adapter Memory(*)\Dedicated Usage` (`luid_0x00000000_0x0000D1A5_phys_0`), summed over the
//! adapter's physical parts.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use crate::health::{DEFAULT_MODEL_NAME, Runs, VoiceCard, on_the_processor, runs, text, truthy, voice_card};

/// How often the page asks while the window can be seen.
pub const POLL_MS: u64 = 2000;

// ---- CPU ----------------------------------------------------------------------------------------------------

/// `GetSystemTimes` in 100 ns ticks since boot, summed over every logical processor. `kernel` includes
/// `idle`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CpuTimes {
    pub idle: u64,
    pub kernel: u64,
    pub user: u64,
}

/// The share of time the CPUs were busy between two readings, 0..=100. `None` when no time passed or the
/// counters went backwards.
pub fn cpu_percent(prev: CpuTimes, now: CpuTimes) -> Option<f64> {
    let idle = now.idle.checked_sub(prev.idle)?;
    let total = now
        .kernel
        .checked_sub(prev.kernel)?
        .checked_add(now.user.checked_sub(prev.user)?)?;
    if total == 0 || idle > total {
        return None;
    }
    Some((total - idle) as f64 * 100.0 / total as f64)
}

// ---- GPU counter names --------------------------------------------------------------------------------------

/// An adapter's locally unique id, as DXGI (`AdapterLuid`) and the counters' instance names write it
/// (`luid_0x<high>_0x<low>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct Luid {
    pub high: u32,
    pub low: u32,
}

/// One instance of `\GPU Engine(*)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineInstance<'a> {
    pub pid: Option<u32>,
    pub luid: Luid,
    pub phys: u32,
    pub eng: u32,
    pub engtype: &'a str,
}

/// Reads `0x0000D1A5` (or `D1A5`) as a number.
fn hex(s: &str) -> Option<u32> {
    let digits = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    if digits.is_empty() || digits.len() > 8 {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

/// The `luid_0x.._0x.._phys_N` part at the start of `rest`, and what follows it.
fn parse_luid_phys(rest: &str) -> Option<(Luid, u32, &str)> {
    let rest = rest.strip_prefix("luid_")?;
    let mut parts = rest.splitn(3, '_');
    let high = hex(parts.next()?)?;
    let low = hex(parts.next()?)?;
    let rest = parts.next()?.strip_prefix("phys_")?;
    let (phys, rest) = match rest.split_once('_') {
        Some((p, r)) => (p, r),
        None => (rest, ""),
    };
    Some((Luid { high, low }, phys.parse().ok()?, rest))
}

/// `pid_1234_luid_0x00000000_0x0000D1A5_phys_0_eng_3_engtype_VideoDecode` (the engine type may itself hold
/// `_`, as in `Compute_0`). Anything else is `None`.
pub fn parse_engine(name: &str) -> Option<EngineInstance<'_>> {
    let (pid, rest) = match name.strip_prefix("pid_") {
        Some(rest) => {
            let (pid, rest) = rest.split_once('_')?;
            (Some(pid.parse().ok()?), rest)
        }
        None => (None, name),
    };
    let (luid, phys, rest) = parse_luid_phys(rest)?;
    let rest = rest.strip_prefix("eng_")?;
    let (eng, rest) = rest.split_once('_')?;
    let engtype = rest.strip_prefix("engtype_")?;
    Some(EngineInstance {
        pid,
        luid,
        phys,
        eng: eng.parse().ok()?,
        engtype,
    })
}

/// `luid_0x00000000_0x0000D1A5_phys_0` (an instance of `\GPU Adapter Memory(*)`).
pub fn parse_adapter(name: &str) -> Option<(Luid, u32)> {
    match parse_luid_phys(name)? {
        (luid, phys, "") => Some((luid, phys)),
        _ => None,
    }
}

/// The engines that count as the GPU being busy: 3D (games, the app's own stage) and compute (CUDA and
/// DirectML, where the voice model runs). Copy, video and display engines do not.
pub fn busy_engine(engtype: &str) -> bool {
    let t = engtype.to_ascii_lowercase();
    t == "3d" || t == "cuda" || t.starts_with("compute") || t.starts_with("graphics")
}

// ---- GPU reading ----------------------------------------------------------------------------------------------

/// An adapter as DXGI lists it (software adapters left out).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterInfo {
    pub luid: Luid,
    pub name: String,
    pub dedicated_bytes: u64,
}

/// One GPU's numbers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GpuReading {
    pub name: String,
    /// Its busiest 3D or compute engine, 0..=100. `None` on the first reading (the counter is a rate).
    pub busy_pct: Option<f64>,
    pub used_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

/// The GPU to show and its numbers, from one collection of the two counters (`(instance name, value)`
/// pairs) and the adapters DXGI lists. The one shown is the adapter with the most dedicated memory (the
/// card the voice runs on, not the CPU's integrated graphics) among those the counters report; with none,
/// the adapter the counters report using the most.
/// `None` when there is no GPU to read.
pub fn gpu_reading(
    engines: &[(String, f64)],
    memory: &[(String, f64)],
    adapters: &[AdapterInfo],
) -> Option<GpuReading> {
    let mut used: BTreeMap<Luid, f64> = BTreeMap::new();
    for (name, value) in memory {
        if let Some((luid, _)) = parse_adapter(name)
            && value.is_finite()
            && *value >= 0.0
        {
            *used.entry(luid).or_default() += value;
        }
    }
    let mut busy: BTreeMap<(Luid, u32, u32), f64> = BTreeMap::new();
    for (name, value) in engines {
        if let Some(e) = parse_engine(name)
            && busy_engine(e.engtype)
            && value.is_finite()
            && *value >= 0.0
        {
            *busy.entry((e.luid, e.phys, e.eng)).or_default() += value;
        }
    }

    // The card with the most dedicated memory that the counters know; else whatever adapter the counters
    // report using the most (a PC whose DXGI list and counters disagree, or a virtual machine's display).
    let counted = |l: &Luid| used.contains_key(l) || busy.keys().any(|(b, _, _)| b == l);
    let (luid, name, total) = match adapters
        .iter()
        .filter(|a| counted(&a.luid))
        .max_by_key(|a| a.dedicated_bytes)
    {
        Some(a) => (
            a.luid,
            a.name.trim().to_string(),
            (a.dedicated_bytes > 0).then_some(a.dedicated_bytes),
        ),
        None => {
            let luid = match used.iter().max_by(|a, b| a.1.total_cmp(b.1)) {
                Some((l, _)) => *l,
                None => busy.keys().next()?.0,
            };
            let named = adapters.iter().find(|a| a.luid == luid);
            (
                luid,
                named.map_or_else(|| "GPU".to_string(), |a| a.name.trim().to_string()),
                None,
            )
        }
    };
    let busy_pct = busy
        .iter()
        .filter(|((l, _, _), _)| *l == luid)
        .map(|(_, v)| *v)
        .max_by(f64::total_cmp)
        .map(|v| v.clamp(0.0, 100.0));
    let used_bytes = used.get(&luid).map(|v| *v as u64);
    Some(GpuReading {
        name,
        busy_pct,
        used_bytes,
        total_bytes: total,
    })
}

/// A GPU's name, short enough for the strip: the vendor's brand words go ("NVIDIA GeForce RTX 3070 Ti" is
/// "RTX 3070 Ti", "AMD Radeon RX 7800 XT" is "RX 7800 XT").
pub fn short_gpu_name(name: &str) -> String {
    let mut n = name.trim();
    for prefix in [
        "NVIDIA GeForce ",
        "NVIDIA ",
        "AMD Radeon(TM) ",
        "AMD Radeon ",
        "Intel(R) ",
        "Intel ",
    ] {
        if n.len() > prefix.len() && n.get(..prefix.len()).is_some_and(|h| h.eq_ignore_ascii_case(prefix)) {
            n = &n[prefix.len()..];
            break;
        }
    }
    n.replace("(TM)", "")
        .replace("(R)", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

// ---- The loaded model -----------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelState {
    /// Loaded in VRAM and speaking.
    Loaded,
    /// On its way into VRAM.
    Loading,
    /// Nothing loaded: Free VRAM, an idle unload, or a model that failed to load (Piper speaks).
    None,
    /// No server.
    Offline,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LoadedModel {
    pub state: ModelState,
    /// The model the server is set to (also while it is not loaded).
    pub name: String,
    /// What the strip says: the model's name, "loading" (the name is in `detail`: the strip has room for one of
    /// them, and the state word matters more), "none" or "offline".
    pub text: String,
    /// The Models tab's longer line, after `text`.
    pub detail: String,
    /// It is loaded and runs on the processor: then no graphics card is named beside it.
    pub on_processor: bool,
}

/// The model `/health` says is loaded (`None`: nothing answered).
pub fn loaded_model(health: Option<&Value>) -> LoadedModel {
    let Some(h) = health.filter(|h| h.is_object()) else {
        return LoadedModel {
            state: ModelState::Offline,
            name: String::new(),
            text: "offline".into(),
            detail: "The TTS server is not running.".into(),
            on_processor: false,
        };
    };
    let name = match h.get("model_name").filter(|v| truthy(v)) {
        Some(n) => text(Some(n)),
        None => DEFAULT_MODEL_NAME.into(),
    };
    let on = runs(health);
    match text(h.get("state")).to_ascii_lowercase().as_str() {
        "ready" => LoadedModel {
            state: ModelState::Loaded,
            text: name.clone(),
            detail: match on {
                Runs::Card => "Loaded in VRAM.".into(),
                Runs::Processor => on_the_processor(health),
                Runs::Unknown => "Loaded.".into(),
            },
            on_processor: on == Runs::Processor,
            name,
        },
        "loading" => LoadedModel {
            state: ModelState::Loading,
            text: "loading".into(),
            detail: format!(
                "Loading {name}{}. Piper speaks until it is ready.",
                if on == Runs::Card { " into VRAM" } else { "" }
            ),
            name,
            on_processor: false,
        },
        "idle" => LoadedModel {
            state: ModelState::None,
            text: "none".into(),
            detail: format!(
                "{}The next line loads {name} again.",
                if on == Runs::Card { "VRAM is free. " } else { "" }
            ),
            name,
            on_processor: false,
        },
        _ => LoadedModel {
            state: ModelState::None,
            text: "none".into(),
            detail: format!("{name} is not loaded. Piper speaks."),
            name,
            on_processor: false,
        },
    }
}

// ---- What the page shows ----------------------------------------------------------------------------------------

/// One reading for the strip and the Models tab: each number as a percentage (for a meter) and as words.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SystemStats {
    pub cpu_pct: Option<f64>,
    /// "12%", or "--" before the second reading.
    pub cpu_text: String,
    /// `None`: no GPU counters on this PC.
    pub gpu: Option<GpuStats>,
    /// Why the GPU part is missing or its use unknown (the Models tab shows it), when it is.
    pub gpu_error: Option<String>,
    pub model: LoadedModel,
    /// Kafka's card on the Health tab.
    pub voice: VoiceCard,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GpuStats {
    pub name: String,
    pub short_name: String,
    pub busy_pct: Option<f64>,
    /// "34%", or "--".
    pub busy_text: String,
    /// Dedicated memory in use as a share of the card's, when both are known.
    pub vram_pct: Option<f64>,
    /// "3.1 / 8.0 GB", "3.1 GB", or "".
    pub vram_text: String,
    /// "3.1 GB" (the strip's short form), or "".
    pub vram_used_text: String,
}

/// A whole percentage, or "--".
pub fn pct_text(pct: Option<f64>) -> String {
    match pct {
        Some(p) => format!("{}%", p.clamp(0.0, 100.0).round() as u32),
        None => "--".into(),
    }
}

/// Bytes as GB with one decimal (1024^3, as Task Manager counts).
pub fn gb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

pub fn system_stats(cpu_pct: Option<f64>, gpu: Option<&GpuReading>, health: Option<&Value>) -> SystemStats {
    let voice = voice_card(health, gpu.map(|g| g.name.as_str()));
    let gpu = gpu.map(|g| {
        let vram_text = match (g.used_bytes, g.total_bytes) {
            (Some(u), Some(t)) => format!("{} / {} GB", gb(u), gb(t)),
            (Some(u), None) => format!("{} GB", gb(u)),
            _ => String::new(),
        };
        // By name it would read as the card she runs on.
        let name = if runs(health) == Runs::Processor {
            "Graphics card"
        } else {
            &g.name
        };
        GpuStats {
            short_name: short_gpu_name(name),
            name: name.into(),
            busy_pct: g.busy_pct,
            busy_text: pct_text(g.busy_pct),
            vram_pct: match (g.used_bytes, g.total_bytes) {
                (Some(u), Some(t)) if t > 0 => Some((u as f64 * 100.0 / t as f64).clamp(0.0, 100.0)),
                _ => None,
            },
            vram_text,
            vram_used_text: g.used_bytes.map(|u| format!("{} GB", gb(u))).unwrap_or_default(),
        }
    });
    SystemStats {
        cpu_pct,
        cpu_text: pct_text(cpu_pct),
        gpu,
        gpu_error: None,
        model: loaded_model(health),
        voice,
    }
}

// ---- The sampler ----------------------------------------------------------------------------------------------

/// Keeps what a reading needs from the one before it: the CPU times and, on Windows, the open PDH query.
/// [`Monitor::pause`] closes the query while the window cannot be seen; the next reading opens it again.
#[derive(Default)]
pub struct Monitor {
    prev_cpu: Option<CpuTimes>,
    #[cfg(windows)]
    gpu: Option<crate::win::sysstats::GpuQuery>,
    #[cfg(windows)]
    last_gpu: Option<GpuReading>,
    /// Why the GPU could not be read (opening the counters is not tried again until the next pause).
    gpu_error: Option<String>,
}

impl Monitor {
    /// Why the GPU part is missing or stale, for the Models tab and the log (`None`: it reads fine).
    pub fn gpu_error(&self) -> Option<&str> {
        self.gpu_error.as_deref()
    }

    /// CPU use since the last reading, and the GPU's numbers.
    pub fn sample(&mut self) -> (Option<f64>, Option<GpuReading>) {
        (self.sample_cpu(), self.sample_gpu())
    }

    /// Closes the GPU query and forgets the CPU times (nothing is read while the window is hidden).
    pub fn pause(&mut self) {
        self.prev_cpu = None;
        self.gpu_error = None;
        #[cfg(windows)]
        {
            self.gpu = None;
            self.last_gpu = None;
        }
    }

    #[cfg(windows)]
    fn sample_cpu(&mut self) -> Option<f64> {
        let now = crate::win::sysstats::cpu_times().ok()?;
        let pct = self.prev_cpu.and_then(|prev| cpu_percent(prev, now));
        self.prev_cpu = Some(now);
        pct
    }

    #[cfg(windows)]
    fn sample_gpu(&mut self) -> Option<GpuReading> {
        let fresh = self.gpu.is_none() && self.gpu_error.is_none();
        if fresh {
            match crate::win::sysstats::GpuQuery::open() {
                Ok(q) => self.gpu = Some(q),
                Err(e) => self.gpu_error = Some(format!("the GPU counters could not be opened: {e}")),
            }
        }
        let q = self.gpu.as_mut()?;
        // The query was just opened: its one collection has the memory but no use yet (a rate needs two).
        let read = if fresh { q.read() } else { q.sample() };
        match read {
            Ok(Some(mut r)) => {
                if fresh {
                    r.busy_pct = None;
                }
                self.last_gpu = Some(r.clone());
                if self
                    .gpu_error
                    .as_deref()
                    .is_some_and(|e| e.starts_with("a GPU reading failed"))
                {
                    self.gpu_error = None;
                }
                Some(r)
            }
            Ok(None) => None,
            // One failed collection keeps the last numbers, its use unknown, so the strip does not flicker.
            Err(e) => {
                self.gpu_error = Some(format!("a GPU reading failed: {e}"));
                self.last_gpu.clone().map(|r| GpuReading { busy_pct: None, ..r })
            }
        }
    }

    #[cfg(not(windows))]
    fn sample_cpu(&mut self) -> Option<f64> {
        let _ = self.prev_cpu;
        None
    }

    #[cfg(not(windows))]
    fn sample_gpu(&mut self) -> Option<GpuReading> {
        None
    }
}

#[cfg(test)]
mod tests;

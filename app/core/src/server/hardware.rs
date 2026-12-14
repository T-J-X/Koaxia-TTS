//! The PC's hardware for `/hardware`, `/models` and `/hf/search`: a port of `server/kafkatts/hardware.py`, with
//! the same keys in the same order. GPU from `nvidia-smi`, then (Windows) WMI through PowerShell, then
//! "None / Unknown"; the CPU's name from the registry (Windows) or `/proc/cpuinfo`; RAM from
//! `GlobalMemoryStatusEx` or `/proc/meminfo`; free disk space where the models go.
//!
//! The parsing is in pure functions (`parse_*`), tested on any system; the calls that read the PC are thin.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::hooks;
use super::models::resolve_lenient;
use super::pyjson::{Json, py_round};

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// Where downloaded models go when the supervisor names no folder: `%LOCALAPPDATA%\KafkaTTS\models`, or
/// `~/.local/state/KafkaTTS/models` elsewhere.
pub fn default_models_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("~"));
            home.join(".local").join("state")
        });
    base.join("KafkaTTS").join("models")
}

/// `{"gpu": ..., "cpu": ..., "ram": ..., "disk_free_gb": ...}`, as `detect_hardware` returns it.
pub fn detect_hardware(models_dir: Option<&Path>) -> Json {
    if let Some(raw) = hooks::test_env("KAFKA_TTS_TEST_HARDWARE")
        && let Ok(hw @ Json::Object(_)) = Json::parse(&raw)
    {
        return hw;
    }
    Json::obj()
        .with("gpu", detect_gpu())
        .with("cpu", detect_cpu())
        .with("ram", detect_ram())
        .with("disk_free_gb", detect_disk_free_gb(models_dir))
}

// ---------------------------------------------------------------------------------------------------------
// GPU

/// `_parse_mib_to_gb`: a MiB figure from `nvidia-smi` in GB, rounded to 2 places (`[N/A]` and junk are 0.0).
pub fn parse_mib_to_gb(raw: &str) -> f64 {
    let text = raw.trim();
    if text.is_empty() || text.to_lowercase().contains("n/a") {
        return 0.0;
    }
    match text.replace('_', "").parse::<f64>() {
        Ok(v) if v.is_finite() => py_round(v.max(0.0) / 1024.0, 2),
        _ => 0.0,
    }
}

/// The first of the largest by `key` (Python's `max` keeps the first of equals).
fn first_max(items: Vec<Json>, key: &str) -> Option<Json> {
    let mut best: Option<(f64, Json)> = None;
    for item in items {
        let v = item.get(key).and_then(Json::py_float).unwrap_or(0.0);
        if best.as_ref().is_none_or(|(b, _)| v > *b) {
            best = Some((v, item));
        }
    }
    best.map(|(_, item)| item)
}

/// The primary GPU from `nvidia-smi --query-gpu=name,memory.total,memory.free,driver_version
/// --format=csv,noheader,nounits` output: the one with the most memory, with `count` of all.
pub fn parse_nvidia_smi(stdout: &str) -> Option<Json> {
    let mut gpus = Vec::new();
    for line in stdout.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split(',').map(str::trim).collect();
        if parts.len() < 4 {
            continue;
        }
        let name = if parts[0].is_empty() {
            "NVIDIA GPU"
        } else {
            parts[0]
        };
        gpus.push(
            Json::obj()
                .with("name", name)
                .with("vram_total_gb", parse_mib_to_gb(parts[1]))
                .with("vram_free_gb", parse_mib_to_gb(parts[2]))
                .with("cuda_available", true)
                .with("driver", parts[3]),
        );
    }
    let count = gpus.len();
    let mut primary = first_max(gpus, "vram_total_gb")?;
    primary.set("count", Json::from(count));
    Some(primary)
}

/// The primary GPU from `Get-CimInstance Win32_VideoController | Select-Object Name,AdapterRAM,DriverVersion |
/// ConvertTo-Json -Compress` output: a real adapter before "Basic Display" or "virtual" ones.
pub fn parse_wmi_gpus(stdout: &str) -> Option<Json> {
    let raw = Json::parse(stdout.trim()).ok()?;
    let items: Vec<Json> = match raw {
        Json::Array(items) => items,
        obj @ Json::Object(_) => vec![obj],
        _ => Vec::new(),
    };
    let mut gpus = Vec::new();
    for item in &items {
        if !matches!(item, Json::Object(_)) {
            continue;
        }
        let name = py_str_or_empty(item.get("Name")).trim().to_string();
        if name.is_empty() {
            continue;
        }
        let ram_bytes = item
            .get("AdapterRAM")
            .filter(|v| v.truthy())
            .map_or(Some(0), Json::py_int)
            .unwrap_or(0);
        gpus.push(
            Json::obj()
                .with("name", name)
                .with("vram_total_gb", py_round(ram_bytes.max(0) as f64 / GIB, 2))
                .with("vram_free_gb", 0.0)
                .with("cuda_available", false)
                .with("driver", py_str_or_empty(item.get("DriverVersion")).trim()),
        );
    }
    let count = gpus.len();
    let real: Vec<Json> = gpus
        .iter()
        .filter(|g| {
            let name = g
                .get("name")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_lowercase();
            !name.contains("basic display") && !name.contains("virtual")
        })
        .cloned()
        .collect();
    let pool = if real.is_empty() { gpus } else { real };
    let mut primary = first_max(pool, "vram_total_gb")?;
    primary.set("count", Json::from(count));
    Some(primary)
}

/// `str(v or "")`.
fn py_str_or_empty(v: Option<&Json>) -> String {
    v.filter(|v| v.truthy())
        .map(Json::py_str)
        .unwrap_or_default()
}

/// The GPU with no GPU found.
pub fn unknown_gpu() -> Json {
    Json::obj()
        .with("name", "None / Unknown")
        .with("vram_total_gb", 0.0)
        .with("vram_free_gb", 0.0)
        .with("cuda_available", false)
        .with("driver", "")
        .with("count", 0)
}

/// Runs a program (no window on Windows) and returns its standard output when it exits with 0 within
/// `timeout`, as `subprocess.run(..., capture_output=True, timeout=5)` does.
fn run_quiet(program: &str, args: &[&str], timeout: Duration) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(crate::win::CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let bytes = reader.join().ok()?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (status.success() && !text.trim().is_empty()).then_some(text)
}

fn detect_gpu_nvidia_smi() -> Option<Json> {
    let out = run_quiet(
        "nvidia-smi",
        &[
            "--query-gpu=name,memory.total,memory.free,driver_version",
            "--format=csv,noheader,nounits",
        ],
        Duration::from_secs(5),
    )?;
    parse_nvidia_smi(&out)
}

#[cfg(windows)]
fn detect_gpu_wmi() -> Option<Json> {
    let cmd = "Get-CimInstance Win32_VideoController | \
               Select-Object Name,AdapterRAM,DriverVersion | ConvertTo-Json -Compress";
    let out = run_quiet(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-Command", cmd],
        Duration::from_secs(5),
    )?;
    parse_wmi_gpus(&out)
}

#[cfg(not(windows))]
fn detect_gpu_wmi() -> Option<Json> {
    None
}

/// The primary GPU: `nvidia-smi`, else WMI (Windows), else "None / Unknown".
pub fn detect_gpu() -> Json {
    detect_gpu_nvidia_smi()
        .or_else(detect_gpu_wmi)
        .unwrap_or_else(unknown_gpu)
}

// ---------------------------------------------------------------------------------------------------------
// CPU

/// `_cpu_name_from_proc_cpuinfo`: the first "model name", "Hardware" or (non-numeric) "Processor" value.
pub fn parse_cpuinfo_name(text: &str) -> String {
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim().to_lowercase();
        let value = value.trim();
        if matches!(key.as_str(), "model name" | "hardware" | "processor") && !value.is_empty() {
            if key == "processor" && value.chars().all(|c| c.is_ascii_digit()) {
                continue; // "processor : 0" is an index, not a name
            }
            return value.to_string();
        }
    }
    String::new()
}

/// The logical CPUs in `/proc/cpuinfo` (its "processor" entries).
pub fn parse_cpuinfo_logical(text: &str) -> usize {
    text.lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(k, v)| {
            k.trim().eq_ignore_ascii_case("processor")
                && !v.trim().is_empty()
                && v.trim().chars().all(|c| c.is_ascii_digit())
        })
        .count()
}

/// The physical cores in `/proc/cpuinfo`: unique ("physical id", "core id") pairs, `None` without them.
pub fn parse_cpuinfo_physical(text: &str) -> Option<usize> {
    let mut pairs = std::collections::BTreeSet::new();
    let (mut physical, mut core): (Option<String>, Option<String>) = (None, None);
    let mut flush = |physical: &mut Option<String>, core: &mut Option<String>| {
        if let Some(c) = core.take() {
            pairs.insert((physical.take().unwrap_or_default(), c));
        }
        *physical = None;
    };
    for line in text.lines() {
        if line.trim().is_empty() {
            flush(&mut physical, &mut core);
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            match k.trim() {
                "physical id" => physical = Some(v.trim().to_string()),
                "core id" => core = Some(v.trim().to_string()),
                _ => {}
            }
        }
    }
    flush(&mut physical, &mut core);
    (!pairs.is_empty()).then_some(pairs.len())
}

/// `platform.machine()`, for a CPU with no name.
fn machine() -> String {
    #[cfg(windows)]
    {
        for var in ["PROCESSOR_ARCHITEW6432", "PROCESSOR_ARCHITECTURE"] {
            if let Ok(v) = std::env::var(var)
                && !v.is_empty()
            {
                return v;
            }
        }
    }
    std::env::consts::ARCH.to_string()
}

fn collapse_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `{"name", "physical_cores", "logical_threads"}`.
pub fn detect_cpu() -> Json {
    let (name, logical, physical) = cpu_facts();
    let mut name = collapse_spaces(&name);
    if name.is_empty() {
        name = collapse_spaces(&machine());
        if name.is_empty() {
            name = "Unknown CPU".into();
        }
    }
    let logical = logical.max(1);
    Json::obj()
        .with("name", name)
        .with("physical_cores", physical.unwrap_or(logical))
        .with("logical_threads", logical)
}

fn parallelism() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}

#[cfg(windows)]
fn cpu_facts() -> (String, usize, Option<usize>) {
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    use windows_sys::Win32::System::Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount};

    let name = crate::win::settings::read_string(
        HKEY_LOCAL_MACHINE,
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    )
    .unwrap_or_default();
    // SAFETY: a plain query with no pointers.
    let logical = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) } as usize;
    let logical = if logical == 0 { parallelism() } else { logical };
    (name, logical, physical_cores_windows())
}

/// The processor cores (`RelationProcessorCore` records), or `None` when Windows does not say.
#[cfg(windows)]
fn physical_cores_windows() -> Option<usize> {
    use windows_sys::Win32::System::SystemInformation::{
        GetLogicalProcessorInformationEx, RelationProcessorCore,
        SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
    };

    let mut len: u32 = 0;
    // SAFETY: the first call only asks for the size; the second writes at most `len` bytes into a buffer of
    // that many, aligned for the records (u64 words).
    unsafe {
        GetLogicalProcessorInformationEx(RelationProcessorCore, std::ptr::null_mut(), &mut len);
        if len == 0 {
            return None;
        }
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        if GetLogicalProcessorInformationEx(
            RelationProcessorCore,
            buf.as_mut_ptr()
                .cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>(),
            &mut len,
        ) == 0
        {
            return None;
        }
        let bytes = buf.as_ptr().cast::<u8>();
        let (mut at, mut cores) = (0usize, 0usize);
        while at + 8 <= len as usize {
            let record = bytes
                .add(at)
                .cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>();
            let size = std::ptr::addr_of!((*record).Size).read_unaligned() as usize;
            if size == 0 {
                break;
            }
            if std::ptr::addr_of!((*record).Relationship).read_unaligned() == RelationProcessorCore
            {
                cores += 1;
            }
            at += size;
        }
        (cores > 0).then_some(cores)
    }
}

#[cfg(not(windows))]
fn cpu_facts() -> (String, usize, Option<usize>) {
    let text = std::fs::read("/proc/cpuinfo")
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let logical = match parse_cpuinfo_logical(&text) {
        0 => parallelism(),
        n => n,
    };
    (
        parse_cpuinfo_name(&text),
        logical,
        parse_cpuinfo_physical(&text),
    )
}

// ---------------------------------------------------------------------------------------------------------
// RAM

/// `(MemTotal, MemAvailable)` in bytes from `/proc/meminfo` (MemFree when there is no MemAvailable).
pub fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| {
        text.lines().find_map(|line| {
            let (k, v) = line.split_once(':')?;
            if k.trim() != name {
                return None;
            }
            let kb: u64 = v.split_whitespace().next()?.parse().ok()?;
            Some(kb * 1024)
        })
    };
    let total = field("MemTotal")?;
    let available = field("MemAvailable").or_else(|| field("MemFree"))?;
    Some((total, available))
}

fn ram_json(total: u64, available: u64) -> Json {
    Json::obj()
        .with("total_gb", py_round(total as f64 / GIB, 2))
        .with("available_gb", py_round(available as f64 / GIB, 2))
}

/// `{"total_gb", "available_gb"}` (both 0.0 when they cannot be read).
pub fn detect_ram() -> Json {
    let (total, available) = ram_bytes().unwrap_or((0, 0));
    ram_json(total, available)
}

#[cfg(windows)]
fn ram_bytes() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    // SAFETY: MEMORYSTATUSEX is plain data; the call fills it once dwLength is set.
    unsafe {
        let mut stat: MEMORYSTATUSEX = std::mem::zeroed();
        stat.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut stat) != 0).then_some((stat.ullTotalPhys, stat.ullAvailPhys))
    }
}

#[cfg(not(windows))]
fn ram_bytes() -> Option<(u64, u64)> {
    parse_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

// ---------------------------------------------------------------------------------------------------------
// Disk

/// The "Available" column of `df -Pk <dir>` output, in bytes.
pub fn parse_df_available(text: &str) -> Option<u64> {
    let line = text.lines().nth(1)?;
    let kb: u64 = line.split_whitespace().nth(3)?.parse().ok()?;
    Some(kb * 1024)
}

/// The free bytes on the disk that holds `path` (an existing path), as `shutil.disk_usage(path).free` gives
/// them. The `KAFKA_TTS_TEST_DISK_FREE` test hook stands in for the disk.
pub(crate) fn disk_free_bytes(path: &Path) -> std::io::Result<u64> {
    if let Some(raw) = hooks::test_env("KAFKA_TTS_TEST_DISK_FREE")
        && let Ok(free) = raw.trim().parse::<u64>()
    {
        return Ok(free);
    }
    disk_free_bytes_os(path)
}

#[cfg(windows)]
fn disk_free_bytes_os(path: &Path) -> std::io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let (mut to_caller, mut total, mut free) = (0u64, 0u64, 0u64);
    // SAFETY: `wide` is NUL-terminated and outlives the call, which writes the three numbers.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut to_caller, &mut total, &mut free) };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    // `shutil.disk_usage` on Windows reports the disk's total free bytes.
    Ok(free)
}

#[cfg(not(windows))]
fn disk_free_bytes_os(path: &Path) -> std::io::Result<u64> {
    let out = Command::new("df")
        .arg("-Pk")
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()?;
    if !out.status.success() {
        return Err(std::io::Error::other("df failed"));
    }
    parse_df_available(&String::from_utf8_lossy(&out.stdout))
        .ok_or_else(|| std::io::Error::other("df gave no free space"))
}

/// The nearest existing folder at or above `path` (Python's `while not probe.exists(): probe = probe.parent`).
pub(crate) fn existing_ancestor(path: &Path) -> PathBuf {
    let mut probe = path.to_path_buf();
    while !probe.exists() {
        match probe.parent() {
            Some(parent) if parent.as_os_str().is_empty() => return PathBuf::from("."),
            Some(parent) if parent != probe => probe = parent.to_path_buf(),
            _ => break,
        }
    }
    probe
}

/// Free GB (2 places) on the disk that holds `models_dir` (or [`default_models_dir`]), 0.0 when unknown.
pub fn detect_disk_free_gb(models_dir: Option<&Path>) -> f64 {
    let probe = models_dir.map_or_else(default_models_dir, Path::to_path_buf);
    let probe = existing_ancestor(&resolve_lenient(&probe));
    match disk_free_bytes(&probe) {
        Ok(free) => py_round(free as f64 / GIB, 2),
        Err(_) => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nvidia_smi_lines() {
        let gpu = parse_nvidia_smi("NVIDIA GeForce RTX 4080, 16384, 12288, 560.94\n").unwrap();
        assert_eq!(
            gpu.dumps(),
            r#"{"name": "NVIDIA GeForce RTX 4080", "vram_total_gb": 16.0, "vram_free_gb": 12.0, "cuda_available": true, "driver": "560.94", "count": 1}"#
        );

        // Two cards: the larger one, the first of equals; short lines and [N/A] figures.
        let out = "A, 8192, 100, 1\n\nshort, line\nB, 24576, [N/A], 2\nC, 24576, 1, 3\n";
        let gpu = parse_nvidia_smi(out).unwrap();
        assert_eq!(gpu.get("name").unwrap().as_str(), Some("B"));
        assert_eq!(gpu.get("vram_total_gb"), Some(&Json::Float(24.0)));
        assert_eq!(gpu.get("vram_free_gb"), Some(&Json::Float(0.0)));
        assert_eq!(gpu.get("count"), Some(&Json::Int(3)));

        let unnamed = parse_nvidia_smi(", 1000, 500, 5").unwrap();
        assert_eq!(unnamed.get("name").unwrap().as_str(), Some("NVIDIA GPU"));
        assert_eq!(unnamed.get("vram_total_gb"), Some(&Json::Float(0.98)));

        assert_eq!(parse_nvidia_smi(""), None);
        assert_eq!(parse_nvidia_smi("garbage"), None);
    }

    #[test]
    fn parses_mib() {
        assert_eq!(parse_mib_to_gb(" 16384 "), 16.0);
        assert_eq!(parse_mib_to_gb("[N/A]"), 0.0);
        assert_eq!(parse_mib_to_gb("x"), 0.0);
        assert_eq!(parse_mib_to_gb("-5"), 0.0);
        assert_eq!(parse_mib_to_gb("1536.5"), 1.5);
    }

    #[test]
    fn parses_wmi_adapters() {
        let one = r#"{"Name":"AMD Radeon RX 7900","AdapterRAM":4293918720,"DriverVersion":"31.0"}"#;
        let gpu = parse_wmi_gpus(one).unwrap();
        assert_eq!(
            gpu.dumps(),
            r#"{"name": "AMD Radeon RX 7900", "vram_total_gb": 4.0, "vram_free_gb": 0.0, "cuda_available": false, "driver": "31.0", "count": 1}"#
        );
        let many = r#"[{"Name":"Microsoft Basic Display Adapter","AdapterRAM":8589934592},
            {"Name":"Intel UHD","AdapterRAM":1073741824,"DriverVersion":null},{"Name":"","AdapterRAM":1}]"#;
        let gpu = parse_wmi_gpus(many).unwrap();
        assert_eq!(gpu.get("name").unwrap().as_str(), Some("Intel UHD"));
        assert_eq!(gpu.get("driver").unwrap().as_str(), Some(""));
        assert_eq!(gpu.get("count"), Some(&Json::Int(2)));
        assert_eq!(parse_wmi_gpus("not json"), None);
        assert_eq!(parse_wmi_gpus("[]"), None);
    }

    const CPUINFO: &str = "processor\t: 0\nphysical id\t: 0\ncore id\t\t: 0\nmodel name\t: AMD  Ryzen 7 5800X \n\n\
        processor\t: 1\nphysical id\t: 0\ncore id\t\t: 0\nmodel name\t: AMD  Ryzen 7 5800X \n\n\
        processor\t: 2\nphysical id\t: 0\ncore id\t\t: 1\n\nprocessor\t: 3\nphysical id\t: 1\ncore id\t\t: 0\n";

    #[test]
    fn parses_cpuinfo() {
        assert_eq!(parse_cpuinfo_name(CPUINFO), "AMD  Ryzen 7 5800X");
        assert_eq!(
            collapse_spaces(&parse_cpuinfo_name(CPUINFO)),
            "AMD Ryzen 7 5800X"
        );
        assert_eq!(parse_cpuinfo_logical(CPUINFO), 4);
        assert_eq!(parse_cpuinfo_physical(CPUINFO), Some(3));
        // ARM: "Processor" names the CPU, "Hardware" the board; no core ids.
        let arm = "Processor\t: ARMv7 Processor rev 4 (v7l)\nprocessor\t: 0\nHardware\t: BCM2835\n";
        assert_eq!(parse_cpuinfo_name(arm), "ARMv7 Processor rev 4 (v7l)");
        assert_eq!(parse_cpuinfo_physical(arm), None);
        assert_eq!(parse_cpuinfo_name("processor : 0\n"), "");
    }

    #[test]
    fn parses_meminfo_and_df() {
        let mem = "MemTotal:       32768000 kB\nMemFree:  100 kB\nMemAvailable:   16384000 kB\n";
        assert_eq!(
            parse_meminfo(mem),
            Some((32_768_000 * 1024, 16_384_000 * 1024))
        );
        assert_eq!(
            ram_json(32 << 30, 3 << 29).dumps(),
            r#"{"total_gb": 32.0, "available_gb": 1.5}"#
        );
        assert_eq!(
            parse_meminfo("MemTotal: 10 kB\nMemFree: 5 kB\n"),
            Some((10240, 5120))
        );
        assert_eq!(parse_meminfo(""), None);
        let df = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda1 100 40 60 40% /\n";
        assert_eq!(parse_df_available(df), Some(60 * 1024));
        assert_eq!(parse_df_available("header only\n"), None);
    }

    #[test]
    fn the_unknown_gpu_has_python_keys() {
        assert_eq!(
            unknown_gpu().dumps(),
            r#"{"name": "None / Unknown", "vram_total_gb": 0.0, "vram_free_gb": 0.0, "cuda_available": false, "driver": "", "count": 0}"#
        );
    }

    #[test]
    fn detects_this_pc() {
        let _env = hooks::env_lock();
        let dir = std::env::temp_dir()
            .join("kafka-hw-test-missing")
            .join("models");
        let hw = detect_hardware(Some(&dir));
        let keys: Vec<&str> = hw
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(keys, ["gpu", "cpu", "ram", "disk_free_gb"]);
        let cpu = hw.get("cpu").unwrap();
        let keys: Vec<&str> = cpu
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(keys, ["name", "physical_cores", "logical_threads"]);
        assert!(cpu.get("logical_threads").unwrap().py_int().unwrap() >= 1);
        assert!(!cpu.get("name").unwrap().as_str().unwrap().is_empty());
        let gpu_keys: Vec<String> = hw
            .get("gpu")
            .unwrap()
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.clone())
            .collect();
        assert_eq!(
            gpu_keys,
            [
                "name",
                "vram_total_gb",
                "vram_free_gb",
                "cuda_available",
                "driver",
                "count"
            ]
        );
        assert!(matches!(hw.get("disk_free_gb"), Some(Json::Float(_))));
        #[cfg(not(feature = "test-hooks"))]
        {
            assert!(
                hw.get("ram")
                    .unwrap()
                    .get("total_gb")
                    .unwrap()
                    .py_float()
                    .unwrap()
                    > 0.0
            );
            assert!(hw.get("disk_free_gb").unwrap().py_float().unwrap() > 0.0);
        }
    }

    #[test]
    fn walks_up_to_an_existing_folder() {
        let tmp = std::env::temp_dir();
        assert_eq!(
            existing_ancestor(&tmp.join("no-such-a").join("no-such-b")),
            tmp
        );
        assert_eq!(existing_ancestor(&tmp), tmp);
    }
}

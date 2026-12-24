//! The live readout's Windows calls: CPU times (`GetSystemTimes`), the GPU performance counters through
//! PDH, and the adapters' names and dedicated memory through DXGI. No helper process (no `nvidia-smi`), any
//! GPU vendor. The maths is in [`crate::sysstats`].

use std::io;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_NOT_FOUND, IDXGIFactory1,
};
use windows::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER,
    PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW,
};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::core::{HSTRING, PCWSTR};

use crate::sysstats::{AdapterInfo, CpuTimes, GpuReading, Luid, gpu_reading};

/// Every 3D, compute, copy and video engine of every process on every adapter.
pub const ENGINE_COUNTER: &str = r"\GPU Engine(*)\Utilization Percentage";
/// Each adapter's dedicated memory in use, in bytes.
pub const MEMORY_COUNTER: &str = r"\GPU Adapter Memory(*)\Dedicated Usage";

fn ticks(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

/// The CPUs' idle, kernel (idle included) and user time since boot.
pub fn cpu_times() -> io::Result<CpuTimes> {
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: three valid out-pointers to FILETIMEs on this stack.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.map_err(io::Error::other)?;
    Ok(CpuTimes {
        idle: ticks(idle),
        kernel: ticks(kernel),
        user: ticks(user),
    })
}

/// The hardware adapters DXGI lists (Microsoft's software renderer left out).
pub fn adapters() -> io::Result<Vec<AdapterInfo>> {
    // SAFETY: plain COM factory creation; DXGI needs no CoInitialize.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.map_err(io::Error::other)?;
    let mut out = Vec::new();
    for i in 0..32u32 {
        // SAFETY: `factory` is a live IDXGIFactory1; an index past the last adapter is DXGI_ERROR_NOT_FOUND.
        let adapter = match unsafe { factory.EnumAdapters1(i) } {
            Ok(a) => a,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(e) => return Err(io::Error::other(e)),
        };
        // SAFETY: `adapter` is a live IDXGIAdapter1.
        let desc = unsafe { adapter.GetDesc1() }.map_err(io::Error::other)?;
        if desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
            continue;
        }
        let len = desc
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.Description.len());
        out.push(AdapterInfo {
            luid: Luid {
                high: desc.AdapterLuid.HighPart as u32,
                low: desc.AdapterLuid.LowPart,
            },
            name: String::from_utf16_lossy(&desc.Description[..len]),
            dedicated_bytes: desc.DedicatedVideoMemory as u64,
        });
    }
    Ok(out)
}

fn pdh(status: u32, what: &str) -> io::Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!("{what}: PDH error 0x{status:08X}")))
    }
}

/// An open PDH query on the two GPU counters, and the adapter list it was opened with. Closed on drop.
pub struct GpuQuery {
    query: PDH_HQUERY,
    engines: PDH_HCOUNTER,
    memory: PDH_HCOUNTER,
    adapters: Vec<AdapterInfo>,
    adapters_reread: bool,
}

// SAFETY: a PDH query handle is not tied to the thread that opened it; the host keeps the query behind a
// Mutex, so one thread uses it at a time.
unsafe impl Send for GpuQuery {}

impl GpuQuery {
    /// Opens the query and takes its first collection (the utilisation is a rate: it has a value from the
    /// second collection on). Fails when this Windows has no GPU counters (before Windows 10 1709, or a
    /// display driver older than WDDM 2.0).
    pub fn open() -> io::Result<GpuQuery> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: a live out-pointer; no data source (real-time counters).
        pdh(unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) }, "PdhOpenQuery")?;
        // From here the query is closed on any early return.
        let mut q = GpuQuery {
            query,
            engines: PDH_HCOUNTER::default(),
            memory: PDH_HCOUNTER::default(),
            adapters: Vec::new(),
            adapters_reread: false,
        };
        // SAFETY: `q.query` is open; the paths are NUL-terminated HSTRINGs alive for the call.
        pdh(
            unsafe { PdhAddEnglishCounterW(q.query, &HSTRING::from(ENGINE_COUNTER), 0, &mut q.engines) },
            "GPU Engine",
        )?;
        // SAFETY: as above: `q.query` is open; the path is a NUL-terminated HSTRING alive for the call.
        pdh(
            unsafe { PdhAddEnglishCounterW(q.query, &HSTRING::from(MEMORY_COUNTER), 0, &mut q.memory) },
            "GPU Adapter Memory",
        )?;
        // SAFETY: `q.query` is open.
        pdh(unsafe { PdhCollectQueryData(q.query) }, "PdhCollectQueryData")?;
        q.adapters = adapters().unwrap_or_default();
        Ok(q)
    }

    /// Collects once and reads the GPU to show. `Ok(None)`: there is no GPU to read.
    pub fn sample(&mut self) -> io::Result<Option<GpuReading>> {
        // SAFETY: `self.query` is open until drop.
        pdh(unsafe { PdhCollectQueryData(self.query) }, "PdhCollectQueryData")?;
        let reading = self.read()?;
        // A driver reset or update gives the adapter a new LUID: read the adapters again, once per query.
        if reading.as_ref().is_some_and(|r| r.used_bytes.is_none()) && !self.adapters_reread {
            self.adapters_reread = true;
            self.adapters = adapters().unwrap_or_default();
            return self.read();
        }
        Ok(reading)
    }

    /// The GPU from the last collection, without collecting again (the one [`GpuQuery::open`] took: its
    /// memory is there, its use is not, as that is a rate between two collections).
    pub fn read(&self) -> io::Result<Option<GpuReading>> {
        let engines = read_array(self.engines).unwrap_or_default();
        let memory = read_array(self.memory)?;
        Ok(gpu_reading(&engines, &memory, &self.adapters))
    }

    /// How many engine and memory instances the last collection had (for the cost test).
    pub fn instances(&self) -> (usize, usize) {
        (
            read_array(self.engines).map_or(0, |v| v.len()),
            read_array(self.memory).map_or(0, |v| v.len()),
        )
    }
}

impl Drop for GpuQuery {
    fn drop(&mut self) {
        // SAFETY: the query is open and closed exactly once, here (it closes its counters too).
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

/// Every instance of a wildcard counter with a valid value, as `(instance name, value)`. Instances that
/// appeared since the last collection have no rate yet and are left out.
fn read_array(counter: PDH_HCOUNTER) -> io::Result<Vec<(String, f64)>> {
    let item = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
    // The list can grow between asking its size and reading it (a process starts): ask again.
    for _ in 0..4 {
        let (mut bytes, mut count) = (0u32, 0u32);
        // SAFETY: asking for the size only: no buffer is written.
        let status = unsafe { PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None) };
        if status == 0 {
            return Ok(Vec::new());
        }
        if status != PDH_MORE_DATA {
            return Err(io::Error::other(format!(
                "PdhGetFormattedCounterArray: PDH error 0x{status:08X}"
            )));
        }
        // Items first, then their names, in one buffer of `bytes` bytes, aligned for the items.
        let mut buf: Vec<PDH_FMT_COUNTERVALUE_ITEM_W> = Vec::with_capacity((bytes as usize).div_ceil(item) + 1);
        let mut size = (buf.capacity() * item) as u32;
        // SAFETY: `buf` has room for `size` bytes, aligned for PDH_FMT_COUNTERVALUE_ITEM_W.
        let status = unsafe {
            PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(buf.as_mut_ptr()))
        };
        if status == PDH_MORE_DATA {
            continue;
        }
        pdh(status, "PdhGetFormattedCounterArray")?;
        let count = (count as usize).min(buf.capacity());
        // SAFETY: PDH wrote `count` items at the start of the buffer.
        unsafe { buf.set_len(count) };
        let mut out = Vec::with_capacity(count);
        for it in &buf {
            let status = it.FmtValue.CStatus;
            if status != PDH_CSTATUS_VALID_DATA && status != PDH_CSTATUS_NEW_DATA {
                continue;
            }
            // SAFETY: each name is a NUL-terminated string inside `buf`, which outlives this loop.
            let Ok(name) = (unsafe { it.szName.to_string() }) else {
                continue;
            };
            // SAFETY: PDH_FMT_DOUBLE fills the union's double.
            let value = unsafe { it.FmtValue.Anonymous.doubleValue };
            out.push((name, value));
        }
        return Ok(out);
    }
    Err(io::Error::other("PdhGetFormattedCounterArray: the list kept growing"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    /// The processor time this process has used so far: every thread, also those that have ended.
    pub(crate) fn process_cpu() -> Duration {
        let (mut c, mut e, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: the current process's pseudo-handle and four live out-pointers.
        unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) }.unwrap();
        Duration::from_nanos((ticks(k) + ticks(u)) * 100)
    }

    #[test]
    fn cpu_times_move_forward() {
        let a = cpu_times().unwrap();
        std::thread::sleep(Duration::from_millis(120));
        let b = cpu_times().unwrap();
        assert!(b.kernel >= a.kernel && b.user >= a.user && b.idle >= a.idle);
        let pct = crate::sysstats::cpu_percent(a, b).expect("time passed");
        assert!((0.0..=100.0).contains(&pct), "{pct}");
    }

    /// Reads the GPU counters as the app does and prints what a reading costs (wall and CPU time per poll),
    /// for the CI log. A runner may have no GPU counters at all: then it says so and passes.
    #[test]
    fn gpu_counters_read_and_their_cost() {
        let adapters = adapters().unwrap_or_default();
        println!("DXGI adapters: {adapters:?}");
        let opened = Instant::now();
        let cpu0 = process_cpu();
        let mut q = match GpuQuery::open() {
            Ok(q) => q,
            Err(e) => {
                println!("no GPU counters here: {e}");
                return;
            }
        };
        println!("open: {:?} wall, {:?} CPU", opened.elapsed(), process_cpu() - cpu0);
        for counter in [q.engines, q.memory] {
            let names: Vec<String> = read_array(counter)
                .unwrap_or_default()
                .into_iter()
                .take(4)
                .map(|(n, _)| n)
                .collect();
            println!("instances (first 4): {names:?}");
        }
        let mut worst = Duration::ZERO;
        let mut cpu_total = Duration::ZERO;
        let rounds = 5u32;
        for _ in 0..rounds {
            std::thread::sleep(Duration::from_millis(250));
            let (t, c) = (Instant::now(), process_cpu());
            let reading = q.sample().expect("a collection");
            let (wall, cpu) = (t.elapsed(), process_cpu() - c);
            worst = worst.max(wall);
            cpu_total += cpu;
            if let Some(r) = &reading {
                assert!(r.busy_pct.is_none_or(|p| (0.0..=100.0).contains(&p)), "{r:?}");
            }
            println!("poll: {wall:?} wall, {cpu:?} CPU, {reading:?}");
        }
        println!(
            "instances: {:?}; worst poll {worst:?} wall; {:?} CPU per poll",
            q.instances(),
            cpu_total / rounds
        );
        drop(q);
        let mut m = crate::sysstats::Monitor::default();
        let _ = m.sample();
        std::thread::sleep(Duration::from_millis(200));
        let (cpu, _) = m.sample();
        assert!(cpu.is_some(), "a second reading has the CPU's use");
        m.pause();
    }
}

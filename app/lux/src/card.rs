//! The graphics card a voice runs on: which one, its driver, and how much of its memory this process holds.
//!
//! Windows lists the cards (DXGI). [`Card::fast`] is the one it calls the fast one, and DirectML is told to use that
//! very card ([`Card::index`]): on a laptop the first in the list is often the slow one. Elsewhere there is no list and
//! every answer is `None`.

/// One card, as Windows lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// "NVIDIA GeForce RTX 4070".
    pub name: String,
    /// The driver's version as Windows counts it ("32.0.15.9174").
    pub driver: Option<String>,
    /// The card's own memory in MB.
    pub memory_mb: u64,
    /// Its place in `IDXGIFactory1::EnumAdapters1`, which is DirectML's device number.
    pub index: u32,
    luid: (u32, i32),
}

/// The peak of this process's memory in MB.
pub fn peak_memory_mb() -> Option<f64> {
    #[cfg(windows)]
    return win::peak_memory_mb();
    #[cfg(not(windows))]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
        Some(line.split_whitespace().nth(1)?.parse::<f64>().ok()? / 1024.0)
    }
}

/// Windows packs a driver's version into 64 bits, 16 for each part.
#[cfg(any(windows, test))]
fn version(packed: i64) -> String {
    let part = |shift: u32| (packed as u64 >> shift) & 0xffff;
    format!("{}.{}.{}.{}", part(48), part(32), part(16), part(0))
}

#[cfg(not(windows))]
impl Card {
    /// The fast card of this PC, or its only one. Software that stands in for a card does not count.
    pub fn fast() -> Option<Card> {
        None
    }

    /// The card CUDA uses when it is not told which: its device 0.
    pub fn cuda() -> Option<Card> {
        None
    }

    /// Windows' own software renderer: slow, and always there.
    pub fn software() -> Option<Card> {
        None
    }

    /// The card's memory in MB that this process holds now, as Windows counts it.
    pub fn used_mb(&self) -> Option<f64> {
        None
    }
}

#[cfg(windows)]
pub(crate) use win::software_directml;

#[cfg(windows)]
mod win {
    use std::ffi::{c_char, c_int, c_uint, c_void};
    use std::path::Path;

    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, LOAD_WITH_ALTERED_SEARCH_PATH, Library};
    use windows::Win32::Foundation::LUID;
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
        DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter1, IDXGIAdapter3, IDXGIDevice,
        IDXGIFactory1, IDXGIFactory4, IDXGIFactory6,
    };
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    use windows::core::Interface;

    use super::{Card, version};
    use crate::{Error, Result};

    const MB: f64 = 1024.0 * 1024.0;

    pub fn peak_memory_mb() -> Option<f64> {
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: the current process's pseudo handle, and a structure of the size given.
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
        ok.as_bool().then_some(counters.PeakWorkingSetSize as f64 / MB)
    }

    fn factory() -> Option<IDXGIFactory1> {
        // SAFETY: no arguments; the factory is released when it is dropped.
        unsafe { CreateDXGIFactory1() }.ok()
    }

    fn describe(factory: &IDXGIFactory1, adapter: &IDXGIAdapter1) -> Option<(Card, bool)> {
        // SAFETY: plain calls on live interfaces; the list ends at the first index that has no adapter.
        unsafe {
            let desc = adapter.GetDesc1().ok()?;
            let luid = |l: LUID| (l.LowPart, l.HighPart);
            let index = (0..).map_while(|i| factory.EnumAdapters1(i).ok()).position(|a| {
                a.GetDesc1()
                    .is_ok_and(|d| luid(d.AdapterLuid) == luid(desc.AdapterLuid))
            })?;
            let end = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            // The numbers of Windows' software renderer, which is not always flagged as one.
            let software = desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0
                || (desc.VendorId == 0x1414 && desc.DeviceId == 0x8c);
            let card = Card {
                name: String::from_utf16_lossy(&desc.Description[..end]).trim().to_string(),
                driver: adapter.CheckInterfaceSupport(&IDXGIDevice::IID).ok().map(version),
                memory_mb: desc.DedicatedVideoMemory as u64 >> 20,
                index: index as u32,
                luid: luid(desc.AdapterLuid),
            };
            Some((card, software))
        }
    }

    impl Card {
        /// The fast card of this PC, or its only one. Software that stands in for a card does not count.
        pub fn fast() -> Option<Card> {
            let factory = factory()?;
            let by_speed: IDXGIFactory6 = factory.cast().ok()?;
            (0..)
                // SAFETY: a plain call on a live interface; it fails at the end of the list.
                .map_while(|i| unsafe {
                    by_speed
                        .EnumAdapterByGpuPreference::<IDXGIAdapter1>(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
                        .ok()
                })
                .filter_map(|a| describe(&factory, &a))
                .find_map(|(card, software)| (!software).then_some(card))
        }

        /// The card CUDA uses when it is not told which: its device 0.
        pub fn cuda() -> Option<Card> {
            type Init = unsafe extern "C" fn(c_uint) -> c_int;
            type Get = unsafe extern "C" fn(*mut c_int, c_int) -> c_int;
            type Luid = unsafe extern "C" fn(*mut c_char, *mut c_uint, c_int) -> c_int;
            let mut device = 0;
            let mut mask = 0;
            let mut luid = [0u8; 8];
            // SAFETY: NVIDIA's driver library from System32, asked with the signatures of its `cuda.h`; the LUID is 8
            // bytes. The library stays loaded: ONNX Runtime's CUDA uses it too.
            unsafe {
                let lib = Library::load_with_flags("nvcuda.dll", LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
                let ok = lib.get::<Init>(b"cuInit\0").ok()?(0) == 0
                    && lib.get::<Get>(b"cuDeviceGet\0").ok()?(&mut device, 0) == 0
                    && lib.get::<Luid>(b"cuDeviceGetLuid\0").ok()?(luid.as_mut_ptr().cast(), &mut mask, device) == 0;
                std::mem::forget(lib);
                if !ok {
                    return None;
                }
            }
            let [a, b, c, d, e, f, g, h] = luid;
            let luid = LUID {
                LowPart: u32::from_le_bytes([a, b, c, d]),
                HighPart: i32::from_le_bytes([e, f, g, h]),
            };
            let factory = factory()?;
            // SAFETY: a plain call on a live interface.
            let adapter: IDXGIAdapter1 =
                unsafe { factory.cast::<IDXGIFactory4>().ok()?.EnumAdapterByLuid(luid) }.ok()?;
            Some(describe(&factory, &adapter)?.0)
        }

        /// Windows' own software renderer: slow, and always there.
        pub fn software() -> Option<Card> {
            let factory = factory()?;
            // SAFETY: a plain call on a live interface.
            let adapter: IDXGIAdapter1 = unsafe { factory.cast::<IDXGIFactory4>().ok()?.EnumWarpAdapter() }.ok()?;
            Some(describe(&factory, &adapter)?.0)
        }

        /// The card's memory in MB that this process holds now, as Windows counts it.
        pub fn used_mb(&self) -> Option<f64> {
            let factory: IDXGIFactory4 = factory()?.cast().ok()?;
            let luid = LUID {
                LowPart: self.luid.0,
                HighPart: self.luid.1,
            };
            let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            // SAFETY: plain calls on live interfaces, and a structure of the right type to fill.
            unsafe {
                let adapter: IDXGIAdapter3 = factory.EnumAdapterByLuid(luid).ok()?;
                adapter
                    .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)
                    .ok()?;
            }
            Some(info.CurrentUsage as f64 / MB)
        }
    }

    /// DirectML on Windows' software renderer, for a machine without a card (CI): ONNX Runtime refuses that renderer by
    /// number, so it is handed a device made here. `runtime` is the ONNX Runtime library, with `DirectML.dll` beside it.
    pub(crate) fn software_directml(options: *mut ort::sys::OrtSessionOptions, runtime: &Path) -> Result<()> {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
        use windows::Win32::Graphics::Direct3D12::{
            D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, D3D12_COMMAND_QUEUE_FLAG_DISABLE_GPU_TIMEOUT,
            ID3D12CommandQueue, ID3D12Device,
        };
        use windows::core::{GUID, HRESULT};

        // `IDMLDevice`'s, from DirectML.h.
        const IID_DML_DEVICE: GUID = GUID::from_u128(0x6dbd6437_96fd_423f_a98c_ae5e7c2a573f);
        const DML_FEATURE_LEVEL_5_0: i32 = 0x5000;
        type CreateD3d = unsafe extern "system" fn(*mut c_void, i32, *const GUID, *mut *mut c_void) -> HRESULT;
        type CreateDml = unsafe extern "system" fn(*mut c_void, i32, i32, *const GUID, *mut *mut c_void) -> HRESULT;

        let failed = |what: &str, why: String| Error::Runtime(format!("DirectML in software: {what}: {why}"));
        let api = ort::ep::directml::api().ok_or_else(|| failed("ONNX Runtime", "a build without DirectML".into()))?;
        let factory = factory().ok_or_else(|| failed("DXGI", "not there".into()))?;
        let dml = runtime.with_file_name("DirectML.dll");
        // SAFETY: Windows' and DirectML's documented calls, with the signatures of d3d12.h and DirectML.h, on objects
        // that live until ONNX Runtime has taken its own references. Both libraries stay loaded for the process: ONNX
        // Runtime uses them from here on.
        unsafe {
            let warp: IDXGIAdapter1 = factory
                .cast::<IDXGIFactory4>()
                .and_then(|f| f.EnumWarpAdapter())
                .map_err(|e| failed("the renderer", e.to_string()))?;
            let d3d12 = Library::load_with_flags("d3d12.dll", LOAD_LIBRARY_SEARCH_SYSTEM32)
                .map_err(|e| failed("d3d12.dll", e.to_string()))?;
            let directml = Library::load_with_flags(&dml, LOAD_WITH_ALTERED_SEARCH_PATH)
                .map_err(|e| failed("DirectML.dll", e.to_string()))?;
            let mut raw = std::ptr::null_mut();
            d3d12
                .get::<CreateD3d>(b"D3D12CreateDevice\0")
                .map_err(|e| failed("D3D12CreateDevice", e.to_string()))?(
                warp.as_raw(),
                D3D_FEATURE_LEVEL_11_0.0,
                &ID3D12Device::IID,
                &mut raw,
            )
            .ok()
            .map_err(|e| failed("the device", e.to_string()))?;
            let device = ID3D12Device::from_raw(raw);
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    Flags: D3D12_COMMAND_QUEUE_FLAG_DISABLE_GPU_TIMEOUT,
                    ..Default::default()
                })
                .map_err(|e| failed("the queue", e.to_string()))?;
            let mut raw = std::ptr::null_mut();
            directml
                .get::<CreateDml>(b"DMLCreateDevice1\0")
                .map_err(|e| failed("DMLCreateDevice1", e.to_string()))?(
                device.as_raw(),
                0,
                DML_FEATURE_LEVEL_5_0,
                &IID_DML_DEVICE,
                &mut raw,
            )
            .ok()
            .map_err(|e| failed("the DirectML device", e.to_string()))?;
            let dml_device = windows::core::IUnknown::from_raw(raw);
            std::mem::forget((d3d12, directml));
            let status = (api.SessionOptionsAppendExecutionProvider_DML1)(options, dml_device.as_raw(), queue.as_raw());
            ort::Error::result_from_status(status).map_err(|e| failed("ONNX Runtime", e.to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drivers_version_reads_as_windows_shows_it() {
        assert_eq!(version((32 << 48) | (15 << 16) | 9174), "32.0.15.9174");
        assert_eq!(version(-1), "65535.65535.65535.65535");
    }

    #[test]
    fn this_process_uses_memory() {
        assert!(peak_memory_mb().is_some_and(|mb| mb > 0.5));
    }

    /// A machine without a card says so; one with a card gives its place in the list, and what it holds.
    #[test]
    fn the_cards_of_this_machine() {
        for card in [Card::fast(), Card::cuda(), Card::software()].into_iter().flatten() {
            println!("{card:?}, {:?} MB in use", card.used_mb());
            assert!(!card.name.is_empty() && card.used_mb().is_some());
        }
        #[cfg(windows)]
        assert!(Card::software().is_some());
    }
}

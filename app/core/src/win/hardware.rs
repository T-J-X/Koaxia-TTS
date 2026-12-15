//! The hardware readout's Windows calls (`server/hardware.rs`): processors, memory and free disk space.

use std::path::Path;

/// The logical processors in every group (0 when Windows does not say).
pub fn active_processor_count() -> usize {
    use windows_sys::Win32::System::Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount};
    // SAFETY: a plain query with no pointers.
    unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) as usize }
}

/// The processor cores (`RelationProcessorCore` records), or `None` when Windows does not say.
pub fn physical_cores() -> Option<usize> {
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

/// Total and available physical memory, in bytes.
pub fn memory() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    // SAFETY: MEMORYSTATUSEX is plain data; the call fills it once dwLength is set.
    unsafe {
        let mut stat: MEMORYSTATUSEX = std::mem::zeroed();
        stat.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut stat) != 0).then_some((stat.ullTotalPhys, stat.ullAvailPhys))
    }
}

/// The free bytes on the disk that holds `path`.
pub fn disk_free(path: &Path) -> std::io::Result<u64> {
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

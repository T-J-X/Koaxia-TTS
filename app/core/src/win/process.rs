//! Processes by name and command line: the server (`Get-KafkaServerProcesses`: a `python*` process whose
//! command line names `kafka_server.py`), ending it (`Stop-KafkaServer`), and WoW (`Test-WowRunning`).

use std::time::{Duration, Instant};

use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
use windows_sys::Win32::Foundation::{FILETIME, WAIT_OBJECT_0};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetExitCodeProcess, GetProcessTimes, INFINITE,
    NORMAL_PRIORITY_CLASS, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    SetPriorityClass, TerminateProcess, WaitForSingleObject,
};

use super::OwnedHandle;
use crate::{launch, wow};

/// Gives this process its share of the processor. `before_the_game`: a little more than a game gets, so that the small
/// steps it hands to the graphics card do not wait (`boost_worker_priority` in `kafka_server.py`). Else the usual one,
/// which has to be said too: a process takes over a lower one from whoever started it, and the app that starts with
/// Windows has a lower one (its task's priority is 7).
pub fn set_priority(before_the_game: bool) {
    let class = if before_the_game {
        ABOVE_NORMAL_PRIORITY_CLASS
    } else {
        NORMAL_PRIORITY_CLASS
    };
    // SAFETY: plain calls on this process's own handle, which needs no closing.
    unsafe { SetPriorityClass(GetCurrentProcess(), class) };
}

/// A running process: its id, the id of the one that started it, and its image name (`python.exe`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessEntry {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
}

/// Every running process.
pub fn list() -> Vec<ProcessEntry> {
    let mut out = Vec::new();
    // SAFETY: a process snapshot read with a correctly sized entry; the handle is owned.
    unsafe {
        let Some(snap) = OwnedHandle::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)) else {
            return out;
        };
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap.raw(), &mut entry) != 0;
        while more {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            out.push(ProcessEntry {
                pid: entry.th32ProcessID,
                parent: entry.th32ParentProcessID,
                name: String::from_utf16_lossy(&entry.szExeFile[..len]),
            });
            more = Process32NextW(snap.raw(), &mut entry) != 0;
        }
    }
    out
}

/// The `UNICODE_STRING` at the start of what `ProcessCommandLineInformation` returns.
#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *const u16,
}

/// A process's command line, when this user may read it.
pub fn command_line(pid: u32) -> Option<String> {
    // SAFETY: opening a process by id; the handle is owned.
    let process = unsafe { OwnedHandle::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid)) }?;
    command_line_of(&process)
}

/// The command line of an open process (opened with at least `PROCESS_QUERY_LIMITED_INFORMATION`).
fn command_line_of(process: &OwnedHandle) -> Option<String> {
    // SAFETY: the handle is open for querying; the buffer is 8-byte aligned and its size is passed; the
    // string it holds points into the buffer itself and is read within its stated length.
    unsafe {
        let mut needed: u32 = 0;
        NtQueryInformationProcess(
            process.raw(),
            ProcessCommandLineInformation,
            std::ptr::null_mut(),
            0,
            &mut needed,
        );
        if needed < size_of::<UnicodeString>() as u32 || needed > 1 << 20 {
            return None;
        }
        let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
        let status = NtQueryInformationProcess(
            process.raw(),
            ProcessCommandLineInformation,
            buf.as_mut_ptr().cast(),
            (buf.len() * 8) as u32,
            &mut needed,
        );
        if status < 0 {
            return None;
        }
        let us = &*(buf.as_ptr() as *const UnicodeString);
        let start = buf.as_ptr() as usize;
        let end = start + buf.len() * 8;
        let at = us.buffer as usize;
        let chars = us.length as usize / 2;
        if us.buffer.is_null() || at < start || at + chars * 2 > end {
            return None;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(us.buffer, chars)))
    }
}

/// Ends a process. False when it could not be opened or ended (it may be gone already).
pub fn terminate(pid: u32) -> bool {
    // SAFETY: the handle is owned and opened for termination.
    unsafe {
        let Some(process) = OwnedHandle::new(OpenProcess(PROCESS_TERMINATE, 0, pid)) else {
            return false;
        };
        TerminateProcess(process.raw(), 1) != 0
    }
}

/// Waits until the process has ended; at once when there is none by that id.
pub fn wait_for_end(pid: u32) {
    // SAFETY: opening a process by id to wait on it; the handle is owned and stays open while it waits.
    unsafe {
        if let Some(process) = OwnedHandle::new(OpenProcess(PROCESS_SYNCHRONIZE, 0, pid)) {
            WaitForSingleObject(process.raw(), INFINITE);
        }
    }
}

/// A process that is held open: its id stays its own, and how it ended can be asked after it has gone.
pub struct Held(OwnedHandle);

/// Holds the running process `pid`. `None`: there is none, or this user may not ask about it.
pub fn hold(pid: u32) -> Option<Held> {
    // SAFETY: opening a process by id; the handle is owned.
    unsafe {
        OwnedHandle::new(OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        ))
    }
    .map(Held)
}

impl Held {
    /// The command line of the same process whose exit code is watched.
    pub fn command_line(&self) -> Option<String> {
        command_line_of(&self.0)
    }

    /// The code it ended with. `None` while it runs.
    pub fn exit_code(&self) -> Option<u32> {
        let mut code = 0u32;
        // SAFETY: the handle is open and owned, a wait of no time only asks, and the code goes to a local.
        unsafe {
            (WaitForSingleObject(self.0.raw(), 0) == WAIT_OBJECT_0 && GetExitCodeProcess(self.0.raw(), &mut code) != 0)
                .then_some(code)
        }
    }
}

/// Ends a process and every process it started, the last started first (`taskkill /F /T`). A process counts as started
/// by another only when it is also the younger of the two: Windows gives the id of a program that has ended to a new
/// one, and what the earlier owner of an id started is nobody's to end.
pub fn end_tree(pid: u32) {
    let Some(root) = hold(pid) else { return };
    let mut found = vec![(pid, root)];
    let mut at = 0;
    let all = list();
    while at < found.len() {
        let parent = found[at].0;
        let since = started(&found[at].1);
        let children: Vec<_> = all
            .iter()
            .filter(|p| p.parent == parent && !found.iter().any(|(id, _)| *id == p.pid))
            .filter_map(|p| Some((p.pid, hold(p.pid)?)))
            .filter(|(_, child)| matches!((since, started(child)), (Some(parent), Some(child)) if child >= parent))
            .collect();
        // A child may have gone and its id been reused between the snapshot and opening its handle. Check the
        // parent again with the handles held; the ids stay theirs until the calls to terminate below.
        if !children.is_empty() {
            let now = list();
            found.extend(
                children
                    .into_iter()
                    .filter(|(id, _)| now.iter().any(|p| p.pid == *id && p.parent == parent)),
            );
        }
        at += 1;
    }
    for (p, _held) in found.into_iter().rev() {
        terminate(p);
    }
}

/// When a running process started (Windows' own count of time). `None`: there is none by that id, or this user may not
/// ask about it, and then may not end it either.
fn started(process: &Held) -> Option<u64> {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the handle is held for queries, and the four times go to locals.
    unsafe {
        (GetProcessTimes(process.0.raw(), &mut created, &mut exited, &mut kernel, &mut user) != 0)
            .then_some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }
}

/// Ends this process at once with `code`. A normal end first lets every DLL clean up, and a graphics driver whose card
/// is gone can hang there.
pub fn leave(code: i32) -> ! {
    // SAFETY: this process's own pseudo handle; no pointers.
    unsafe { TerminateProcess(GetCurrentProcess(), code as u32) };
    std::process::exit(code)
}

/// The server's processes now, whoever started them.
pub fn server_processes() -> Vec<u32> {
    list()
        .into_iter()
        .filter(|p| launch::may_be_server(&p.name))
        .filter(|p| command_line(p.pid).is_some_and(|cmd| launch::is_server_process(&p.name, &cmd)))
        .map(|p| p.pid)
        .collect()
}

/// Ends every server process (`Stop-KafkaServer` after the task) and waits up to `wait` for them to go.
/// Returns how many are left. Each is opened once and ended through the handle its command line was read
/// from: a process id freed (the job ended, the task stopped) and given to another process in between is
/// never ended by number.
pub fn stop_servers(wait: Duration) -> usize {
    // The same names `server_processes` counts (Python, the app's exe as the server or what speaks for it, the
    // phoneme helper), never this process: a Rust supervisor the logon task started would otherwise be counted and
    // never ended.
    let me = std::process::id();
    for p in list()
        .into_iter()
        .filter(|p| p.pid != me && launch::may_be_server(&p.name))
    {
        // SAFETY: opening a process by id for querying and ending it; the handle is owned.
        let Some(process) = (unsafe {
            OwnedHandle::new(OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
                0,
                p.pid,
            ))
        }) else {
            // Gone already, or not this user's to end.
            continue;
        };
        if command_line_of(&process).is_some_and(|cmd| launch::is_server_process(&p.name, &cmd)) {
            // SAFETY: the same open handle, with PROCESS_TERMINATE.
            unsafe { TerminateProcess(process.raw(), 1) };
        }
    }
    let until = Instant::now() + wait;
    loop {
        let left = server_processes().len();
        if left == 0 || Instant::now() >= until {
            return left;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The process ids of the WoWs that run now.
pub fn wow_processes() -> Vec<u32> {
    let mut running = list();
    running.retain(|p| wow::is_wow_exe(&p.name));
    running.into_iter().map(|p| p.pid).collect()
}

/// Whether WoW runs (`Test-WowRunning`).
pub fn wow_running() -> bool {
    !wow_processes().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;

    #[test]
    fn finds_a_process_and_its_command_line() {
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "ping -n 30 127.0.0.1 >nul & rem kafka_marker"])
            .creation_flags(crate::win::CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let pid = child.id();
        let found = list().into_iter().find(|p| p.pid == pid).expect("the child is listed");
        assert!(found.name.eq_ignore_ascii_case("cmd.exe"), "{}", found.name);
        let cmd = command_line(pid).expect("its command line");
        assert_eq!(hold(pid).and_then(|p| p.command_line()).as_deref(), Some(cmd.as_str()));
        assert!(
            cmd.contains("kafka_marker") && cmd.to_ascii_lowercase().contains("cmd"),
            "{cmd}"
        );
        assert!(!server_processes().contains(&pid), "cmd is not a server");
        assert!(terminate(pid));
        let _ = child.wait();
        assert!(!list().iter().any(|p| p.pid == pid));
        assert!(!terminate(pid));
        // This test's own process is never WoW.
        let me = list().into_iter().find(|p| p.pid == std::process::id()).unwrap();
        assert!(!wow::is_wow_exe(&me.name));
        assert!(!wow_processes().contains(&me.pid));
        assert!(command_line(std::process::id()).is_some());
    }

    #[test]
    fn a_held_process_says_how_it_ended_and_a_tree_ends_whole() {
        // One that runs has no code yet; one that ended has its own, also after it has gone
        assert_eq!(hold(std::process::id()).expect("this process").exit_code(), None);
        let mut quick = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "exit 7"])
            .creation_flags(crate::win::CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let held = hold(quick.id()).expect("a child that is still held by its parent");
        let _ = quick.wait();
        assert_eq!(held.exit_code(), Some(7));
        // A program and what it started
        let mut parent = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "ping -n 60 127.0.0.1 >nul & rem kafka_tree_marker"])
            .creation_flags(crate::win::CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let pid = parent.id();
        let started = Instant::now();
        let child = loop {
            let found = list()
                .into_iter()
                .find(|p| p.parent == pid && p.name.eq_ignore_ascii_case("ping.exe"));
            match found {
                Some(p) => break p.pid,
                None if started.elapsed() > Duration::from_secs(20) => panic!("cmd started no ping"),
                None => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        let child = hold(child).expect("the ping");
        assert_eq!(child.exit_code(), None);
        end_tree(pid);
        let _ = parent.wait();
        wait_for(|| child.exit_code().is_some());
        assert_eq!(child.exit_code(), Some(1), "ended, not finished");
    }

    /// Waits up to 20 s for `done`.
    fn wait_for(done: impl Fn() -> bool) {
        let started = Instant::now();
        while !done() && started.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn waits_until_a_process_has_ended() {
        let mut child = std::process::Command::new("ping.exe")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .creation_flags(crate::win::CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let pid = child.id();
        let (tx, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            wait_for_end(pid);
            let _ = tx.send(());
        });
        assert!(ended.recv_timeout(Duration::from_millis(300)).is_err(), "it still runs");
        child.kill().unwrap();
        assert!(ended.recv_timeout(Duration::from_secs(10)).is_ok());
        let _ = child.wait();
    }
}

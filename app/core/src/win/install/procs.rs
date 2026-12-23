//! Finding and ending what earlier kits run, by program name and command line, never by a folder an earlier kit
//! was put in (`Get-VoiceStudioProcesses`, `Stop-VoiceStudio`, `Get-TrayProcesses`, `Stop-KafkaTray`,
//! `Stop-KafkaServer`, `Get-KafkaServerProcesses`).

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE};

use super::com;
use crate::install::names::{APP_EXIT_EVENT, APP_IMAGES_LOWER, SERVER_TASK, TRAY_TASK};
use crate::install::rules::{Role, command_line_names, role};
use crate::win::OwnedHandle;
use crate::win::instance::{self, AppInstance, Claim};
use crate::win::process::{command_line, terminate};

/// A running process: id, parent and image name.
#[derive(Debug, Clone)]
pub struct Proc {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
}

fn snapshot() -> Vec<Proc> {
    let mut out = Vec::new();
    // SAFETY: a process snapshot read with a correctly sized entry; the handle is owned.
    unsafe {
        let Some(snap) = OwnedHandle::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)) else {
            return out;
        };
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap.raw(), &mut e) != 0;
        while more {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            out.push(Proc {
                pid: e.th32ProcessID,
                parent: e.th32ParentProcessID,
                name: String::from_utf16_lossy(&e.szExeFile[..len]),
            });
            more = Process32NextW(snap.raw(), &mut e) != 0;
        }
    }
    out
}

fn is_powershell(name: &str) -> bool {
    matches!(name.to_ascii_lowercase().as_str(), "powershell.exe" | "pwsh.exe")
}

/// Lets this administrator see and end programs of every account on the PC (`SeDebugPrivilege`, which an elevated
/// process holds, turned off). Without it an installer that another account's password started can neither read what the
/// player's app and server are, nor end them. PowerShell turns it on for itself.
pub fn may_end_any_program() {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_DEBUG_NAME, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    // SAFETY: this process's own token, closed below; the structure outlives the call. Refused, nothing changes.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token).is_err() {
            return;
        }
        let mut on = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Attributes: SE_PRIVILEGE_ENABLED,
                ..Default::default()
            }],
        };
        if LookupPrivilegeValueW(None, SE_DEBUG_NAME, &mut on.Privileges[0].Luid).is_ok() {
            let _ = AdjustTokenPrivileges(token, false, Some(&on), 0, None, None);
        }
        let _ = CloseHandle(token);
    }
}

/// This exe's other processes, by its program's name, old or new, that are there for `what`.
fn of_the_exe(what: Role) -> Vec<Proc> {
    let me = std::process::id();
    snapshot()
        .into_iter()
        .filter(|p| p.pid != me && APP_IMAGES_LOWER.contains(&p.name.to_ascii_lowercase().as_str()))
        .filter(|p| role(&command_line(p.pid).unwrap_or_default()) == what)
        .collect()
}

/// The app: the exe (its speak mode too), and `helper-ui.ps1` under Windows PowerShell or pwsh. Never the server in
/// Rust, an installer or the updater, which are the exe too.
pub fn app_processes() -> Vec<Proc> {
    let script = snapshot().into_iter().filter(|p| {
        is_powershell(&p.name) && command_line(p.pid).is_some_and(|c| command_line_names(&c, "helper-ui.ps1"))
    });
    of_the_exe(Role::App).into_iter().chain(script).collect()
}

/// Waits for the updater that started this installer to end (it does so by itself, within seconds): it runs from the
/// installed exe, which is replaced below. One that stays is ended.
pub fn updater_gone() {
    if !wait_until(20.0, || of_the_exe(Role::Updater).is_empty()) {
        for p in of_the_exe(Role::Updater) {
            terminate(p.pid);
        }
        wait_until(3.0, || of_the_exe(Role::Updater).is_empty());
    }
}

/// The old tray: `helper-ui.ps1` under PowerShell, `kafka_tray.py` under Python, and the Python processes they
/// started.
pub fn tray_processes() -> Vec<Proc> {
    let me = std::process::id();
    let all = snapshot();
    let matched: Vec<Proc> = all
        .iter()
        .filter(|p| p.pid != me)
        .filter(|p| {
            let n = p.name.to_ascii_lowercase();
            (is_powershell(&n) && command_line(p.pid).is_some_and(|c| command_line_names(&c, "helper-ui.ps1")))
                || (n.starts_with("python")
                    && command_line(p.pid).is_some_and(|c| command_line_names(&c, "kafka_tray.py")))
        })
        .cloned()
        .collect();
    let pids: Vec<u32> = matched.iter().map(|p| p.pid).collect();
    let children: Vec<Proc> = all
        .iter()
        .filter(|p| {
            p.name.to_ascii_lowercase().starts_with("python") && pids.contains(&p.parent) && !pids.contains(&p.pid)
        })
        .cloned()
        .collect();
    matched.into_iter().chain(children).collect()
}

/// The server and its worker (Python, or the app's exe as `--server`).
pub fn server_processes() -> Vec<u32> {
    crate::win::process::server_processes()
}

fn wait_until(seconds: f32, mut done: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs_f32(seconds);
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

unsafe extern "system" fn close_windows_of(hwnd: HWND, pids: LPARAM) -> i32 {
    // SAFETY: `pids` is the address of the Vec passed to EnumWindows, alive for the whole enumeration.
    let pids = unsafe { &*(pids as *const Vec<u32>) };
    let mut pid = 0u32;
    // SAFETY: a window handle from EnumWindows; the pid is written into a local.
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pids.contains(&pid) {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
    1
}

/// `Stop-VoiceStudio`: true when the app was running (it is closed now). It is asked first (its exit event: it
/// takes its tray icon away and leaves the server running), then its windows are closed, then it is ended.
pub fn stop_app() -> bool {
    if app_processes().is_empty() {
        return false;
    }
    if instance::signal(APP_EXIT_EVENT) {
        wait_until(4.0, || app_processes().is_empty());
    }
    let left: Vec<u32> = app_processes().iter().map(|p| p.pid).collect();
    if !left.is_empty() {
        // SAFETY: the callback reads the Vec only during EnumWindows.
        unsafe { EnumWindows(Some(close_windows_of), (&raw const left) as LPARAM) };
        wait_until(5.0, || app_processes().is_empty());
    }
    for p in app_processes() {
        terminate(p.pid);
    }
    wait_until(3.0, || app_processes().is_empty());
    true
}

/// Closes the app and keeps it closed while the returned value lives: that holds the app's name, so one the player opens
/// meanwhile (its Start menu entry is there long before the install ends) finds the name taken and ends again, before it
/// has started a server in an environment that is not whole. Whether the app was open comes with it.
pub fn keep_app_closed() -> (bool, Option<AppInstance>) {
    let mut was_open = false;
    for _ in 0..5 {
        was_open |= stop_app();
        match instance::claim() {
            Ok(Claim::First(name)) => return (was_open, Some(name)),
            Ok(Claim::Second) => {} // one was opened just then
            Err(_) => break,
        }
    }
    (was_open, None)
}

/// Ends a process and every process it started (`taskkill /F /T`).
fn kill_tree(pid: u32) {
    let all = snapshot();
    let mut todo = vec![pid];
    let mut seen = Vec::new();
    while let Some(p) = todo.pop() {
        if seen.contains(&p) {
            continue;
        }
        seen.push(p);
        todo.extend(all.iter().filter(|c| c.parent == p).map(|c| c.pid));
    }
    for p in seen.into_iter().rev() {
        terminate(p);
    }
}

/// `Stop-KafkaTray`: the tray's task stopped, its processes ended (and, if they hold on, with what they started).
pub fn stop_tray() {
    com::stop_task(TRAY_TASK);
    for p in tray_processes() {
        terminate(p.pid);
    }
    for i in 0..20 {
        let left = tray_processes();
        if left.is_empty() {
            break;
        }
        if i == 1 || i == 5 {
            for p in &left {
                kill_tree(p.pid);
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// `Stop-KafkaServer`: the task stopped, then every server process ended; waits until they have gone (they hold
/// the venv's DLLs, which a reinstall replaces). Returns how many are left.
pub fn stop_server() -> usize {
    com::stop_task(SERVER_TASK);
    crate::win::process::stop_servers(Duration::from_secs(15))
}

/// Whether WoW runs.
pub fn wow_running() -> bool {
    crate::win::process::wow_running()
}

/// What is still running of an earlier kit, for the message when it cannot be ended.
pub fn leftovers() -> Vec<String> {
    let mut v: Vec<String> = app_processes()
        .into_iter()
        .chain(tray_processes())
        .map(|p| format!("{} {}", p.name, p.pid))
        .collect();
    v.extend(server_processes().into_iter().map(|p| format!("server {p}")));
    v
}

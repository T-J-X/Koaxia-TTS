//! Windows tests only. Ask the desktop what is visible, independently of the app and the installer.
//! Built directly with rustc into test scratch. There is no probe or keyboard input in the player build.

use std::{env, ffi::c_void, io, ptr};

type Hwnd = *mut c_void;

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumWindows(callback: unsafe extern "system" fn(Hwnd, isize) -> i32, data: isize) -> i32;
    fn GetWindowThreadProcessId(window: Hwnd, pid: *mut u32) -> u32;
    fn GetForegroundWindow() -> Hwnd;
    fn IsWindowVisible(window: Hwnd) -> i32;
    fn IsIconic(window: Hwnd) -> i32;
    fn GetWindowTextW(window: Hwnd, text: *mut u16, size: i32) -> i32;
    fn GetClassNameW(window: Hwnd, name: *mut u16, size: i32) -> i32;
    fn PostMessageW(window: Hwnd, message: u32, wparam: usize, lparam: isize) -> i32;
    fn SetForegroundWindow(window: Hwnd) -> i32;
    fn keybd_event(key: u8, scan: u8, flags: u32, extra: usize);
}

unsafe extern "system" fn collect(window: Hwnd, data: isize) -> i32 {
    // SAFETY: visible() passes a unique borrow for the duration of synchronous enumeration.
    if unsafe { IsWindowVisible(window) } != 0 {
        unsafe { &mut *(data as *mut Vec<Hwnd>) }.push(window);
    }
    1 // Visit every window, including consoles hosted by another process.
}

fn visible() -> io::Result<Vec<Hwnd>> {
    let mut windows = Vec::new();
    // SAFETY: EnumWindows calls collect synchronously on this thread and never retains data.
    if unsafe { EnumWindows(collect, ptr::from_mut(&mut windows) as isize) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(windows)
}

fn owner(window: Hwnd) -> u32 {
    let mut pid = 0;
    if !window.is_null() {
        // SAFETY: pid is writable until the call returns. A window that closed leaves no owner.
        unsafe { GetWindowThreadProcessId(window, &mut pid) };
    }
    pid
}

fn text(window: Hwnd, read: unsafe extern "system" fn(Hwnd, *mut u16, i32) -> i32) -> String {
    let mut buf = [0; 256];
    // SAFETY: both user32 queries take a buffer size in UTF-16 code units, including the terminator.
    let len = unsafe { read(window, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}

fn check(action: &str, pid: u32, title: &str) -> io::Result<u32> {
    if action == "front" {
        // SAFETY: this is a query. No foreground window is reported as PID zero.
        return Ok(owner(unsafe { GetForegroundWindow() }));
    }
    let windows = visible()?;
    if action == "consoles" {
        return Ok(windows
            .into_iter()
            .filter(|&w| {
                matches!(
                    text(w, GetClassNameW).as_str(),
                    "ConsoleWindowClass" | "CASCADIA_HOSTING_WINDOW_CLASS"
                )
            })
            .count() as u32);
    }
    if pid == 0 {
        return Err(io::Error::other("a window check needs a process id"));
    }
    let mut ours = windows.into_iter().filter(|&w| owner(w) == pid);
    if action == "visible" {
        return Ok(ours.count() as u32);
    }
    // MainWindowHandle alone may be the event loop's zero-size helper. Match the real title and owner.
    let Some(window) = ours.find(|&w| text(w, GetWindowTextW) == title && owner(w) == pid) else {
        return Ok(0);
    };
    // SAFETY: the test supplied a visible top-level window of its own process. None of these messages
    // carries a pointer. A window that has just closed cannot be activated or sent a close request.
    let yes = unsafe {
        match action {
            "shown" => true,
            "open" => IsIconic(window) == 0,
            "close" => PostMessageW(window, 0x0010, 0, 0) != 0, // WM_CLOSE, like pressing X
            "activate" => {
                // Simulate the test player giving the installer focus, then check the actual foreground.
                const ALT: u8 = 0x12;
                const KEY_UP: u32 = 2;
                keybd_event(ALT, 0, 0, 0);
                keybd_event(ALT, 0, KEY_UP, 0);
                SetForegroundWindow(window);
                GetForegroundWindow() == window
            }
            _ => return Err(io::Error::other("unknown window check")),
        }
    };
    Ok(u32::from(yes))
}

fn main() -> io::Result<()> {
    let mut args = env::args().skip(1);
    let action = args.next().ok_or_else(|| io::Error::other("missing window check"))?;
    let pid = args
        .next()
        .and_then(|arg| arg.parse().ok())
        .ok_or_else(|| io::Error::other("missing process id"))?;
    let title = args.next().unwrap_or_default();
    println!("{}", check(&action, pid, &title)?);
    Ok(())
}

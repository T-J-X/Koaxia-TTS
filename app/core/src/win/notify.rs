//! The app's identity in the taskbar (AppUserModelID) and the tray icon's balloon: shown with
//! `Shell_NotifyIconW(NIM_MODIFY, NIF_INFO)` on the icon the tray library made, and a click on it heard by
//! subclassing that icon's window (the library does not report balloon clicks); and a plain message box for
//! when the app has no window to say it in.

use std::ffi::c_void;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Shell::{
    DefSubclassProc, NIF_INFO, NIIF_NONE, NIM_MODIFY, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW,
    SetCurrentProcessExplicitAppUserModelID, SetWindowSubclass, Shell_NotifyIconW,
};

use super::wide;

/// Gives the process its own taskbar identity (`TJX.TrueKafkaTTS.VoiceStudio`), so the taskbar shows the
/// app's icon and groups its windows. False when Windows refused it.
pub fn set_app_id(id: &str) -> bool {
    let id = wide(id);
    // SAFETY: a valid NUL-terminated id.
    unsafe { SetCurrentProcessExplicitAppUserModelID(id.as_ptr()) >= 0 }
}

/// Copies `text` into a fixed UTF-16 field, cut to fit with its NUL.
fn fill(field: &mut [u16], text: &str) {
    let max = field.len() - 1;
    let mut n = 0;
    for unit in text.encode_utf16().take(max) {
        field[n] = unit;
        n += 1;
    }
    // Never end on half a surrogate pair.
    if n > 0 && (0xD800..0xDC00).contains(&field[n - 1]) {
        n -= 1;
    }
    field[n] = 0;
}

/// How far [`show_balloon`] looks for the icon's number: the tray library numbers its icons (and other
/// things) from one counter, and each icon has its own window, so only one number answers on that window.
const MAX_UID: u32 = 64;

/// Shows a balloon from the tray icon whose window is `hwnd`. False when Windows refused (no such icon).
pub fn show_balloon(hwnd: isize, title: &str, text: &str) -> bool {
    (1..=MAX_UID).any(|uid| balloon_on(hwnd, uid, title, text))
}

fn balloon_on(hwnd: isize, uid: u32, title: &str, text: &str) -> bool {
    // SAFETY: a zeroed NOTIFYICONDATAW is valid; its size is set; the strings are NUL-terminated within their
    // fields.
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd as HWND;
        nid.uID = uid;
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = NIIF_NONE;
        nid.Anonymous.uTimeout = 6000;
        fill(&mut nid.szInfoTitle, title);
        fill(&mut nid.szInfo, text);
        Shell_NotifyIconW(NIM_MODIFY, &nid) != 0
    }
}

type Callback = Box<dyn Fn() + Send + Sync + 'static>;

/// The message the tray library (tray-icon 0.27, pinned in Cargo.lock) has its icon report events with
/// (its `uCallbackMessage`). The library does not report a balloon click, so it is heard on this message.
/// With [`show_balloon`]'s search for the icon's number, this is all the app relies on of the library's
/// insides; a newer tray-icon must be checked against both.
pub const TRAY_ICON_0_27_CALLBACK_MESSAGE: u32 = 6002;

/// Calls `on_click` when the balloon of the tray icon whose window is `hwnd` is clicked. Must be called on
/// the thread that owns the window. The callback lives as long as the process (one icon, one subclass).
pub fn on_balloon_click(hwnd: isize, on_click: Callback) -> bool {
    let data = Box::into_raw(Box::new((TRAY_ICON_0_27_CALLBACK_MESSAGE, on_click)));
    // SAFETY: `data` stays valid for the process's life (never freed); the window belongs to this thread.
    let ok =
        unsafe { SetWindowSubclass(hwnd as HWND, Some(subclass), 0x4B41_464B, data as usize) != 0 };
    if !ok {
        // SAFETY: not handed to Windows, so still ours.
        drop(unsafe { Box::from_raw(data) });
    }
    ok
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: `data` is the pointer `on_balloon_click` leaked for this subclass.
    let (callback_message, on_click) =
        unsafe { &*(data as *const c_void as *const (u32, Callback)) };
    // The icon's messages carry the event in the low word of lParam.
    if msg == *callback_message && (lparam as u32 & 0xFFFF) == NIN_BALLOONUSERCLICK {
        on_click();
    }
    // SAFETY: the next handler in the chain gets the message unchanged.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// A warning box of its own, on top (no window of the app's is needed: the window may be what failed). It
/// waits until the player closes it, so call it off the main thread.
pub fn warn_box(title: &str, text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW,
    };
    let (title, text) = (wide(title), wide(text));
    // SAFETY: both strings are NUL-terminated UTF-16 that outlive the call; no owner window.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONWARNING | MB_SETFOREGROUND | MB_TOPMOST,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cut_to_its_field() {
        let mut field = [0xFFFFu16; 8];
        fill(&mut field, "abc");
        assert_eq!(&field[..4], &[97, 98, 99, 0]);
        fill(&mut field, "a long title that does not fit");
        assert_eq!(field[7], 0);
        assert_eq!(String::from_utf16_lossy(&field[..7]), "a long ");
        // A surrogate pair cut in half is dropped whole.
        let mut field = [0u16; 3];
        fill(&mut field, "a\u{1F600}");
        assert_eq!(&field, &[97, 0, 0]);
    }

    #[test]
    fn no_icon_no_balloon() {
        assert!(!show_balloon(0, "t", "x"));
    }
}

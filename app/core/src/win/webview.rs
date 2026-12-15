//! Whether the WebView2 Runtime is there (asked before a window is made), and the window's page at rest
//! (`crate::rest`): WebView2 told the page is out of sight and suspended, then resumed and told it is seen. The controller is the one Tauri hands out (`PlatformWebview::controller`);
//! these run on the main thread, in Tauri's `with_webview` closure.

use webview2_com::Microsoft::Web::WebView2::Win32::{
    GetAvailableCoreWebView2BrowserVersionString, ICoreWebView2_3, ICoreWebView2Controller,
};
use webview2_com::TrySuspendCompletedHandler;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::core::{Interface, PCWSTR, PWSTR, Result};

/// The WebView2 Runtime's version, or `None` when there is none to make a window with (the installer allows a
/// PC without it). Asked before a window is made: with no usable runtime, making one can wait forever.
pub fn runtime_version() -> Option<String> {
    let mut version = PWSTR::null();
    // SAFETY: the loader writes a CoTaskMem string (or null) to `version`; it is read, then freed once.
    unsafe {
        let asked = GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version);
        if version.is_null() {
            return None;
        }
        let text = version.to_string().ok();
        CoTaskMemFree(Some(version.as_ptr().cast()));
        asked.ok().and(text).filter(|v| !v.is_empty())
    }
}

/// `SetIsVisible(false)`, then `TrySuspend` (it needs the page out of sight): its timers and drawing stop and
/// WebView2 may trim its memory. `done` is called later with whether it was suspended (WebView2 declines,
/// for example, while the page plays audio).
pub fn suspend(
    controller: &ICoreWebView2Controller,
    done: impl FnOnce(bool) + 'static,
) -> Result<()> {
    let handler = TrySuspendCompletedHandler::create(Box::new(move |result, suspended| {
        done(result.is_ok() && suspended);
        Ok(())
    }));
    // SAFETY: COM calls on a live controller (Tauri's, borrowed for this call) on its own (main) thread; the
    // handler is a COM object that WebView2 holds until it calls it.
    unsafe {
        controller.SetIsVisible(false)?;
        let page = controller.CoreWebView2()?.cast::<ICoreWebView2_3>()?;
        page.TrySuspend(&handler)
    }
}

/// `Resume`, then `SetIsVisible(true)`. The page is told it is seen even when the resume failed: a page left
/// out of sight would draw nothing. Resume on a page that is not suspended does nothing.
pub fn resume(controller: &ICoreWebView2Controller) -> Result<()> {
    // SAFETY: as in `suspend`.
    unsafe {
        let resumed = controller
            .CoreWebView2()
            .and_then(|page| page.cast::<ICoreWebView2_3>())
            .and_then(|page| page.Resume());
        let seen = controller.SetIsVisible(true);
        resumed.and(seen)
    }
}

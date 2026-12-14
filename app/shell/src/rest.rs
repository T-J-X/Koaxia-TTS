//! The window at rest (`kafka_app_core::rest`): while the window is out of sight its WebView2 is suspended,
//! and after a while in the tray the window is closed (with the tray menu's), so no WebView2 process is left
//! until the window is shown again (`host::show_main` makes it then).

use std::time::Duration;

use kafka_app_core::rest::{RETRY_AFTER, Ticket};
use tauri::{AppHandle, Manager, Runtime};

use crate::host::{self, HostState, MAIN};
use crate::tray;

/// The window went out of sight (hidden to the tray, or minimised): its page is suspended, and the wait for
/// the release starts (unless it was already out of sight).
pub fn on_hidden<R: Runtime>(app: &AppHandle<R>) {
    suspend(app);
    if let Some(ticket) = app.state::<HostState>().rest.hidden() {
        arm(app, ticket, host::release_after());
    }
}

/// The window can be seen again: its page runs again, and the wait is off.
pub fn on_shown<R: Runtime>(app: &AppHandle<R>) {
    app.state::<HostState>().rest.shown();
    resume(app);
}

/// Waits `after`, then releases the window if it is still in the tray since the hide that gave `ticket`.
fn arm<R: Runtime>(app: &AppHandle<R>, ticket: Ticket, after: Duration) {
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("window-rest".into())
        .spawn(move || {
            std::thread::sleep(after);
            let state = app.state::<HostState>();
            if state.life.ending() || !state.rest.due(ticket) {
                return;
            }
            let on_main = app.clone();
            let _ = app.run_on_main_thread(move || release(&on_main, ticket));
        });
    if let Err(e) = spawned {
        host::log(&format!("the window's rest timer did not start: {e}"));
    }
}

/// On the main thread: closes the window and the tray menu's, unless the window is only minimised (still on
/// the taskbar) or the tray menu is open, when it is tried again later.
fn release<R: Runtime>(app: &AppHandle<R>, ticket: Ticket) {
    let state = app.state::<HostState>();
    let Some(w) = app.get_webview_window(MAIN) else {
        return;
    };
    let minimised = w.is_visible().unwrap_or(false);
    let menu_open = app
        .get_webview_window(tray::MENU)
        .is_some_and(|m| m.is_visible().unwrap_or(false));
    if minimised || menu_open {
        if state.rest.due(ticket) {
            arm(app, ticket, RETRY_AFTER);
        }
        return;
    }
    if state.life.ending() || !state.rest.take(ticket) {
        return;
    }
    host::page_gone(app);
    if let Some(menu) = app.get_webview_window(tray::MENU) {
        let _ = menu.destroy();
    }
    match w.destroy() {
        Ok(()) => host::log(
            "the window was closed after its time in the tray (made again when it is opened)",
        ),
        Err(e) => host::log(&format!("the window could not be closed at rest: {e}")),
    }
}

/// The page told it is out of sight (`SetIsVisible(false)`) and suspended (`TrySuspend`): its timers and
/// drawing stop and WebView2 may trim its memory.
#[cfg(windows)]
fn suspend<R: Runtime>(app: &AppHandle<R>) {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
    use webview2_com::TrySuspendCompletedHandler;
    use windows_core::Interface;

    let Some(w) = app.get_webview_window(MAIN) else {
        return;
    };
    let _ = w.with_webview(|view| {
        let controller = view.controller();
        // SAFETY: COM calls on the WebView2 controller Tauri hands to this closure, on the main thread.
        let asked = unsafe {
            controller.SetIsVisible(false).and_then(|()| {
                let page = controller.CoreWebView2()?.cast::<ICoreWebView2_3>()?;
                let done = TrySuspendCompletedHandler::create(Box::new(|result, suspended| {
                    host::log(match (result, suspended) {
                        (Ok(()), true) => "the hidden window's page was suspended",
                        _ => "the hidden window's page could not be suspended",
                    });
                    Ok(())
                }));
                page.TrySuspend(&done)
            })
        };
        if let Err(e) = asked {
            host::log(&format!("the hidden window's page was not suspended: {e}"));
        }
    });
}

/// The page resumed (`Resume`) and told it is seen (`SetIsVisible(true)`).
#[cfg(windows)]
fn resume<R: Runtime>(app: &AppHandle<R>) {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_3;
    use windows_core::Interface;

    let Some(w) = app.get_webview_window(MAIN) else {
        return;
    };
    let _ = w.with_webview(|view| {
        let controller = view.controller();
        // SAFETY: as in `suspend`. Resume on a page that is not suspended does nothing. The page is told it
        // is seen whether or not the resume worked: a page left invisible would draw nothing.
        let resumed = unsafe {
            controller
                .CoreWebView2()
                .and_then(|page| page.cast::<ICoreWebView2_3>())
                .and_then(|page| page.Resume())
        };
        let seen = unsafe { controller.SetIsVisible(true) };
        if let Err(e) = resumed.and(seen) {
            host::log(&format!("the shown window's page did not resume: {e}"));
        }
    });
}

#[cfg(not(windows))]
fn suspend<R: Runtime>(_app: &AppHandle<R>) {}

#[cfg(not(windows))]
fn resume<R: Runtime>(_app: &AppHandle<R>) {}

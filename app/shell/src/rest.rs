//! The window at rest (`kafka_app_core::rest`): while the window is out of sight its WebView2 is suspended,
//! and after a while in the tray the window is closed (with the tray menu's), so no WebView2 process is left
//! until the window is shown again (`host::show_main` makes it then).

use std::time::Instant;

use kafka_app_core::rest::{RETRY_AFTER, Ticket};
use tauri::{AppHandle, Manager, Runtime};

use crate::host::{self, HostState, MAIN};
use crate::tray;

/// The one rest thread: it waits until a hidden window is due, then releases it on the main thread.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("window-rest".into())
        .spawn(move || {
            let state = app.state::<HostState>();
            loop {
                let ticket = state.rest.wait_due();
                if state.life.ending() {
                    return;
                }
                let on_main = app.clone();
                if let Err(e) = app.run_on_main_thread(move || release(&on_main, ticket)) {
                    host::log(&format!("the window could not be closed at rest: {e}"));
                }
            }
        });
    if let Err(e) = spawned {
        host::log(&format!("the window's rest thread did not start: {e}"));
    }
}

/// The window went out of sight (hidden to the tray, or minimised): its page is suspended, and the wait for
/// the release starts (unless it was already out of sight).
pub fn on_hidden<R: Runtime>(app: &AppHandle<R>) {
    suspend(app);
    app.state::<HostState>()
        .rest
        .hidden(Instant::now(), host::release_after());
}

/// The window can be seen again: its page runs again, and the wait is off.
pub fn on_shown<R: Runtime>(app: &AppHandle<R>) {
    app.state::<HostState>().rest.shown();
    resume(app);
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
        state.rest.put_off(ticket, Instant::now(), RETRY_AFTER);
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

#[cfg(windows)]
fn suspend<R: Runtime>(app: &AppHandle<R>) {
    use kafka_app_core::win::webview;
    let Some(w) = app.get_webview_window(MAIN) else {
        return;
    };
    let _ = w.with_webview(|view| {
        let asked = webview::suspend(&view.controller(), |suspended| {
            host::log(if suspended {
                "the hidden window's page was suspended"
            } else {
                "the hidden window's page could not be suspended"
            });
        });
        if let Err(e) = asked {
            host::log(&format!("the hidden window's page was not suspended: {e}"));
        }
    });
}

#[cfg(windows)]
fn resume<R: Runtime>(app: &AppHandle<R>) {
    use kafka_app_core::win::webview;
    let Some(w) = app.get_webview_window(MAIN) else {
        return;
    };
    let _ = w.with_webview(|view| {
        if let Err(e) = webview::resume(&view.controller()) {
            host::log(&format!("the shown window's page did not resume: {e}"));
        }
    });
}

#[cfg(not(windows))]
fn suspend<R: Runtime>(_app: &AppHandle<R>) {}

#[cfg(not(windows))]
fn resume<R: Runtime>(_app: &AppHandle<R>) {}

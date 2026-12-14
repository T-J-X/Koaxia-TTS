//! True Kafka TTS: the app window (Tauri 2 over WebView2), its tray, and the host of the voice server.

// No console window in a release build.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod commands;
mod host;
mod smoke;
mod tray;

fn main() {
    // `--speak ...`: speak one line through SAPI and exit (the Voice tab's test lines). First, so that a
    // speak process never shows a window or takes the single instance.
    commands::voice::speak_mode();
    let smoke = smoke::SmokeTest::from_args(std::env::args_os());
    smoke.arm();
    tauri::Builder::default()
        .manage(host::HostState::new())
        .manage(smoke)
        .plugin(stay_on_the_app())
        .plugin(commands::voice::plugin())
        .invoke_handler(commands::handler())
        .run(context())
        .expect("True Kafka TTS could not start its window");
}

/// The app's context. The main window is transparent round its rounded shell (`tauri.conf.json`). With
/// `KAFKA_TEST_OPAQUE_WINDOW=1` (only Windows CI sets it, to compare the idle cost) it starts opaque with the
/// native shadow instead, as before the window was rounded.
fn context() -> tauri::Context<tauri::Wry> {
    let mut context = tauri::generate_context!();
    if std::env::var_os("KAFKA_TEST_OPAQUE_WINDOW").is_some_and(|v| v == "1") {
        for window in &mut context.config_mut().app.windows {
            window.transparent = false;
            window.shadow = true;
            window.background_color = Some(tauri::utils::config::Color(7, 10, 20, 255));
        }
    }
    context
}

/// The window only ever shows the app's own pages: a link that would take it elsewhere is refused (links
/// open in the browser through the `open_link` command instead).
fn stay_on_the_app<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("stay-on-the-app")
        .on_navigation(|_webview, url| {
            let own = matches!(url.scheme(), "tauri" | "asset") || url.as_str() == "about:blank"
                || (matches!(url.scheme(), "http" | "https") && url.host_str() == Some("tauri.localhost"));
            if !own {
                eprintln!("refused navigation to {url}");
            }
            own
        })
        .build()
}

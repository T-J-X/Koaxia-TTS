//! Koaxia TTS: the app window (Tauri 2 over WebView2), its tray, the host of the voice server, and (R3) the
//! installer (`--install`, `--uninstall`) with its window (`--setup`).

// No console window in a release build.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod backup;
mod commands;
mod host;
mod own_voice;
mod rest;
#[cfg(windows)]
mod setup;
mod smoke;
mod sovits;
mod tray;
mod window_watch;

fn main() {
    // Only the length-prefixed backup protocol may reach stdout in this process.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == kafka_app_core::launch::BACKUP_VOICE_ARG)
    {
        std::process::exit(backup::main(&std::env::args_os().skip(2).collect::<Vec<_>>()));
    }
    // `--install ...` / `--uninstall ...` (R3): the installer, elevated, with a console of its own; first, before
    // anything loads or claims the single instance.
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args_os()
            .skip(1)
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        // Native desktop tools run as the player, with or without the app already open.
        if let Some(code) = kafka_app_core::win::diagnostics::main(&args) {
            std::process::exit(code);
        }
        if let Some(code) = kafka_app_core::win::install::main(&args) {
            std::process::exit(code);
        }
        // `--setup ...`: the installer's window, as the player: the kit's own exe, which starts the installer.
        if let Some(options) = kafka_app_core::setup::choices::parse(&args) {
            std::process::exit(setup::main(options));
        }
    }
    // `--server ...`: the voice server (the supervisor in Rust), headless: no window, no tray, no single-app
    // claim. The port is the single instance (a second one cannot listen and exits).
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == kafka_app_core::launch::SERVER_ARG)
    {
        let rest = std::env::args_os()
            .skip(2)
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        std::process::exit(kafka_app_core::server::run::main(rest, own_voice::whole));
    }
    // `--voice-worker ...`: the process that speaks for the server. Before anything starts a thread.
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if let Some((first, rest)) = args.split_first()
        && first == kafka_app_core::launch::VOICE_WORKER_ARG
    {
        std::process::exit(kafka_app_core::server::voice_worker::main(rest, Box::new(sovits::load)));
    }
    // `--speak ...`: speak one line through SAPI and exit (the Voice tab's test lines). First, so that a
    // speak process never shows a window or takes the single instance.
    commands::voice::speak_mode();
    // A crash ends the app without a word (the exe is built with `panic = "abort"`): app.log keeps it.
    kafka_app_core::server::log::note_panics(&kafka_app_core::paths::app_log(&kafka_app_core::paths::data_dir()));
    let smoke = smoke::SmokeTest::from_args(std::env::args_os());
    let args = host::Args::parse(std::env::args_os());
    // One app (not in a smoke test, which neither takes the name nor starts the server): a second start
    // asks the first to show its window and ends.
    #[cfg(windows)]
    let instance = if smoke.active() {
        None
    } else {
        match host::claim_instance(&args) {
            host::Start::Run(instance) => instance,
            host::Start::Exit => return,
        }
    };
    smoke.arm();
    let owns_server = !smoke.active();
    tauri::Builder::default()
        .manage(host::HostState::new(&args, owns_server))
        .manage(smoke)
        .plugin(stay_on_the_app())
        .plugin(commands::voice::plugin())
        .invoke_handler(commands::handler())
        .on_window_event(host::on_window_event)
        .setup(move |app| {
            host::setup(
                app,
                #[cfg(windows)]
                instance,
            )
        })
        .build(context())
        .expect("Koaxia TTS could not start its window")
        .run(|app, event| {
            // The window closed at rest (and no tray menu open) is the last window, but the app lives on in the
            // tray. Only Quit, the installer's close and the smoke test end it (they exit with a code).
            if let tauri::RunEvent::ExitRequested { api, code: None, .. } = event
                && host::stays_in_tray(app)
            {
                api.prevent_exit();
            }
        });
}

/// The app's context. The main window is transparent round its rounded shell (`tauri.conf.json`). A test
/// build (the `test-hooks` feature, never the exe players get) starts it opaque with the native shadow, as
/// before the window was rounded, when `KAFKA_APP_TEST_OPAQUE_WINDOW=1`: Windows CI compares the idle cost.
fn context() -> tauri::Context<tauri::Wry> {
    #[cfg_attr(not(feature = "test-hooks"), allow(unused_mut))] // only the test build changes it
    let mut context = tauri::generate_context!();
    #[cfg(feature = "test-hooks")]
    if std::env::var_os("KAFKA_APP_TEST_OPAQUE_WINDOW").is_some_and(|v| v == "1") {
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
            let own = matches!(url.scheme(), "tauri" | "asset")
                || url.as_str() == "about:blank"
                || (matches!(url.scheme(), "http" | "https") && url.host_str() == Some("tauri.localhost"));
            if !own {
                eprintln!("refused navigation to {url}");
            }
            own
        })
        .build()
}

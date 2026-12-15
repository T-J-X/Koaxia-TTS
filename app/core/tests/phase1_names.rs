//! The names the app shares with the phase 1 scripts and the server: the mutex and events, the quit flag,
//! the server task and script, the settings key and WoW's processes. The installer, `start-server.cmd`,
//! `launch.py` and the WPF app all use them, so they must not drift.

use std::path::PathBuf;

use kafka_app_core::{launch, paths, wow};

fn repo_file(rel: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    std::fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

#[test]
fn the_names_match_common_ps1() {
    let common = repo_file("install/common.ps1");
    for line in [
        format!("$AppMutexName = '{}'", launch::APP_MUTEX),
        format!("$AppShowEventName = '{}'", launch::SHOW_EVENT),
        format!("$AppExitEventName = '{}'", launch::EXIT_EVENT),
        format!("$AppQuitFlagName = '{}'", paths::QUIT_FLAG),
        format!("$TaskName = '{}'", launch::SERVER_TASK),
        format!("$SettingsKey = 'HKLM:\\{}'", launch::SETTINGS_KEY),
        format!(
            "$WebView2Bootstrapper = '{}'",
            launch::WEBVIEW2_BOOTSTRAPPER
        ),
    ] {
        assert!(
            common.contains(&line),
            "install/common.ps1 has no line `{line}`"
        );
    }
    let wow = wow::PROCESS_NAMES
        .iter()
        .map(|n| format!("'{n}'"))
        .collect::<Vec<_>>()
        .join(", ");
    assert!(
        common.contains(&format!("$WowProcessNames = @({wow})")),
        "WoW process names"
    );
    assert!(
        common.contains(&format!("'*{}*'", launch::SERVER_SCRIPT)),
        "the server's script name"
    );
}

#[test]
fn the_quit_flag_matches_launch_py() {
    let launch_py = repo_file("server/kafkatts/launch.py");
    assert!(launch_py.contains(&format!("QUIT_FLAG_NAME = \"{}\"", paths::QUIT_FLAG)));
    assert_eq!(paths::DATA_DIR_NAME, "KafkaTTS");
    let server = repo_file("server/kafka_server.py");
    assert!(
        server.contains(&format!("\"{}\"", paths::RESTARTS_FILE)),
        "the server's restarts file"
    );
}

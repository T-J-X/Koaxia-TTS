//! The previews' answers (`app/ui/dev/health.json`, used by `dev/mock.js` and `tools/shot_app.js`) must be
//! what the app itself would show for the same `/health`.

use std::fs;
use std::path::Path;

use kafka_app_core::health::live_status;
use serde_json::Value;

#[test]
fn mock_statuses_are_what_core_computes() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/dev/health.json");
    let data: Value = serde_json::from_str(&fs::read_to_string(&path).expect("ui/dev/health.json")).expect("JSON");
    let port = data["port"].as_u64().unwrap() as u16;
    let who = data["who"].as_str().unwrap();
    let states = data["states"].as_object().unwrap();
    let mut wrong = Vec::new();
    for name in ["ready", "loading", "piper", "offline"] {
        let state = &states[name];
        let health = (!state["health"].is_null()).then_some(&state["health"]);
        let want = serde_json::to_value(live_status(health, port, who)).unwrap();
        if std::env::var_os("KAFKA_PRINT_MOCK").is_some() {
            println!("{name}: {want}");
        }
        if state["status"] != want {
            wrong.push(name);
        }
    }
    assert!(
        wrong.is_empty(),
        "{wrong:?} differ: run with KAFKA_PRINT_MOCK=1 and -- --nocapture to print the answers"
    );
}

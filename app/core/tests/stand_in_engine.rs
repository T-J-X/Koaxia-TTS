//! The stand-in engine of `docs/ADD_AN_ENGINE.md` (`server/engines/tone`) in the Models tab: the row the server
//! lists for it (`ModelManager.list_models` in `server/kafkatts/models.py`, built from its `engine.json`) becomes a
//! card like any other, with no change to the tab. `server/tests/test_engines.py` checks the server lists that row.

use std::fs;
use std::path::Path;

use kafka_app_core::models::{CardState, clean_id, models_panel};
use serde_json::{Value, json};

fn engine_json() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../server/engines/tone/engine.json");
    serde_json::from_str(&fs::read_to_string(path).expect("server/engines/tone/engine.json")).expect("JSON")
}

/// The row `list_models` gives an engine that is installed (its files are in its folder).
fn row(e: &Value, active: bool) -> Value {
    json!({
        "id": e["id"], "name": e["name"], "badge": e["badge"], "tagline": e["tagline"],
        "repo": "engines/tone", "backend": e["id"], "size_gb": e["size_gb"], "vram_gb": e["vram_gb"],
        "speed_hint": e["speed_hint"], "installed": true, "active": active, "downloading": false,
        "download_pct": 100, "download_status": "", "download_error": "", "can_delete": false,
    })
}

#[test]
fn the_stand_in_is_a_card_kafka_can_use() {
    let e = engine_json();
    assert_eq!(e["enabled"], json!(false), "the stand-in ships turned off");
    let list = json!([row(&e, false)]);
    let panel = models_panel(Some(&list));
    let card = &panel.cards[0];
    assert_eq!(
        (card.id.as_str(), card.name.as_str(), card.badge.as_str()),
        ("tone", "Stand-in tone", "STAND-IN")
    );
    assert_eq!(card.state, CardState::Installed);
    assert!(card.enabled);
    assert!(
        !card.can_delete,
        "an engine added by hand is never removed from the tab"
    );
    assert_eq!(clean_id("tone").as_deref(), Some("tone"));

    let active = models_panel(Some(&json!([row(&e, true)])));
    assert_eq!(active.cards[0].state, CardState::Active);
    assert_eq!(active.note.text, "Active: Stand-in tone");
}

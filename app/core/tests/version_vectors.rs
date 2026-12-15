//! The kit version rule against the vectors shared with `install/kafka_tray.py` and `install/common.ps1`
//! (`install/tests/test_version_rule.py` holds the same file against its own tables and PowerShell).

use std::fs;
use std::path::Path;

use kafka_app_core::version::{format_kit_version, installed_kit_tag, parse_kit_version, select_kit_update};
use serde_json::Value;

fn vectors() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("version_vectors.json");
    serde_json::from_str(&fs::read_to_string(path).expect("version_vectors.json")).expect("valid JSON")
}

#[test]
fn every_tag_reads_and_shows_as_in_powershell_and_python() {
    let v = vectors();
    let tags = v["tags"].as_array().unwrap();
    assert!(tags.len() >= 20);
    for row in tags {
        let tag = row["tag"].as_str().unwrap();
        let want: Vec<u32> = row["version"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_u64().unwrap() as u32)
            .collect();
        let got = parse_kit_version(tag);
        assert_eq!(vec![got.0, got.1, got.2], want, "{tag:?}");
        assert_eq!(format_kit_version(tag), row["shown"].as_str().unwrap(), "{tag:?}");
    }
}

#[test]
fn select_kit_update_offers_the_same_kit() {
    let v = vectors();
    let cases = v["updates"].as_array().unwrap();
    assert!(cases.len() >= 15);
    for (i, case) in cases.iter().enumerate() {
        let got = select_kit_update(
            &case["releases"],
            case["installed"].as_str().unwrap(),
            case["channel"].as_str().unwrap(),
        );
        assert_eq!(got.as_deref(), case["want"].as_str(), "case {i}: {case}");
    }
}

#[test]
fn kit_version_txt_wins_over_the_download_note() {
    let v = vectors();
    let root = std::env::temp_dir().join(format!("kafka_app_version_{}", std::process::id()));
    for (i, case) in v["installed"].as_array().unwrap().iter().enumerate() {
        let app = root.join(format!("case{i}")).join("app");
        let appdata = root.join(format!("case{i}")).join("appdata");
        fs::create_dir_all(&app).unwrap();
        fs::create_dir_all(appdata.join("KafkaKit")).unwrap();
        if let Some(text) = case["kit_version"].as_str() {
            fs::write(app.join("kit-version.txt"), text).unwrap();
        }
        if let Some(text) = case["note"].as_str() {
            fs::write(appdata.join("KafkaKit").join("installed.txt"), text).unwrap();
        }
        assert_eq!(
            installed_kit_tag(&app, &appdata),
            case["want"].as_str().unwrap(),
            "case {i}: {case}"
        );
    }
    let _ = fs::remove_dir_all(&root);
}

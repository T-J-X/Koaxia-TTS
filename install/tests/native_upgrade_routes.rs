//! Run by tools/tests/native_upgrade_routes.sh as an integration test in each updater's core.
//! No network or test-hooks. A release can appear on the card even when its URLs are refused.

use kafka_app_core::install::fetch::{self, Asset, HashSource, Plan};
use kafka_app_core::install::options::Engine;
use kafka_app_core::update::{self, Channel};
use kafka_app_core::{GITHUB_URL, version};
use serde_json::json;

const SOURCE: &str = env!("KOAXIA_UPGRADE_FROM");
const FORMER: &str = "T-J-X/True-Kafka-TTS";
const CURRENT: &str = "T-J-X/Koaxia-TTS";
const TAG: &str = "kit-v0.100.0";
const ZIP: &str = "KafkaTTS_v0.100.0.zip";

fn check_download(base: &str, accepted: bool) {
    let part = format!("{ZIP}.001");
    let url = format!("{base}/{part}");
    let hashes = format!("{base}/kit.json");
    let releases = json!([{
        "tag_name": TAG, "draft": false, "prerelease": true,
        "assets": [
            {"name": "kit.json", "size": 200, "browser_download_url": hashes},
            {"name": part, "size": 1234, "browser_download_url": url},
            {"name": "koaxia-phonemes-source.zip", "size": 5678,
             "browser_download_url": format!("{base}/koaxia-phonemes-source.zip")}
        ]
    }]);
    // The current reader also checks an offer to a player still on Alpha.
    let installed = if SOURCE == "current" { "kit-v0.13.8" } else { SOURCE };
    let offer = version::select_kit_update(&releases, installed, "alpha");
    assert_eq!(offer.as_deref(), Some(TAG));
    assert_eq!(version::select_kit_update(&releases, installed, "stable"), None);
    let release = fetch::release(&releases, TAG).expect("the advertised Beta");
    assert_eq!(fetch::own_repo(TAG, &url), accepted, "{SOURCE} part {url}");
    assert_eq!(fetch::own_repo(TAG, &hashes), accepted, "{SOURCE} hashes {hashes}");

    // A complete Alpha may ask for a small update first. The first Beta has only a full kit.
    let expected = Plan::Full {
        parts: vec![Asset {
            name: part,
            url,
            size: 1234,
        }],
        zip_name: ZIP.into(),
        zip_size: 1234,
        hashes: HashSource::KitJson(hashes),
    };
    for fast in [false, true] {
        let result = fetch::plan(release, fast, fetch::own_repo);
        if accepted {
            assert_eq!(result.as_ref(), Ok(&expected), "{SOURCE} {base}, fast={fast}");
        } else {
            assert!(result.is_err(), "{SOURCE} accepted {base}, fast={fast}");
        }
    }
}

#[test]
fn beta_upgrade_routes() {
    let repo = match SOURCE {
        "kit-v0.13.6" | "kit-v0.13.7" => FORMER,
        "kit-v0.13.8" | "current" => CURRENT,
        other => panic!("unknown updater source {other}"),
    };
    assert_eq!(GITHUB_URL, format!("https://github.com/{repo}"));
    assert_eq!(update::RELEASES_HOST, "api.github.com");
    assert_eq!(update::RELEASES_PATH, format!("/repos/{repo}/releases?per_page=50"));
    let script = format!("https://raw.githubusercontent.com/{repo}/main/get-kafka.ps1");
    assert_eq!(update::GET_KAFKA_URL, script);
    assert!(update::update_command(Channel::Alpha).ends_with(&format!("irm {script} | iex")));
    // These are the Alpha setting defaults. An installed native kit overrides the setting.
    assert_eq!(Channel::parse(None), Channel::Alpha);
    assert_eq!(Engine::from_values(None, None), Engine::PowerShell);
    assert_eq!(Engine::from_values(Some("rust"), None), Engine::Rust);
    assert_eq!(Engine::from_values(None, Some("rust")), Engine::Rust);
    assert_eq!(Engine::from_values(Some("ps"), Some("rust")), Engine::PowerShell);

    for candidate in [FORMER, CURRENT] {
        check_download(
            &format!("https://github.com/{candidate}/releases/download/{TAG}"),
            candidate == repo,
        );
    }
    check_download(&format!("{GITHUB_URL}/releases/download/kit-v0.100.1"), false);
    // The separate Windows lifecycle test substitutes this route in a test build only.
    check_download(&format!("http://127.0.0.1:41729/dl/{TAG}"), false);
    println!("{SOURCE} accepts assets from {repo} and rejects loopback.");
}

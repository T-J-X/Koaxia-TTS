//! The in-app update's download, without PowerShell: what `get-kafka.ps1` steps 1 to 6 decide. The release is
//! the one the update check chose; a PC whose venv, voice model and Piper voice are whole takes the release's
//! small fast-update archive (checked against its `.sha256`), any other the full kit's parts (each and the
//! joined zip checked against `kit.json`, else `SHA256SUMS.txt`). Never the source zipball, which nothing checks.

use serde_json::Value;

/// The fast update archive and its checksum, as the kit build uploads them.
pub const UPDATE_ZIP: &str = "KafkaTTS_update.zip";
pub const UPDATE_SHA: &str = "KafkaTTS_update.zip.sha256";

/// One file to download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

/// What the update downloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// The small archive, checked against the SHA-256 in `sha_url`'s text.
    Fast { zip: Asset, sha_url: String },
    /// The full kit's parts, joined into `zip_name`, each part and the whole checked against `hashes`.
    Full {
        parts: Vec<Asset>,
        zip_name: String,
        zip_size: u64,
        hashes: HashSource,
    },
}

/// Where the full kit's SHA-256 values are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HashSource {
    KitJson(String),
    Sums(String),
}

/// The release in GitHub's list with this tag.
pub fn release<'a>(releases: &'a Value, tag: &str) -> Option<&'a Value> {
    releases
        .as_array()?
        .iter()
        .find(|r| r.get("tag_name").and_then(Value::as_str) == Some(tag))
}

fn assets(release: &Value) -> Vec<Asset> {
    release
        .get("assets")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    Some(Asset {
                        name: x.get("name")?.as_str()?.to_string(),
                        url: x.get("browser_download_url")?.as_str()?.to_string(),
                        size: x.get("size").and_then(Value::as_u64).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A full kit's part: `<name>.zip.NNN`.
fn is_part(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(stem, n)| n.len() == 3 && n.bytes().all(|b| b.is_ascii_digit()) && stem.ends_with(".zip"))
}

/// The download for `release` (`fast`: the PC can take the fast update). `Err` says why there is none.
pub fn plan(release: &Value, fast: bool) -> Result<Plan, String> {
    let all = assets(release);
    let tag = release.get("tag_name").and_then(Value::as_str).unwrap_or("?");
    if fast {
        let zip = all.iter().find(|a| a.name == UPDATE_ZIP);
        let sha = all.iter().find(|a| a.name == UPDATE_SHA);
        if let (Some(zip), Some(sha)) = (zip, sha) {
            return Ok(Plan::Fast {
                zip: zip.clone(),
                sha_url: sha.url.clone(),
            });
        }
    }
    let mut parts: Vec<Asset> = all.iter().filter(|a| is_part(&a.name)).cloned().collect();
    if parts.is_empty() {
        return Err(format!("the kit {tag} has no parts on GitHub"));
    }
    parts.sort_by(|a, b| a.name.cmp(&b.name));
    let zip_name = parts[0]
        .name
        .rsplit_once('.')
        .map(|(s, _)| s.to_string())
        .unwrap_or_default();
    let zip_size = parts.iter().map(|p| p.size).sum();
    let hashes = if let Some(k) = all.iter().find(|a| a.name == "kit.json") {
        HashSource::KitJson(k.url.clone())
    } else if let Some(s) = all.iter().find(|a| a.name == "SHA256SUMS.txt") {
        HashSource::Sums(s.url.clone())
    } else {
        return Err(format!("the kit {tag} has no SHA-256 to check it against"));
    };
    Ok(Plan::Full {
        parts,
        zip_name,
        zip_size,
        hashes,
    })
}

/// The full kit's hashes: the joined zip's, each part's, and the unpacked size when given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hashes {
    pub zip: String,
    pub parts: Vec<(String, String)>,
    pub unpacked: Option<u64>,
}

impl Hashes {
    pub fn part(&self, name: &str) -> Option<&str> {
        self.parts.iter().find(|(n, _)| n == name).map(|(_, h)| h.as_str())
    }
}

fn hex64(s: &str) -> Option<String> {
    (s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.to_ascii_uppercase())
}

/// `kit.json`: `{ "sha256": ..., "unpacked": n, "parts": [{ "name", "sha256" }] }`.
pub fn parse_kit_json(text: &str) -> Result<Hashes, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("kit.json does not parse: {e}"))?;
    let zip = v
        .get("sha256")
        .and_then(Value::as_str)
        .and_then(hex64)
        .ok_or("kit.json has no SHA-256 for the kit")?;
    let parts = v
        .get("parts")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((p.get("name")?.as_str()?.to_string(), hex64(p.get("sha256")?.as_str()?)?)))
                .collect()
        })
        .unwrap_or_default();
    Ok(Hashes {
        zip,
        parts,
        unpacked: v.get("unpacked").and_then(Value::as_u64),
    })
}

/// `SHA256SUMS.txt`: `<hash>  [*]<name>` lines; the zip's own line is the kit's hash.
pub fn parse_sums(text: &str, zip_name: &str) -> Result<Hashes, String> {
    let mut h = Hashes::default();
    for line in text.lines() {
        let Some((hash, name)) = line.trim_end().split_once(char::is_whitespace) else {
            continue;
        };
        let Some(hash) = hex64(hash) else { continue };
        let name = name.trim_start().trim_start_matches('*');
        if name == zip_name {
            h.zip = hash;
        } else {
            h.parts.push((name.to_string(), hash));
        }
    }
    if h.zip.is_empty() {
        return Err("SHA256SUMS.txt has no SHA-256 for the kit".into());
    }
    Ok(h)
}

/// The fast update needs a whole venv with the kit's pins, the base voice model and the Piper voice in the
/// install folder (`$canFastUpdate`).
pub fn can_fast_update(venv_whole: bool, pins_match: bool, has_model: bool, has_piper: bool) -> bool {
    venv_whole && pins_match && has_model && has_piper
}

/// The unpacked kit's folder in the staging folder: the zip's name without `.zip` (full kit) or the archive's
/// only top folder (fast update).
pub fn kit_folder_name(zip_name: &str) -> String {
    zip_name.strip_suffix(".zip").unwrap_or(zip_name).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rel() -> Value {
        json!({ "tag_name": "kit-v0.14.0", "assets": [
            { "name": "KafkaTTS_0.14.0.zip.002", "browser_download_url": "https://x/2", "size": 5 },
            { "name": "KafkaTTS_0.14.0.zip.001", "browser_download_url": "https://x/1", "size": 10 },
            { "name": "kit.json", "browser_download_url": "https://x/kit.json", "size": 1 },
            { "name": "KafkaTTS_update.zip", "browser_download_url": "https://x/u", "size": 3 },
            { "name": "KafkaTTS_update.zip.sha256", "browser_download_url": "https://x/u.sha", "size": 1 },
        ]})
    }

    #[test]
    fn fast_when_the_pc_can_and_the_release_has_both_files() {
        let p = plan(&rel(), true).unwrap();
        assert_eq!(
            p,
            Plan::Fast {
                zip: Asset {
                    name: UPDATE_ZIP.into(),
                    url: "https://x/u".into(),
                    size: 3
                },
                sha_url: "https://x/u.sha".into()
            }
        );
    }

    #[test]
    fn full_otherwise_parts_in_order() {
        let Plan::Full {
            parts,
            zip_name,
            zip_size,
            hashes,
        } = plan(&rel(), false).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["KafkaTTS_0.14.0.zip.001", "KafkaTTS_0.14.0.zip.002"]
        );
        assert_eq!(zip_name, "KafkaTTS_0.14.0.zip");
        assert_eq!(zip_size, 15);
        assert_eq!(hashes, HashSource::KitJson("https://x/kit.json".into()));
        assert_eq!(kit_folder_name(&zip_name), "KafkaTTS_0.14.0");
        // A release without the checksum file never takes the fast update
        let mut r = rel();
        r["assets"]
            .as_array_mut()
            .unwrap()
            .retain(|a| a["name"] != "KafkaTTS_update.zip.sha256");
        assert!(matches!(plan(&r, true).unwrap(), Plan::Full { .. }));
        r["assets"].as_array_mut().unwrap().retain(|a| a["name"] != "kit.json");
        assert!(plan(&r, false).unwrap_err().contains("no SHA-256"));
        assert!(
            plan(&json!({ "tag_name": "t", "assets": [] }), false)
                .unwrap_err()
                .contains("no parts")
        );
    }

    #[test]
    fn hashes_from_kit_json_and_sums() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let h = parse_kit_json(&format!(
            r#"{{"sha256":"{a}","unpacked":99,"parts":[{{"name":"p.zip.001","sha256":"{b}"}}]}}"#
        ))
        .unwrap();
        assert_eq!(h.zip, a.to_uppercase());
        assert_eq!(h.part("p.zip.001"), Some(b.to_uppercase().as_str()));
        assert_eq!(h.unpacked, Some(99));
        assert!(parse_kit_json(r#"{"sha256":"short"}"#).is_err());
        let s = parse_sums(&format!("{a}  k.zip\n{b} *k.zip.001\nnot a line\n"), "k.zip").unwrap();
        assert_eq!(s.zip, a.to_uppercase());
        assert_eq!(s.part("k.zip.001"), Some(b.to_uppercase().as_str()));
        assert!(parse_sums(&format!("{b}  other.zip\n"), "k.zip").is_err());
    }

    #[test]
    fn fast_update_needs_everything_whole() {
        assert!(can_fast_update(true, true, true, true));
        assert!(!can_fast_update(true, false, true, true));
        assert!(!can_fast_update(true, true, false, true));
        assert!(release(&json!([rel()]), "kit-v0.14.0").is_some());
        assert!(release(&json!([rel()]), "kit-v9").is_none());
    }
}

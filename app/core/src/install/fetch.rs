//! The app's update without PowerShell (`--update`): what `get-kafka.ps1` steps 1 to 6 decide. The release is the
//! newest on the player's channel, chosen as the update check chooses it; a PC whose venv, voice model and Piper voice are whole takes the release's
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

/// A name that can be a file or folder in the download folder and nothing else: letters, digits, `.`, `_`, `-` and
/// `+`, not starting with a dot.
pub fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
}

/// Whether `url` is a file of release `tag` in this repository. The updater runs as administrator: it downloads
/// nothing from anywhere else, whatever the releases list says.
pub fn own_repo(tag: &str, url: &str) -> bool {
    url.strip_prefix(crate::GITHUB_URL)
        .and_then(|rest| rest.strip_prefix("/releases/download/"))
        .and_then(|rest| rest.strip_prefix(tag))
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(plain_name)
}

const GB: u64 = 1 << 30;

/// The free space a full kit's update needs on the disk it downloads to, in bytes (get-kafka.ps1 step 3): what of the
/// `zip` is still to come (`have` is there already), the unpacked kit (1.05 times the zip when nothing says), 1 GB to
/// spare, and `install`: what the installer itself asks for when the install folder is on the same disk (else it would
/// stop after the whole download).
pub fn space_needed(zip: u64, have: u64, unpacked: Option<u64>, install: Option<u64>) -> u64 {
    zip.saturating_sub(have) + unpacked.unwrap_or(zip / 100 * 105) + GB + install.unwrap_or(0)
}

/// Why there is not enough room (`None`: there is).
pub fn no_room(free: u64, need: u64, drive: &str) -> Option<String> {
    (free < need).then(|| {
        format!(
            "not enough room on {drive}: the update needs about {} GB free and there is {} GB. Empty the Recycle Bin or delete what you do not need, then try again: it carries on where it stopped",
            need.div_ceil(GB),
            free / GB
        )
    })
}

/// A full kit that was downloaded, checked and unpacked, remembered (`unpacked.json`) until an install has finished: a
/// stop after the download costs no second one (get-kafka.ps1's `unpacked-<tag>.txt`). A fast update is not: its small
/// archive stays, and is unpacked again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpacked {
    pub tag: String,
    /// Its folder in `kit\` ([`kit_place`]).
    pub folder: String,
    /// The SHA-256 of the archive it came out of: a release can be uploaded again under the same tag.
    pub sha: String,
}

impl Unpacked {
    pub fn text(&self) -> String {
        serde_json::json!({ "tag": self.tag, "folder": self.folder, "sha256": self.sha }).to_string()
    }

    pub fn read(text: &str) -> Option<Unpacked> {
        let v: Value = serde_json::from_str(text).ok()?;
        let word = |key: &str| v.get(key)?.as_str().filter(|s| plain_name(s)).map(str::to_string);
        Some(Unpacked {
            tag: word("tag")?,
            folder: word("folder")?,
            sha: hex64(&word("sha256")?)?,
        })
    }
}

/// The folder in `kit\` a kit is unpacked into: the first of `<tag>-1`, `<tag>-2`... that is not `taken`. An earlier try's
/// can still be in use (its installer runs from it, and waits for Enter), and must not stop this one.
pub fn kit_place(tag: &str, taken: impl Fn(&str) -> bool) -> String {
    (1..)
        .map(|n| format!("{tag}-{n}"))
        .find(|name| !taken(name))
        .unwrap_or_default()
}

/// The download folders of other kits among `names`.
pub fn stale_downloads<'a>(names: impl IntoIterator<Item = &'a str>, tag: &str) -> Vec<&'a str> {
    names
        .into_iter()
        .filter(|n| n.strip_prefix("download-").is_some_and(|t| t != tag))
        .collect()
}

/// What an HTTP status that is not 200 means for the player (0: no answer at all).
pub fn refusal(status: u16) -> Option<String> {
    match status {
        200 => None,
        0 => Some("could not reach GitHub: check the internet connection and try again".into()),
        403 | 429 => Some(
            "GitHub refused to answer (too many tries from this network in the last hour): wait an hour and try again"
                .into(),
        ),
        other => Some(format!("GitHub answered {other}: try again in a few minutes")),
    }
}

/// Why a file's download stopped at `have` of `size` bytes: `status` and `code` are curl's (its last HTTP status and
/// exit code), `words` its own message.
pub fn stopped_at(status: u16, code: i32, words: &str, have: u64, size: u64) -> String {
    let words = words.trim();
    let detail = if words.is_empty() {
        String::new()
    } else {
        format!(" ({words})")
    };
    if code == WRITE_FAILED {
        return format!("the download could not be written{detail}: is the disk full?");
    }
    match refusal(status) {
        Some(why) if status >= 400 => why,
        _ => format!(
            "the download stopped at {have} of {size} bytes{detail}: check the internet connection and try again, it carries on where it stopped"
        ),
    }
}

/// curl's exit codes this looks at: it could not write the file; the server does not carry on a file from its middle.
pub const WRITE_FAILED: i32 = 23;
pub const NO_RANGES: i32 = 33;

/// The download for `release` (`fast`: the PC can take the fast update). Only files with a plain name whose address
/// passes `ours` count ([`own_repo`]). `Err` says why there is no download.
pub fn plan(release: &Value, fast: bool, ours: impl Fn(&str, &str) -> bool) -> Result<Plan, String> {
    let tag = release.get("tag_name").and_then(Value::as_str).unwrap_or("?");
    let mut all = assets(release);
    all.retain(|a| plain_name(&a.name) && ours(tag, &a.url));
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The tests' own addresses.
    fn anywhere(_tag: &str, _url: &str) -> bool {
        true
    }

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
        let p = plan(&rel(), true, anywhere).unwrap();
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
        } = plan(&rel(), false, anywhere).unwrap()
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
        // A release without the checksum file never takes the fast update
        let mut r = rel();
        r["assets"]
            .as_array_mut()
            .unwrap()
            .retain(|a| a["name"] != "KafkaTTS_update.zip.sha256");
        assert!(matches!(plan(&r, true, anywhere).unwrap(), Plan::Full { .. }));
        r["assets"].as_array_mut().unwrap().retain(|a| a["name"] != "kit.json");
        assert!(plan(&r, false, anywhere).unwrap_err().contains("no SHA-256"));
        assert!(
            plan(&json!({ "tag_name": "t", "assets": [] }), false, anywhere)
                .unwrap_err()
                .contains("no parts")
        );
    }

    /// GitHub's list is trusted for what it says, not for where it sends the elevated updater: a file has a plain name
    /// (it becomes a path) and comes from this repository's own release.
    #[test]
    fn only_this_repositorys_own_files_with_plain_names_count() {
        let own = "https://github.com/T-J-X/True-Kafka-TTS/releases/download/kit-v0.14.0/";
        let of = |name: &str, url: &str| {
            json!({ "tag_name": "kit-v0.14.0", "assets": [
                { "name": name, "browser_download_url": url, "size": 5 },
                { "name": "kit.json", "browser_download_url": format!("{own}kit.json"), "size": 1 },
            ]})
        };
        let good = of("K_0.14.0.zip.001", &format!("{own}K_0.14.0.zip.001"));
        assert!(plan(&good, false, own_repo).is_ok());
        for (name, url) in [
            (r"..\K.zip.001", format!("{own}K.zip.001")),
            ("a/K.zip.001", format!("{own}K.zip.001")),
            ("K.zip.001", "https://example.org/K.zip.001".to_string()),
            (
                "K.zip.001",
                "http://github.com/T-J-X/True-Kafka-TTS/releases/download/kit-v0.14.0/K.zip.001".to_string(),
            ),
            (
                "K.zip.001",
                "https://github.com/T-J-X/Other/releases/download/kit-v0.14.0/K.zip.001".to_string(),
            ),
            (
                "K.zip.001",
                "https://github.com/T-J-X/True-Kafka-TTS/releases/download/kit-v0.1.0/K.zip.001".to_string(),
            ),
        ] {
            let why = plan(&of(name, &url), false, own_repo).unwrap_err();
            assert!(why.contains("no parts"), "{name} from {url}: {why}");
        }
    }

    #[test]
    fn room_for_a_download_counts_what_is_there_and_what_the_install_needs() {
        const GB: u64 = 1 << 30;
        // The PowerShell's sum: what is still to come, the unpacked kit, 1 GB to spare
        assert_eq!(space_needed(7 * GB, 2 * GB, Some(14 * GB), None), 5 * GB + 14 * GB + GB);
        // Nothing says the unpacked size: 1.05 times the zip
        assert_eq!(space_needed(100 * GB, 0, None, None), 100 * GB + 105 * GB + GB);
        // All of it is there already (more, even: never below nothing)
        assert_eq!(space_needed(7 * GB, 9 * GB, Some(14 * GB), None), 14 * GB + GB);
        // The install folder is on the same disk: its own need comes on top, or the installer stops after the download
        assert_eq!(space_needed(7 * GB, 7 * GB, Some(14 * GB), Some(7 * GB)), 22 * GB);
        assert_eq!(no_room(30 * GB, 22 * GB, "C:"), None);
        let why = no_room(10 * GB, 22 * GB, "C:").unwrap();
        assert!(
            why.contains("22 GB") && why.contains("10 GB") && why.contains("C:"),
            "{why}"
        );
    }

    #[test]
    fn an_unpacked_kit_is_remembered_and_only_a_plain_one_believed() {
        let k = Unpacked {
            tag: "kit-v0.14.0".into(),
            folder: "kit-v0.14.0-1".into(),
            sha: "A".repeat(64),
        };
        assert_eq!(Unpacked::read(&k.text()), Some(k));
        let of =
            |tag: &str, folder: &str, sha: &str| json!({ "tag": tag, "folder": folder, "sha256": sha }).to_string();
        let sha = "a".repeat(64);
        assert!(Unpacked::read(&of("t", "t-1", &sha)).is_some());
        for bad in [
            "".into(),
            "{}".into(),
            "not json".into(),
            of("", "t-1", &sha),
            of("t", "t-1", "a"),
        ] {
            assert_eq!(Unpacked::read(&bad), None, "{bad}");
        }
        for folder in ["", "..", r"a\b", "a/b", "C:"] {
            assert_eq!(Unpacked::read(&of("t", folder, &sha)), None, "{folder}");
        }
    }

    /// The installer of an earlier try can still be open, waiting for Enter: its folder cannot go then.
    #[test]
    fn a_kit_is_never_unpacked_over_another() {
        assert_eq!(kit_place("kit-v0.14.0", |_| false), "kit-v0.14.0-1");
        let there = ["kit-v0.14.0-1", "kit-v0.14.0-2"];
        assert_eq!(kit_place("kit-v0.14.0", |n| there.contains(&n)), "kit-v0.14.0-3");
        assert!(plain_name(&kit_place("kit-v0.14.0", |_| false)));
    }

    #[test]
    fn older_downloads_go_and_this_ones_stays() {
        let names = [
            "download-kit-v0.13.4",
            "download-kit-v0.14.0",
            "kit",
            "kit.new",
            "ui",
            "notes",
        ];
        assert_eq!(stale_downloads(names, "kit-v0.14.0"), vec!["download-kit-v0.13.4"]);
        assert!(stale_downloads(["ui"], "kit-v0.14.0").is_empty());
    }

    #[test]
    fn githubs_refusals_say_what_to_do() {
        assert_eq!(refusal(200), None);
        assert!(refusal(403).unwrap().contains("wait an hour"));
        assert!(refusal(429).unwrap().contains("wait an hour"));
        assert!(refusal(404).unwrap().contains("404"));
        assert!(refusal(0).unwrap().contains("internet connection"));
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
    fn a_stopped_download_says_what_stopped_it() {
        let cut = stopped_at(206, 18, "transfer closed with 5 bytes remaining", 7, 12);
        assert!(
            cut.contains("7 of 12 bytes") && cut.contains("5 bytes remaining"),
            "{cut}"
        );
        assert!(
            cut.contains("internet connection") && cut.contains("carries on"),
            "{cut}"
        );
        let full = stopped_at(200, WRITE_FAILED, "client returned ERROR on write", 7, 12);
        assert!(full.contains("disk") && !full.contains("internet"), "{full}");
        assert!(stopped_at(403, 22, "The requested URL returned error: 403", 0, 12).contains("wait an hour"));
        assert!(stopped_at(0, 6, "Could not resolve host: github.com", 0, 12).contains("resolve host"));
        assert!(!stopped_at(0, 28, "", 0, 12).contains("()"));
    }

    #[test]
    fn the_release_with_a_tag() {
        assert!(release(&json!([rel()]), "kit-v0.14.0").is_some());
        assert!(release(&json!([rel()]), "kit-v9").is_none());
    }
}

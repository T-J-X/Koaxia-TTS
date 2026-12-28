//! Native trial kits. The release has its own signed-off inputs, independent of the
//! two inventories in a download. Never take a destination path from the download.
//! A small update still describes every file. Only its two voice directories can
//! come from the previous install, after checking all their bytes again.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::rules::{file_sha256, sha256_from_text};

/// The preflight log identifies this kit format for support. The builder
/// also checks the complete line. Short individual options can disappear
/// into instructions when MSVC optimises the argument comparisons.
#[cfg(not(feature = "test-hooks"))]
pub const BUILD_ID: &str = "Koaxia native kit 1 | --install --server --voice-worker --backup-voice";
#[cfg(feature = "test-hooks")]
pub const BUILD_ID: &str = "Koaxia native test build | KAFKA_APP_TEST_";

pub const PARTS: &str = "native-files.sha256";
pub const SIZES: &str = "kit-manifest.txt";
pub const STAMP: &str = "kit-version.txt";
pub const VOICE: &str = "voices/sovits-v2pro/";
pub const BACKUP: &str = "piper/";
pub const APP: &str = "app/Koaxia TTS.exe";
pub const BRIDGE: &str = "bridge/dist/kafka_sapi.dll";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub size: u64,
    pub sha: String,
}

impl Part {
    /// The only directories absent from a small kit.
    pub fn reusable(&self) -> bool {
        self.name.starts_with(VOICE) || self.name.starts_with(BACKUP)
    }

    /// Relative name inside the installed folder. The lexicon, bridge and the
    /// version stamp have their own rules. Setup-only files do not get copied.
    pub fn destination(&self) -> Option<&str> {
        match self.name.as_str() {
            "install/Uninstall.cmd" => Some("Uninstall.cmd"),
            "install/tutorial.html" => Some("tutorial.html"),
            name if name.starts_with("install/assets/") => name.strip_prefix("install/"),
            name if name.starts_with("app/") => name.strip_prefix("app/"),
            name if self.reusable() || name.starts_with("phonemes/") || name.starts_with("notices/") => Some(name),
            _ => None,
        }
    }

    /// Compare again *after* copying to an administrator-only staging folder.
    pub fn verify(&self, path: &Path) -> Result<(), String> {
        if plain(path, false).is_some_and(|len| len == self.size)
            && file_sha256(path).is_ok_and(|hash| hash == self.sha)
        {
            return Ok(());
        }
        Err(format!(
            "{} is missing, linked or different from the checked kit.",
            self.name
        ))
    }
}

#[derive(Debug)]
pub struct Kit {
    pub parts: Vec<Part>,
    pub small: bool,
    pub manifest: String,
}

impl Kit {
    /// Allow for temporary files and runtime setup on top of the files being installed.
    /// A previous version's files remain in place until the update can take over.
    pub fn space_gb(&self) -> u64 {
        let bytes: u64 = self
            .parts
            .iter()
            .filter(|p| !self.small || !p.reusable())
            .map(|p| p.size)
            .sum();
        bytes.div_ceil(1 << 30) + 1
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    Bad(String),
    Full(String),
}

impl From<String> for Problem {
    fn from(value: String) -> Self {
        Self::Bad(value)
    }
}

// None means the file has to be built for this exact kit. Its hash must still
// agree with the manifest. Some files (eSpeak dictionaries) have no size pin.
type Expected = BTreeMap<String, Option<(String, Option<u64>)>>;

const QUALIFICATION_STAMP: &str = "v0.100.1\n";
const QUALIFICATION_STAMP_SHA: &str = "190E0F4F6ABEB34E7388BD7DAF75BB29B3AA8DEF6833A0E716C8AA0E7BB276A2";

fn qualification_stamp(version: &str) -> bool {
    version == QUALIFICATION_STAMP
}

fn expected() -> Expected {
    expected_for_profile(false)
}

fn expected_for_profile(qualification: bool) -> Expected {
    let mut files = Expected::new();
    for name in [
        STAMP,
        APP,
        "Install.cmd",
        "Install Kafka.cmd",
        "READ ME FIRST.txt",
        "install/Install.cmd",
        "install/install.ps1",
        "install/Uninstall.cmd",
        "install/setup-window.txt",
        "install/tutorial.html",
        "server/lexicon.txt",
        "bridge/dist/kafka_sapi.dll.sha256",
        "phonemes/COPYING",
        "piper/README.md",
        "phonemes/koaxia-phonemes.exe",
        "notices/Rust-library.html",
        "notices/Source.sha256",
    ] {
        files.insert(name.into(), None);
    }
    for (prefix, pins) in [
        (
            "install/assets/",
            include_str!("../../../../tools/kit-inputs/native-assets.sha256"),
        ),
        (
            VOICE,
            if qualification {
                include_str!("../../../../tools/kit-inputs/sovits-v2pro-beta-0.1.1-qualification.sha256")
            } else {
                include_str!("../../../../tools/kit-inputs/sovits-v2pro.sha256")
            },
        ),
        (
            "notices/",
            include_str!("../../../../tools/kit-inputs/native-terms.sha256"),
        ),
        ("", include_str!("../../../../tools/kit-inputs/native-backup.sha256")),
        ("", include_str!("../../../../tools/kit-inputs/kit-files.sha256")),
    ] {
        for line in pins.lines() {
            let mut fields = line.split_ascii_whitespace();
            let (Some(sha), Some(size), Some(name)) = (fields.next(), fields.next(), fields.next()) else {
                continue;
            };
            if prefix.is_empty()
                && !name.starts_with(BACKUP)
                && !name.starts_with("app/")
                && !name.starts_with("vcredist/")
            {
                continue;
            }
            let key = format!("{prefix}{name}");
            files.insert(key, Some((sha.to_ascii_uppercase(), size.parse().ok())));
        }
    }
    for line in include_str!("../../../../phonemes/native/data.sha256").lines() {
        if let Some((sha, name)) = line.split_once("  ") {
            files.insert(
                format!("phonemes/espeak-ng-data/{name}"),
                Some((sha.to_ascii_uppercase(), None)),
            );
        }
    }
    let bridge = include_str!("../../../../bridge/dist/kafka_sapi.dll.sha256");
    files.insert(
        BRIDGE.into(),
        Some((sha256_from_text(bridge).unwrap_or_default(), None)),
    );
    if qualification {
        // The selected inventory and canonical version stamp are inseparable.
        files.insert(
            STAMP.into(),
            Some((QUALIFICATION_STAMP_SHA.into(), Some(QUALIFICATION_STAMP.len() as u64))),
        );
    }
    files
}

/// Only names from this build can appear and each must appear once, in the
/// builder's byte order. In particular neither separators nor case can vary.
fn parse(manifest: &str, files: &Expected) -> Result<Vec<Part>, String> {
    let mut lines = manifest.lines();
    let mut parts = Vec::with_capacity(files.len());
    for (name, pin) in files {
        let bad = || format!("The native kit's inventory is wrong at {name}.");
        let line = lines.next().ok_or_else(bad)?;
        let (raw, rest) = line.split_once(' ').ok_or_else(bad)?;
        let (length, path) = rest.split_once(' ').ok_or_else(bad)?;
        let sha = sha256_from_text(raw).filter(|_| raw.len() == 64).ok_or_else(bad)?;
        let size = length.parse::<u64>().map_err(|_| bad())?;
        if path != name
            || size == 0
            || size > (2_u64 << 30)
            || size.to_string() != length
            || pin
                .as_ref()
                .is_some_and(|(hash, len)| *hash != sha || len.is_some_and(|n| n != size))
        {
            return Err(bad());
        }
        parts.push(Part {
            name: name.clone(),
            sha,
            size,
        });
    }
    if lines.next().is_some() {
        return Err("The native kit lists unexpected files.".into());
    }
    Ok(parts)
}

/// Reject junctions and other reparse points too, even when they look like directories.
fn plain(path: &Path, directory: bool) -> Option<u64> {
    let meta = fs::symlink_metadata(path).ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        if meta.file_attributes() & 0x400 != 0 {
            return None;
        }
    }
    (if directory { meta.is_dir() } else { meta.is_file() }).then_some(meta.len())
}

/// Check each component. Never call this with a relative name supplied by the player.
pub fn regular(root: &Path, name: &str) -> Result<PathBuf, String> {
    let mut path = root.to_path_buf();
    let bad = || format!("Cannot safely read {name}.");
    plain(&path, true).ok_or_else(bad)?;
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        if matches!(part, "" | "." | "..") || part.contains(['\\', ':']) {
            return Err(bad());
        }
        path.push(part);
        plain(&path, parts.peek().is_some()).ok_or_else(bad)?;
    }
    Ok(path)
}

fn text(root: &Path, name: &str) -> Result<String, String> {
    let path = regular(root, name)?;
    let bad = || format!("Cannot read the native kit's {name}.");
    if plain(&path, false).is_none_or(|n| n > 128 * 1024) {
        return Err(bad());
    }
    fs::read_to_string(path).map_err(|_| bad())
}

fn exact(root: &Path, required: &BTreeMap<String, u64>) -> Result<(), String> {
    // Walk only the known directories. A junction, unknown name, or extra
    // directory does not become an instruction to descend.
    let mut dirs = BTreeSet::from([String::new()]);
    for key in required.keys() {
        for (i, _) in key.match_indices('/') {
            dirs.insert(key[..i].to_owned());
        }
    }
    let bad = || "The native kit has unexpected or unreadable files. Unzip it in an empty folder.".to_string();
    for dir in &dirs {
        let here = root.join(dir);
        plain(&here, true).ok_or_else(bad)?;
        for entry in fs::read_dir(&here).map_err(|_| bad())? {
            let leaf = entry.map_err(|_| bad())?.file_name().into_string().map_err(|_| bad())?;
            let name = if dir.is_empty() { leaf } else { format!("{dir}/{leaf}") };
            if !required.contains_key(&name) && !dirs.contains(&name) {
                return Err(bad());
            }
        }
    }
    Ok(())
}

fn beta_stamp(version: &str) -> bool {
    let (major, minor, patch) = crate::version::parse_kit_version(version);
    major == 0 && minor >= 100 && minor % 100 == 0 && version == format!("v0.{minor}.{patch}\n")
}

fn completed_install(install: &Path, files: &Expected, qualification: bool) -> Result<(), String> {
    let version = text(install, STAMP)?;
    if qualification_stamp(&version) != qualification {
        // A voice inventory transition cannot reuse files via a small update.
        return Err("The previous Beta uses a different voice inventory.".into());
    }
    let old = parse(&text(install, PARTS)?, files)?;
    let stamp = old.iter().find(|p| p.name == STAMP).ok_or("Missing kit stamp.")?;
    if !beta_stamp(&version) {
        return Err("The last installation did not finish.".into());
    }
    stamp.verify(&regular(install, STAMP)?)?;
    match fs::symlink_metadata(install.join("server/kafka_server.py")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err("The previous server is still present or cannot be checked.".into()),
    }
}

fn check(root: &Path, install: &Path, small: bool, files: &Expected, qualification: bool) -> Result<Kit, Problem> {
    let manifest = text(root, PARTS)?;
    let parts = parse(&manifest, files)?;
    let version = text(root, STAMP)?;
    if !beta_stamp(&version) || qualification_stamp(&version) != qualification {
        return Err("The native kit version changed or needs a Beta version number."
            .to_string()
            .into());
    }
    if small {
        // The previous inventory, its own completed Beta stamp and the
        // reusable bytes must all agree before skipping a full install.
        completed_install(install, files, qualification)
            .map_err(|why| Problem::Full(format!("{why} This PC needs the full Beta kit.")))?;
    }
    let mut sizes = BTreeMap::from([(PARTS.to_owned(), manifest.len() as u64)]);
    for part in &parts {
        let reuse = small && part.reusable();
        let base = if reuse { install } else { root };
        if let Err(e) = regular(base, &part.name).and_then(|path| part.verify(&path)) {
            return Err(if reuse {
                Problem::Full(format!("{e} This PC needs the full kit."))
            } else {
                Problem::Bad(e)
            });
        }
        if !reuse {
            sizes.insert(part.name.clone(), part.size);
        }
    }
    let list = text(root, SIZES)?;
    let wanted: String = sizes.iter().map(|(name, len)| format!("{len} {name}\n")).collect();
    if list != wanted {
        return Err("The kit's two inventories disagree.".to_string().into());
    }
    sizes.insert(SIZES.to_string(), list.len() as u64);
    exact(root, &sizes)?;
    Ok(Kit { parts, small, manifest })
}

/// The updater has checked the archive against the release. Check the extracted
/// files and the shipped model and runtime pins before touching an earlier kit.
pub fn preflight(root: &Path, install: &Path, small: bool) -> Result<Kit, Problem> {
    let version = text(root, STAMP)?;
    if !beta_stamp(&version) {
        return Err("The native kit needs a Beta version number.".to_string().into());
    }
    let qualification = qualification_stamp(&version);
    check(
        root,
        install,
        small,
        &expected_for_profile(qualification),
        qualification,
    )
}

/// Quick estimate for the setup window. It does not authorize any changes.
/// The elevated installer always runs the full preflight, including hashes.
pub fn space_gb(root: &Path, small: bool) -> Option<u64> {
    let manifest = text(root, PARTS).ok()?;
    let version = text(root, STAMP).ok()?;
    if !beta_stamp(&version) {
        return None;
    }
    let parts = parse(&manifest, &expected_for_profile(qualification_stamp(&version))).ok()?;
    Some(Kit { parts, small, manifest }.space_gb())
}

/// Recognise a native installation even if its inventory was lost. An
/// interrupted Beta upgrade must never select the old recursive uninstall.
/// Extra voices alone in a working Alpha are not a native installation.
pub fn native_layout(root: &Path) -> bool {
    match fs::symlink_metadata(root.join(PARTS)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        _ => return true,
    }
    if let Ok(stamp) = text(root, STAMP) {
        let mut lines = stamp.lines();
        let version = match lines.next() {
            Some(crate::version::UNFINISHED) => lines.next(),
            first => first,
        };
        if version.is_some_and(|s| beta_stamp(&format!("{}\n", s.trim()))) {
            return true;
        }
    }
    regular(root, "server/kafka_server.py").is_err()
        && ["voices/sovits-v2pro/voice.json", "phonemes/koaxia-phonemes.exe"]
            .iter()
            .any(|name| regular(root, name).is_ok())
}

/// The installed manifest can decide ownership only for paths this build
/// already knows. Edited files, extra voice folders and links are preserved.
pub fn unchanged(root: &Path) -> Result<Vec<String>, String> {
    // Only an exact completed stamp, or the installer's exact interrupted
    // marker, can select qualification pins. A missing/unknown stamp retains
    // legacy behaviour and cannot authorize removal of the candidate voice.
    let qualification = text(root, STAMP).is_ok_and(|version| {
        qualification_stamp(&version) || version == format!("{}\r\nv0.100.1\r\n", crate::version::UNFINISHED)
    });
    unchanged_with(root, &expected_for_profile(qualification))
}

fn unchanged_with(root: &Path, files: &Expected) -> Result<Vec<String>, String> {
    let parts = parse(&text(root, PARTS)?, files)?;
    let mut owned = Vec::new();
    for part in parts {
        let paths = match part.name.as_str() {
            "server/lexicon.txt" => vec!["server/lexicon.txt", "server/lexicon.default.txt"],
            STAMP => vec![STAMP],
            _ => part.destination().into_iter().collect(),
        };
        for name in paths {
            if regular(root, name).and_then(|path| part.verify(&path)).is_ok() {
                owned.push(name.to_owned());
            }
        }
    }
    Ok(owned)
}

/// Names owned by the current kit. Never remove an entire voices directory.
pub fn installed_files() -> Vec<String> {
    let mut names: Vec<_> = expected()
        .into_keys()
        .filter_map(|name| {
            Part {
                name,
                sha: String::new(),
                size: 0,
            }
            .destination()
            .map(str::to_owned)
        })
        .collect();
    names.push(PARTS.to_owned());
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Trial {
        root: PathBuf,
        install: PathBuf,
        kit: PathBuf,
        pins: Expected,
    }

    impl Trial {
        fn new(label: &str, small: bool) -> Self {
            let root = std::env::temp_dir().join(format!("koaxia-{label}-{}", std::process::id()));
            fs::create_dir(&root).unwrap();
            let install = root.join("installed");
            let kit = root.join("kit");
            fs::create_dir(&install).unwrap();
            fs::create_dir(&kit).unwrap();
            let mut pins = Expected::new();
            let mut sizes = BTreeMap::new();
            let mut hashes = String::new();
            for (name, pin) in expected() {
                let bytes = if name == STAMP { "v0.100.0\n" } else { "public" };
                let len = bytes.len() as u64;
                let reuse = small && (name.starts_with(VOICE) || name.starts_with(BACKUP));
                let dest = if reuse { install.join(&name) } else { kit.join(&name) };
                fs::create_dir_all(dest.parent().unwrap()).unwrap();
                fs::write(&dest, bytes).unwrap();
                let sha = file_sha256(&dest).unwrap();
                hashes.push_str(&format!("{} {len} {name}\n", sha.to_lowercase()));
                if !reuse {
                    sizes.insert(name.clone(), len);
                }
                pins.insert(name, pin.map(|_| (sha, Some(len))));
            }
            sizes.insert(PARTS.to_string(), hashes.len() as u64);
            let list: String = sizes.into_iter().map(|(name, len)| format!("{len} {name}\n")).collect();
            fs::write(kit.join(SIZES), list).unwrap();
            fs::write(kit.join(PARTS), hashes).unwrap();
            Self {
                root,
                install,
                kit,
                pins,
            }
        }

        fn read(&self, small: bool) -> Result<Kit, Problem> {
            check(&self.kit, &self.install, small, &self.pins, false)
        }
    }

    impl Drop for Trial {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn the_native_release_identifies_its_own_command_protocol() {
        if cfg!(feature = "test-hooks") {
            assert!(BUILD_ID.contains("KAFKA_APP_TEST_"));
        } else {
            let (_, options) = BUILD_ID.split_once(" | ").unwrap();
            assert_eq!(
                options.split_whitespace().collect::<Vec<_>>(),
                [
                    "--install",
                    crate::launch::SERVER_ARG,
                    crate::launch::VOICE_WORKER_ARG,
                    crate::launch::BACKUP_VOICE_ARG,
                ]
            );
        }
    }

    #[test]
    fn current_pins_are_all_present_and_destinations_are_unique() {
        let files = expected();
        for (prefix, count) in [
            (VOICE, 20),
            (BACKUP, 3),
            ("phonemes/", 22),
            ("notices/", 28),
            ("app/", 4),
        ] {
            assert_eq!(
                files.keys().filter(|n| n.starts_with(prefix)).count(),
                count,
                "{prefix}"
            );
        }
        for name in [
            "vcredist/vc_redist.x64.exe",
            "app/DirectML.dll",
            "app/onnxruntime.dll",
            "voices/sovits-v2pro/voice.json",
            "piper/en_US-kafka-medium.onnx",
            BRIDGE,
        ] {
            assert!(files[name].as_ref().is_some_and(|(sha, _)| sha.len() == 64), "{name}");
        }
        let mut seen = BTreeSet::new();
        for name in installed_files() {
            assert!(seen.insert(name.to_ascii_lowercase()), "{name}");
            assert!(!name.contains("..") && !name.contains('\\') && !name.ends_with(".py"));
        }
        assert!(seen.contains("koaxia tts.exe") && seen.contains("uninstall.cmd"));
        assert!(seen.contains("tutorial.html") && seen.contains("assets/kafka_app.ico"));
        assert_eq!(seen.iter().filter(|name| name.starts_with("assets/")).count(), 36);
    }

    #[test]
    fn qualification_pins_are_exact_versioned_and_do_not_relax_legacy() {
        let legacy = expected();
        let candidate = expected_for_profile(true);
        assert_eq!(legacy.keys().collect::<Vec<_>>(), candidate.keys().collect::<Vec<_>>());
        let changed = legacy
            .iter()
            .filter(|(name, pin)| candidate.get(*name) != Some(*pin))
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(changed, [STAMP, "voices/sovits-v2pro/voice.json"]);
        assert_eq!(
            legacy["voices/sovits-v2pro/voice.json"],
            Some((
                "CA1780866A093927F5E9B21A38F6C99AECD290A375F0EBAA133AC91AE69B2905".to_ascii_uppercase(),
                Some(21848)
            ))
        );
        assert_eq!(
            candidate["voices/sovits-v2pro/voice.json"],
            Some((
                "82EC26E0E75C7D7E48F532C8572CEE5F9B861DEACB81D4915103C2EAADC05D5A".into(),
                Some(21840)
            ))
        );
        assert_eq!(candidate[STAMP], Some((QUALIFICATION_STAMP_SHA.into(), Some(9))));
        for version in [
            "v0.100.0\n",
            "v0.100.2\n",
            "v0.200.1\n",
            "v0.100.1",
            "v0.100.1\r\n",
            "beta-v0.1.1\n",
        ] {
            assert!(!qualification_stamp(version), "{version:?}");
        }
        assert!(qualification_stamp(QUALIFICATION_STAMP));
        let manifest = |files: &Expected| -> String {
            files
                .iter()
                .map(|(name, pin)| {
                    let (hash, size) = pin.clone().unwrap_or_else(|| ("A".repeat(64), Some(1)));
                    format!("{} {} {name}\n", hash.to_ascii_lowercase(), size.unwrap_or(1))
                })
                .collect()
        };
        let prior = manifest(&legacy);
        let trial = manifest(&candidate);
        assert!(parse(&prior, &legacy).is_ok());
        assert!(parse(&trial, &candidate).is_ok());
        assert!(parse(&trial, &legacy).is_err());
        assert!(parse(&prior, &candidate).is_err());
        let wrong_stamp = trial.replace(QUALIFICATION_STAMP_SHA.to_ascii_lowercase().as_str(), &"b".repeat(64));
        assert!(parse(&wrong_stamp, &candidate).is_err());
        let wrong_size = trial.replace(
            "21840 voices/sovits-v2pro/voice.json",
            "21841 voices/sovits-v2pro/voice.json",
        );
        assert!(parse(&wrong_size, &candidate).is_err());
        let t = Trial::new("qualification-stamp", false);
        fs::write(t.kit.join(STAMP), QUALIFICATION_STAMP).unwrap();
        assert!(matches!(t.read(false), Err(Problem::Bad(_))));
    }

    #[test]
    fn a_small_update_cannot_cross_the_qualification_inventory_boundary() {
        let t = Trial::new("qualification-boundary", true);
        let old = t.install.join(STAMP);
        fs::write(&old, QUALIFICATION_STAMP).unwrap();
        let sha = file_sha256(&old).unwrap().to_lowercase();
        let prior = fs::read_to_string(t.kit.join(PARTS)).unwrap();
        let prior = prior
            .lines()
            .map(|line| {
                if line.ends_with(STAMP) {
                    format!("{sha}{}\n", &line[64..])
                } else {
                    format!("{line}\n")
                }
            })
            .collect::<String>();
        fs::write(t.install.join(PARTS), prior).unwrap();
        assert!(matches!(t.read(true), Err(Problem::Full(_))));
    }

    #[test]
    fn full_kit_is_independent_of_the_previous_servers_state() {
        let t = Trial::new("full", false);
        fs::create_dir(t.install.join("server")).unwrap();
        fs::write(t.install.join("server/kafka_server.py"), "old").unwrap();
        let kit = t.read(false).unwrap();
        assert!(!kit.small);
        assert_eq!(kit.space_gb(), 2);
        assert!(super::super::rules::kit_version_text(&t.kit).is_ok());
        // A kit reported whole by the size list can still contain different bytes.
        let voice = t.kit.join("voices/sovits-v2pro/voice.json");
        fs::write(&voice, "change").unwrap();
        assert!(matches!(t.read(false), Err(Problem::Bad(_))));
        let forged = file_sha256(&voice).unwrap().to_lowercase();
        let manifest = kit
            .manifest
            .lines()
            .map(|s| {
                if s.ends_with("/voice.json") {
                    format!("{forged}{}\n", &s[64..])
                } else {
                    format!("{s}\n")
                }
            })
            .collect::<String>();
        fs::write(t.kit.join(PARTS), manifest).unwrap();
        assert!(t.read(false).is_err());
        assert_eq!(
            fs::read_to_string(t.install.join("server/kafka_server.py")).unwrap(),
            "old"
        );
    }

    #[test]
    fn the_old_stamp_must_match_its_own_inventory_not_the_new_version() {
        let t = Trial::new("advance", true);
        let old = t.install.join(STAMP);
        fs::write(&old, "v0.200.0\n").unwrap();
        let sha = file_sha256(&old).unwrap().to_lowercase();
        let prior = fs::read_to_string(t.kit.join(PARTS)).unwrap();
        let prior = prior
            .lines()
            .map(|line| {
                if line.ends_with(STAMP) {
                    format!("{sha}{}\n", &line[64..])
                } else {
                    format!("{line}\n")
                }
            })
            .collect::<String>();
        fs::write(t.install.join(PARTS), prior).unwrap();
        // Whether to offer an update is a separate release-order check.
        assert!(t.read(true).unwrap().small);
    }

    #[test]
    fn small_update_reuses_only_the_two_exact_voice_directories() {
        let t = Trial::new("small", true);
        assert!(matches!(t.read(true), Err(Problem::Full(_))));
        fs::write(t.install.join(PARTS), "truncated").unwrap();
        assert!(matches!(t.read(true), Err(Problem::Full(_))));
        fs::copy(t.kit.join(PARTS), t.install.join(PARTS)).unwrap();
        assert!(matches!(t.read(true), Err(Problem::Full(_))));
        for damaged in ["", "v0.13.8\n", "unfinished\nv0.100.0\n", "v0.100.1\n"] {
            fs::write(t.install.join(STAMP), damaged).unwrap();
            assert!(matches!(t.read(true), Err(Problem::Full(_))), "{damaged:?}");
        }
        fs::copy(t.kit.join(STAMP), t.install.join(STAMP)).unwrap();
        fs::create_dir(t.install.join("server")).unwrap();
        let script = t.install.join("server/kafka_server.py");
        fs::write(&script, "Alpha").unwrap();
        assert!(matches!(t.read(true), Err(Problem::Full(_))));
        fs::remove_file(script).unwrap();
        assert!(t.read(true).unwrap().small);
        for rel in ["voices/sovits-v2pro/voice.json", "piper/en_US-kafka-medium.onnx"] {
            let path = t.install.join(rel);
            fs::write(&path, "change").unwrap();
            assert!(matches!(t.read(true), Err(Problem::Full(_))));
            fs::remove_file(&path).unwrap();
            assert!(matches!(t.read(true), Err(Problem::Full(_))));
            fs::write(&path, "public").unwrap();
        }
        assert!(t.read(false).is_err());
        assert!(t.read(true).is_ok());
    }

    #[test]
    fn extra_payloads_unknown_paths_and_incomplete_inventories_are_not_kits() {
        let t = Trial::new("unexpected", false);
        let kit = t.read(false).unwrap();
        for extra in [
            "python.exe",
            "server/kafka_server.py",
            "app/injected.dll",
            "voices/other.onnx",
        ] {
            fs::write(t.kit.join(extra), "file").unwrap();
            assert!(t.read(false).is_err(), "{extra}");
            fs::remove_file(t.kit.join(extra)).unwrap();
        }
        for path in [
            "../x",
            "app/../x",
            "app/x:stream",
            "other",
            "APP/Koaxia TTS.exe",
            r"bad\path",
        ] {
            assert!(parse(&kit.manifest.replace(APP, path), &t.pins).is_err());
        }
        assert!(parse(&(kit.manifest.clone() + &kit.manifest), &t.pins).is_err());
        assert!(parse(&kit.manifest[1..], &t.pins).is_err());
        fs::write(t.kit.join(SIZES), "1 wrong\n").unwrap();
        assert!(t.read(false).is_err());
        fs::remove_file(t.kit.join(SIZES)).unwrap();
        assert_eq!(super::super::rules::kit_version_text(&t.kit), Err(SIZES));
    }

    #[test]
    fn a_missing_or_broken_native_inventory_never_selects_recursive_removal() {
        let t = Trial::new("lost-inventory", false);
        let root = &t.install;
        fs::create_dir_all(root.join("server")).unwrap();
        let launcher = root.join("server/kafka_server.py");
        fs::write(&launcher, "alpha").unwrap();
        fs::create_dir_all(root.join(VOICE)).unwrap();
        fs::write(root.join(VOICE).join("voice.json"), "mine").unwrap();
        fs::write(root.join(STAMP), "v0.14.0\n").unwrap();
        assert!(!native_layout(root));
        for stamp in ["v0.100.0\n", "unfinished\r\nv0.100.1\r\n"] {
            fs::write(root.join(STAMP), stamp).unwrap();
            assert!(native_layout(root));
            assert!(unchanged(root).is_err());
        }
        fs::remove_file(root.join(STAMP)).unwrap();
        fs::write(root.join(PARTS), "damaged").unwrap();
        assert!(native_layout(root));
        assert!(unchanged(root).is_err());
        fs::remove_file(root.join(PARTS)).unwrap();
        fs::remove_file(launcher).unwrap();
        assert!(native_layout(root));
        assert!(unchanged(root).is_err());
    }

    #[test]
    fn removal_checks_the_actual_content_of_installed_files() {
        let t = Trial::new("keep-voices", false);
        let kit = t.read(false).unwrap();
        for part in &kit.parts {
            if let Some(name) = part.destination() {
                let dest = t.install.join(name);
                fs::create_dir_all(dest.parent().unwrap()).unwrap();
                fs::copy(t.kit.join(&part.name), dest).unwrap();
            }
        }
        fs::write(t.install.join(PARTS), kit.manifest).unwrap();
        fs::create_dir_all(t.install.join("voices/player")).unwrap();
        fs::write(t.install.join("voices/player/voice.json"), "mine").unwrap();
        let rel = "voices/sovits-v2pro/voice.json";
        let owned = || unchanged_with(&t.install, &t.pins).unwrap();
        assert!(owned().iter().any(|name| name == rel));
        fs::write(t.install.join(rel), "custom").unwrap();
        assert!(!owned().iter().any(|name| name == rel || name.contains("player")));
        fs::write(t.install.join(PARTS), "outside").unwrap();
        assert!(unchanged(&t.install).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn no_links_on_the_way_to_new_or_reused_files() {
        use std::os::unix::fs::symlink;
        for small in [true, false] {
            let t = Trial::new("linked", small);
            fs::copy(t.kit.join(PARTS), t.install.join(PARTS)).unwrap();
            fs::copy(t.kit.join(STAMP), t.install.join(STAMP)).unwrap();
            t.read(small).unwrap();
            let root = if small { &t.install } else { &t.kit };
            let other = t.root.join("elsewhere");
            fs::rename(root.join("voices"), &other).unwrap();
            symlink(&other, root.join("voices")).unwrap();
            assert!(t.read(small).is_err());
            assert!(other.join("sovits-v2pro/voice.json").exists());
        }
    }
}

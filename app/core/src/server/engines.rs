//! Engines added by hand (`docs/ADD_AN_ENGINE.md`): a port of `server/kafkatts/engines.py`, the part the
//! supervisor needs. Each folder under `<server>/engines/` with a good `engine.json` is an engine; an enabled one
//! (`"enabled": true`, or its id in `KAFKA_TTS_ENABLE_ENGINES`) is listed in `GET /models` after the curated
//! models, and picking it restarts the worker with `--backend <id> --checkpoint <its weights folder>`. The worker
//! (Python, the same for both supervisors) imports the engine's code; the supervisor never runs it.
//!
//! The checks and the words are the Python module's, so both supervisors list the same engines. A broken
//! `engine.json` is skipped with a warning; it never stops the server.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

/// Comma-separated engine ids to list even when their `engine.json` says `"enabled": false`.
pub const ENABLE_ENV: &str = "KAFKA_TTS_ENABLE_ENGINES";
/// Ids an engine cannot take: the curated models' ids and backends, the model this exe speaks with itself, and the
/// Hugging Face prefix.
const RESERVED: [&str; 8] = [
    "hf",
    "luxtts",
    "piper",
    "qwen",
    "qwen-0.6b",
    "qwen-1.7b",
    super::cli::SOVITS,
    "stub",
];

/// What `"text_rules"` may name (`TEXT_RULES` in engines.py and textnorm.py). The worker applies them; the
/// supervisor only checks them, so both supervisors list the same engines.
const TEXT_RULES: [&str; 3] = ["initials", "plain_punctuation", "split_at_periods"];

#[derive(Debug, Clone, PartialEq)]
pub struct Engine {
    pub id: String,
    pub name: String,
    pub badge: String,
    pub tagline: String,
    pub size_gb: f64,
    pub vram_gb: f64,
    pub speed_hint: String,
    pub folder: PathBuf,
    pub weights: PathBuf,
    pub required_files: Vec<String>,
    pub enabled: bool,
}

impl Engine {
    /// Every file of `required_files` is in the weights folder.
    pub fn is_installed(&self) -> bool {
        self.weights.is_dir() && self.required_files.iter().all(|f| self.weights.join(f).is_file())
    }
}

fn valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    id.len() <= 40
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && !RESERVED.contains(&id)
}

fn valid_module(m: &str) -> bool {
    let mut chars = m.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn text(raw: &Value, key: &str, default: Option<&str>) -> Result<String, String> {
    match raw.get(key) {
        None => default.map(str::to_string).ok_or_else(|| format!("{key} must be text")),
        Some(Value::String(s)) if default.is_some() || !s.trim().is_empty() => Ok(s.trim().to_string()),
        Some(_) => Err(format!("{key} must be text")),
    }
}

fn number(raw: &Value, key: &str) -> Result<f64, String> {
    match raw.get(key) {
        None => Ok(0.0),
        Some(Value::Number(n)) => n
            .as_f64()
            .filter(|v| *v >= 0.0)
            .ok_or_else(|| format!("{key} must be a number of at least 0")),
        Some(_) => Err(format!("{key} must be a number of at least 0")),
    }
}

fn relative_files(raw: &Value, key: &str) -> Result<Vec<String>, String> {
    let Some(value) = raw.get(key) else {
        return Ok(Vec::new());
    };
    let items = value
        .as_array()
        .ok_or_else(|| format!("{key} must be a list of paths"))?;
    items
        .iter()
        .map(|v| {
            let s = v
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| format!("{key} must be a list of paths"))?;
            let inside = Path::new(s)
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
            if inside {
                Ok(s.to_string())
            } else {
                Err(format!("{key}: {s:?} must stay inside its folder"))
            }
        })
        .collect()
}

/// One `engine.json`, checked as `parse_engine` in engines.py does.
pub fn parse_engine(folder: &Path, raw: &Value, enabled_by_env: &HashSet<String>) -> Result<Engine, String> {
    if !raw.is_object() {
        return Err("engine.json must hold an object".into());
    }
    let id = text(raw, "id", None)?;
    if !valid_id(&id) {
        return Err(format!(
            "id {id:?}: lower case letters, digits, - and _, and not one of {RESERVED:?}"
        ));
    }
    let module = text(raw, "module", None)?;
    if !valid_module(&module) || !folder.join(format!("{module}.py")).is_file() {
        return Err(format!("module {module:?}: no {module}.py in {}", folder.display()));
    }
    text(raw, "class", None)?;
    let weights = PathBuf::from(text(raw, "weights", Some("."))?);
    let weights = if weights.is_absolute() {
        weights
    } else {
        folder.join(weights)
    };
    relative_files(raw, "paths")?;
    let enabled = match raw.get("enabled") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("enabled must be true or false".into()),
    };
    let rules_ok = match raw.get("text_rules") {
        None => true,
        Some(Value::Array(rules)) => rules
            .iter()
            .all(|r| r.as_str().is_some_and(|r| TEXT_RULES.contains(&r))),
        Some(_) => false,
    };
    if !rules_ok {
        return Err(format!("text_rules must be a list of: {}", TEXT_RULES.join(", ")));
    }
    if !matches!(text(raw, "prosody", Some("clone"))?.as_str(), "clone" | "plain") {
        return Err("prosody must be clone or plain".into());
    }
    if let Some(lexicon) = raw.get("lexicon") {
        relative_files(&serde_json::json!({ "lexicon": [lexicon] }), "lexicon")?;
    }
    Ok(Engine {
        enabled: enabled || enabled_by_env.contains(&id),
        name: text(raw, "name", None)?,
        badge: text(raw, "badge", Some("ADDED ENGINE"))?,
        tagline: text(raw, "tagline", Some(""))?,
        size_gb: number(raw, "size_gb")?,
        vram_gb: number(raw, "vram_gb")?,
        speed_hint: text(raw, "speed_hint", Some(""))?,
        folder: folder.to_path_buf(),
        weights,
        required_files: relative_files(raw, "required_files")?,
        id,
    })
}

/// The ids `KAFKA_TTS_ENABLE_ENGINES` names.
pub fn enabled_by_env(value: Option<&str>) -> HashSet<String> {
    value
        .unwrap_or("")
        .split(',')
        .map(|v| v.trim().to_lowercase())
        .filter(|v| !v.is_empty())
        .collect()
}

/// Every engine folder under `root` with a good `engine.json`, in folder-name order; a bad one is reported to
/// `warn` and skipped, and an id already taken by an earlier folder too.
pub fn all_engines(root: &Path, by_env: &HashSet<String>, warn: &mut dyn FnMut(String)) -> Vec<Engine> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    folders.sort();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for folder in folders {
        let manifest = folder.join("engine.json");
        if !manifest.is_file() {
            continue;
        }
        let parsed = fs::read_to_string(&manifest)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).map_err(|e| e.to_string()))
            .and_then(|raw| parse_engine(&folder, &raw, by_env));
        match parsed {
            Ok(engine) if seen.insert(engine.id.clone()) => out.push(engine),
            Ok(engine) => warn(format!(
                "engine {} skipped: id {:?} is taken",
                manifest.display(),
                engine.id
            )),
            Err(why) => warn(format!("engine {} skipped: {why}", manifest.display())),
        }
    }
    out
}

/// The engines the server lists and can switch to (`KAFKA_TTS_ENABLE_ENGINES` read now); a skipped one is
/// reported to `warn` (the supervisor's log, as engines.py logs to server.log).
pub fn enabled_engines(root: &Path, warn: &mut dyn FnMut(String)) -> Vec<Engine> {
    let by_env = enabled_by_env(std::env::var(ENABLE_ENV).ok().as_deref());
    all_engines(root, &by_env, warn)
        .into_iter()
        .filter(|e| e.enabled)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TONE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../server/engines");

    fn write_engine(root: &Path, folder: &str, manifest: &str) {
        let d = root.join(folder);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("engine.json"), manifest).unwrap();
        fs::write(d.join("demo_backend.py"), "").unwrap();
    }

    fn good(extra: Value) -> String {
        let mut v = json!({"id": "demo", "name": "Demo", "module": "demo_backend", "class": "DemoBackend"});
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v.to_string()
    }

    #[test]
    fn the_stand_in_ships_turned_off() {
        let none = HashSet::new();
        let all = all_engines(Path::new(TONE), &none, &mut |w| panic!("{w}"));
        assert_eq!(all.len(), 1);
        let tone = &all[0];
        assert_eq!(
            (tone.id.as_str(), tone.name.as_str(), tone.enabled),
            ("tone", "Stand-in tone", false)
        );
        assert!(tone.is_installed());
        let on = all_engines(Path::new(TONE), &enabled_by_env(Some(" Tone ,x")), &mut |w| {
            panic!("{w}")
        });
        assert!(on[0].enabled);
    }

    #[test]
    fn a_bad_engine_json_is_skipped_with_the_python_words() {
        let tmp = std::env::temp_dir().join(format!("kafka-engines-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        write_engine(&tmp, "a", &good(json!({"enabled": true})));
        write_engine(&tmp, "b", "{ not json");
        write_engine(&tmp, "c", &good(json!({"id": "qwen"})));
        write_engine(&tmp, "c2", &good(json!({"id": "sovits-v2pro"})));
        write_engine(&tmp, "d", &good(json!({"id": "Bad Id"})));
        write_engine(&tmp, "e", &good(json!({"module": "missing"})));
        write_engine(&tmp, "f", &good(json!({"paths": ["../outside"]})));
        write_engine(&tmp, "g", &good(json!({})));
        write_engine(&tmp, "h", &good(json!({"id": "other", "vram_gb": -1})));
        write_engine(
            &tmp,
            "i",
            &good(json!({"id": "i", "text_rules": ["initials", "shout"]})),
        );
        write_engine(&tmp, "j", &good(json!({"id": "j", "prosody": "loud"})));
        write_engine(&tmp, "k", &good(json!({"id": "k", "lexicon": "../lexicon.txt"})));
        write_engine(
            &tmp,
            "l",
            &good(
                json!({"id": "l", "text_rules": ["initials", "plain_punctuation", "split_at_periods"],
                         "prosody": "plain", "lexicon": "words.txt", "enabled": true}),
            ),
        );
        let mut warnings = Vec::new();
        let all = all_engines(&tmp, &HashSet::new(), &mut |w| warnings.push(w));
        fs::remove_dir_all(&tmp).unwrap();
        assert_eq!(all.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["demo", "l"]);
        assert_eq!((all[0].badge.as_str(), all[0].enabled), ("ADDED ENGINE", true));
        assert_eq!(warnings.len(), 11, "{warnings:#?}");
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("text_rules must be a list of: initials, plain_punctuation, split_at_periods"))
        );
        assert!(warnings.iter().any(|w| w.contains("prosody must be clone or plain")));
        assert!(warnings.iter().any(|w| w.contains("id \"demo\" is taken")));
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("vram_gb must be a number of at least 0"))
        );
        assert!(warnings.iter().any(|w| w.contains("must stay inside its folder")));
    }
}

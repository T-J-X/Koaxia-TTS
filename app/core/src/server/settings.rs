//! The voice settings the supervisor keeps (`voice-settings.json` next to the logs): a port of the parts of
//! `server/kafkatts/backends.py` the supervisor uses (the presets' names, the defaults, load and save).

use std::path::Path;

use super::pyjson::Json;

pub const DEFAULT_CONSISTENCY: &str = "consistent";
pub const DEFAULT_SEED: i64 = 1234;
/// Free the GPU after this long without a line, when nobody chose otherwise: only for a model that holds GPU
/// memory worth freeing (Qwen3-TTS); LuxTTS and anything else stays loaded.
pub const GPU_IDLE_UNLOAD_MINUTES: f64 = 10.0;
/// The presets, in the order the app lists them (`CONSISTENCY_PRESET_ORDER`). Their sampling values are the
/// worker's business.
pub const CONSISTENCY_PRESET_ORDER: [&str; 3] = ["deterministic", "consistent", "expressive"];
pub const FILE_NAME: &str = "voice-settings.json";

pub fn is_preset(name: &str) -> bool {
    CONSISTENCY_PRESET_ORDER.contains(&name)
}

/// `default_idle_unload_minutes`: 10 for Qwen3-TTS ("qwen"), off for anything else. SoVITS has 10 as well, until it is
/// known to run on the processor (`voice_worker`).
pub fn default_idle_unload_minutes(backend: &str) -> f64 {
    if ["qwen", super::cli::SOVITS].contains(&backend.trim().to_lowercase().as_str()) {
        GPU_IDLE_UNLOAD_MINUTES
    } else {
        0.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct VoiceSettings {
    pub consistency: String,
    pub seed: i64,
    /// None when none was ever chosen: then each model gets its own default.
    pub idle_unload_minutes: Option<f64>,
}

/// `load_voice_settings`: the file, with defaults for what it lacks or what cannot be read.
pub fn load(state_dir: &Path) -> VoiceSettings {
    let mut out = VoiceSettings {
        consistency: DEFAULT_CONSISTENCY.into(),
        seed: DEFAULT_SEED,
        idle_unload_minutes: None,
    };
    let Ok(raw) = std::fs::read(state_dir.join(FILE_NAME)) else {
        return out;
    };
    let Ok(data) = Json::parse(String::from_utf8_lossy(&raw).trim_start_matches('\u{feff}')) else {
        return out;
    };
    if data.as_object().is_none() {
        return out;
    }
    // As Python: the first value that cannot be read ends the reading, keeping what was read before it.
    let cand = data
        .get("consistency")
        .filter(|v| v.truthy())
        .map(Json::py_str)
        .unwrap_or_default();
    let cand = cand.trim().to_lowercase();
    if is_preset(&cand) {
        out.consistency = cand;
    }
    if let Some(seed) = data.get_some("seed") {
        match seed.py_int() {
            Some(s) => out.seed = s,
            None => return out,
        }
    }
    if let Some(idle) = data.get_some("idle_unload_minutes") {
        match idle.py_float() {
            Some(v) if v >= 0.0 => out.idle_unload_minutes = Some(v),
            _ => return out,
        }
    }
    out
}

/// `save_voice_settings`: writes the file (through a `.tmp`), keeping an earlier idle choice when none is
/// given now. A folder that cannot be written is not an error.
pub fn save(state_dir: &Path, consistency: &str, seed: i64, idle_unload_minutes: Option<f64>) {
    let idle = idle_unload_minutes.or_else(|| load(state_dir).idle_unload_minutes);
    let mut payload = Json::obj().with("consistency", consistency).with("seed", seed);
    if let Some(v) = idle {
        payload.set("idle_unload_minutes", Json::Float(v));
    }
    let _ = std::fs::create_dir_all(state_dir);
    let path = state_dir.join(FILE_NAME);
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, payload.dumps_indented()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_and_save_as_backends_py() {
        let dir = std::env::temp_dir().join(format!("kafka-vs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            load(&dir),
            VoiceSettings {
                consistency: "consistent".into(),
                seed: 1234,
                idle_unload_minutes: None
            }
        );
        save(&dir, "expressive", 7, None);
        let text = std::fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert_eq!(text, "{\n  \"consistency\": \"expressive\",\n  \"seed\": 7\n}");
        save(&dir, "expressive", 7, Some(3.0));
        save(&dir, "deterministic", 8, None); // an earlier idle choice is kept
        assert_eq!(
            load(&dir),
            VoiceSettings {
                consistency: "deterministic".into(),
                seed: 8,
                idle_unload_minutes: Some(3.0)
            }
        );
        std::fs::write(
            dir.join(FILE_NAME),
            r#"{"consistency": " Expressive ", "seed": "x", "idle_unload_minutes": 2}"#,
        )
        .unwrap();
        let v = load(&dir);
        assert_eq!(
            (v.consistency.as_str(), v.seed, v.idle_unload_minutes),
            ("expressive", 1234, None)
        );
        std::fs::write(dir.join(FILE_NAME), r#"{"seed": 5, "idle_unload_minutes": -1}"#).unwrap();
        assert_eq!(load(&dir).idle_unload_minutes, None);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(default_idle_unload_minutes(" Qwen "), 10.0);
        assert_eq!(default_idle_unload_minutes("sovits-v2pro"), 10.0);
        assert_eq!(default_idle_unload_minutes("luxtts"), 0.0);
    }
}

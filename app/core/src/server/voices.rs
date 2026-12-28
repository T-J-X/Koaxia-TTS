//! The player's own trained voices: one folder each in "Koaxia voices" in their user folder, where the starter pack
//! (`tools/sovits_pack.ps1`) puts a finished one. No update and no uninstall touches that folder, and nothing in it is
//! run. The folder's name is what the page calls the voice. It can hold part of a file's name of the player's, so
//! everything else (logs, `/health`, the saved choice) has the id only.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::cli::SOVITS;
use super::models::ModelSpec;

/// The folder in the user's own folder.
pub const FOLDER: &str = "Koaxia voices";
/// Written last, so a folder without it is a voice still being made, or no voice ("Listen", "Measured").
const CONFIG: &str = "sovits-onnx.json";
/// The voice itself, made from her clips.
const VOICE: &str = "voice.json";

/// Whether this build can speak with the voice in a folder. `app/core` knows no ONNX Runtime, so the exe hands it
/// `kafka_sovits::onnx_status`.
pub type VoiceCheck = fn(&Path) -> bool;

/// The installed voice uses the same export as the player's own voices. It keeps the plain id even
/// while its files are missing, so the card can explain how to repair the kit.
pub(super) fn public_voice(folder: &Path) -> ModelSpec {
    ModelSpec {
        badge: "INCLUDED".into(),
        tagline: "Included with Koaxia TTS. Runs on your graphics card or processor.".into(),
        repo: PUBLIC_REPO.into(),
        required_files: vec![CONFIG.into(), VOICE.into()],
        ..ModelSpec::own_voice(folder, SOVITS)
    }
}

/// A local identifier for the Models page, like the personal voices' names under `voices/`.
pub(super) const PUBLIC_REPO: &str = "kit/sovits-v2pro";

/// Finds the player's own voices.
#[derive(Debug, Clone)]
pub struct OwnVoices {
    root: Option<PathBuf>,
    check: VoiceCheck,
    /// The test hook's one voice, which hums: under the plain id, and never checked.
    stub: Option<PathBuf>,
}

impl OwnVoices {
    /// Those of the user this process runs as.
    pub fn of_this_user(check: VoiceCheck) -> OwnVoices {
        OwnVoices {
            root: crate::paths::home_dir().map(|home| home.join(FOLDER)),
            check,
            stub: super::hooks::test_env("KAFKA_TTS_TEST_VOICE").map(PathBuf::from),
        }
    }

    pub fn none() -> OwnVoices {
        OwnVoices {
            root: None,
            check: |_| false,
            stub: None,
        }
    }

    /// The plain id belongs to the included voice in a kit without Python. A test hook must never
    /// replace it or exempt its folder from the voice check.
    pub(super) fn without_stub(mut self) -> Self {
        self.stub = None;
        self
    }

    #[cfg(test)]
    pub(crate) fn in_folder(root: &Path, check: VoiceCheck) -> OwnVoices {
        OwnVoices {
            root: Some(root.to_path_buf()),
            check,
            stub: None,
        }
    }

    /// One model for each voice, by name, looked up again on every call. It reads no file: [`Self::is_whole`] does.
    pub fn specs(&self) -> Vec<ModelSpec> {
        let stub = self.stub.iter().map(|folder| ModelSpec::own_voice(folder, SOVITS));
        let entries = self.root.as_ref().and_then(|root| std::fs::read_dir(root).ok());
        let mut found: Vec<(String, PathBuf)> = entries
            .into_iter()
            .flatten()
            .flatten()
            // A name that is no text could not be handed to the voice worker.
            .filter_map(|entry| Some((entry.file_name().to_str()?.to_lowercase(), entry.path())))
            .filter(|(_, folder)| folder.join(CONFIG).is_file())
            .collect();
        found.sort();
        stub.chain(found.iter().map(|(name, folder)| ModelSpec {
            required_files: vec![CONFIG.into(), VOICE.into()],
            ..ModelSpec::own_voice(folder, &id_of(folder, name))
        }))
        .collect()
    }

    /// Reads the files of an included or personal voice to check this build can speak with it.
    pub fn is_whole(&self, spec: &ModelSpec) -> bool {
        let Some(folder) = &spec.engine else {
            return false;
        };
        self.stub.as_ref() == Some(folder)
            || (spec.required_files.iter().all(|f| folder.join(f).is_file()) && (self.check)(folder))
    }
}

/// The same after every restart, and it does not give the name away: the whole path is hashed, not only the name.
/// Windows takes "Hers" and "hers" for one folder, so they are one voice.
fn id_of(folder: &Path, name: &str) -> String {
    let parent = folder.parent().unwrap_or(folder).to_string_lossy().to_lowercase();
    let hash = Sha256::digest(format!("{parent}\n{name}"));
    let short: String = hash.iter().take(6).map(|b| format!("{b:02x}")).collect();
    format!("{SOVITS}:{short}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::models::ModelManager;
    use crate::server::pyjson::Json;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("koaxia-voices-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn voice(root: &Path, name: &str, files: &[&str]) {
        std::fs::create_dir_all(root.join(name)).unwrap();
        for file in files {
            std::fs::write(root.join(name).join(file), "{}").unwrap();
        }
    }

    #[test]
    fn native_reserves_the_plain_id_and_checks_the_kit_even_with_a_test_hook() {
        let dir = folder("native-stub");
        let public = dir.join("voices").join(SOVITS);
        voice(&dir.join("voices"), SOVITS, &[CONFIG, VOICE]);
        let mut voices = OwnVoices::in_folder(&dir.join(FOLDER), |_| false);
        voices.stub = Some(public.clone());
        let alpha = ModelManager::new(&dir.join("state"), None, None).with_voices(voices.clone());
        let stub = alpha.resolve_spec_by_id(SOVITS).unwrap();
        assert!(alpha.check_activatable(&stub).0);
        let native = ModelManager::native(&dir.join("state"), &public, voices.clone()).with_voices(voices);
        assert_eq!(native.listed().len(), 1);
        let included = native.resolve_spec_by_id(" SOVITS-V2PRO ").unwrap();
        assert_eq!(included.badge, "INCLUDED");
        assert_eq!(native.resolve_path(&stub), None);
        assert!(!native.check_activatable(&included).0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_is_a_voice_once_its_config_is_there() {
        let dir = folder("which");
        let voices = OwnVoices::in_folder(&dir.join(FOLDER), |_| true);
        assert!(voices.specs().is_empty(), "no folder at all");
        voice(&dir.join(FOLDER), "Listen", &["Hers.wav"]);
        voice(&dir.join(FOLDER), "Half made", &["voice.json", "vits.onnx"]);
        std::fs::write(dir.join(FOLDER).join("choices.json"), "{}").unwrap();
        assert!(voices.specs().is_empty(), "the starter pack's own folders");
        voice(&dir.join(FOLDER), "hers", &[CONFIG, VOICE]);
        voice(&dir.join(FOLDER), "Another", &[CONFIG, VOICE]);
        let labels: Vec<String> = voices.specs().iter().map(ModelSpec::label).collect();
        assert_eq!(labels, ["Another", "hers"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_name_is_on_the_card_and_nowhere_else() {
        let dir = folder("name");
        voice(&dir, "Secret-e8", &[CONFIG, VOICE]);
        let mm = ModelManager::new(&dir.join("state"), None, None).with_voices(OwnVoices::in_folder(&dir, |_| true));
        let spec = mm.listed().pop().unwrap();
        assert!(spec.id.starts_with("sovits-v2pro:") && crate::models::clean_id(&spec.id).is_some());
        for text in [&spec.id, &spec.name, &spec.repo, &spec.folder_name, &spec.tagline] {
            assert!(!text.to_lowercase().contains("secret"), "{text}");
        }
        assert!(!spec.place(&dir.join("Secret-e8")).to_lowercase().contains("secret"));
        let row = mm.list_models().pop().unwrap();
        assert_eq!(row.get("name").and_then(|n| n.as_str()), Some("Secret-e8"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// B4.2: it can be picked and stays picked after a restart.
    #[test]
    fn a_picked_voice_stays_picked() {
        let dir = folder("picked");
        let (root, state) = (dir.join(FOLDER), dir.join("state"));
        voice(&root, "One", &[CONFIG, VOICE]);
        voice(&root, "Two", &[CONFIG, VOICE]);
        let start = |check| ModelManager::new(&state, None, None).with_voices(OwnVoices::in_folder(&root, check));
        let mm = start(|_| true);
        let two = mm.listed().pop().unwrap();
        assert_eq!(mm.check_activatable(&two), (true, String::new()));
        assert!(!mm.is_user_deletable(&two) && !mm.delete_model(&two.id).0);
        assert!(!mm.start_download(two.clone(), None).0);
        mm.save_active_id(&two.id);
        // Another voice beside it changes nothing.
        voice(&root, "A new one", &[CONFIG, VOICE]);
        let again = start(|_| true);
        assert_eq!(again.active_id(), two.id);
        assert_eq!(
            again.active_checkpoint_and_backend(),
            (root.join("Two").to_string_lossy().into_owned(), SOVITS.to_string())
        );
        // Made again by the starter pack while the server runs: it is still the one that speaks.
        std::fs::remove_file(root.join("Two").join(CONFIG)).unwrap();
        let spec = again.active_spec();
        assert_eq!((spec.id.as_str(), spec.backend.as_str()), (two.id.as_str(), SOVITS));
        assert_eq!(again.resolve_path(&spec), None);
        // Taken away, the kit's model speaks after a restart.
        std::fs::remove_dir_all(root.join("Two")).unwrap();
        assert_eq!(start(|_| true).active_id(), "qwen-1.7b");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_voice_this_build_cannot_speak_with_cannot_be_picked() {
        let dir = folder("broken");
        voice(&dir, "Old", &[CONFIG, VOICE]);
        voice(&dir, "Without its voice", &[CONFIG]);
        let mm = ModelManager::new(&dir.join("state"), None, None)
            .with_voices(OwnVoices::in_folder(&dir, |f| !f.ends_with("Old")));
        for row in mm.list_models().iter().rev().take(2) {
            assert_eq!(row.get("installed"), Some(&Json::Bool(false)));
            assert_eq!(
                row.get("download_error").and_then(|v| v.as_str()),
                Some(super::super::models::VOICE_NOT_WHOLE)
            );
            assert_eq!(row.get("can_delete"), Some(&Json::Bool(false)));
            let spec = mm
                .resolve_spec_by_id(row.get("id").and_then(|v| v.as_str()).unwrap())
                .unwrap();
            assert!(!mm.check_activatable(&spec).0);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

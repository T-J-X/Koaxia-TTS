use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

// A real file of the Alpha, with its actual digest. No special model or bypass for a test build.
const TOKENIZER: &[u8] = br#"{"framework": "pytorch", "task": "feature-extraction", "allow_remote": true}"#;
const CONFIG: &str = "speech_tokenizer/configuration.json";

struct Install(PathBuf);

fn put(path: &Path, bytes: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

impl Install {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "Alpha cleanup 音 {}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let install = Self(root);
        let dir = install.dir();
        for file in [
            APP_EXE,
            BRIDGE,
            "venv/Scripts/python.exe",
            "venv/Scripts/pythonw.exe",
            "python/python.exe",
        ] {
            put(&dir.join(file), "program");
        }
        put(&dir.join("kit-version.txt"), "kit-v0.13.6");
        put(&dir.join("venv/.kafka-ok"), "installed yesterday, kit kit-v0.13.6");
        put(&dir.join("venv/Lib/site-packages/torch/lib.dll"), "torch");
        put(&dir.join("venv/Lib/site-packages/torch/load.py"), "module");
        put(
            &dir.join("venv/Lib/site-packages/torch/__pycache__/load.cpython-312.pyc"),
            "cache",
        );
        put(&dir.join("venv/Scripts/torchrun.exe"), "program");
        put(
            &dir.join("venv/Lib/site-packages/torch-2.9.1+cu128.dist-info/RECORD"),
            "torch/lib.dll,,5\ntorch/load.py,,6\n../../Scripts/torchrun.exe,,7\ntorch-2.9.1+cu128.dist-info/RECORD,,\n",
        );
        put(
            &dir.join("venv/pyvenv.cfg"),
            format!("home = {}\r\nversion = 3.12.16\r\n", dir.join("python").display()),
        );
        put(&install.qwen().join(CONFIG), TOKENIZER);
        install
    }

    fn dir(&self) -> PathBuf {
        self.0.join("install")
    }

    fn qwen(&self) -> PathBuf {
        ours::under(&self.dir(), ours::KIT_MODEL)
    }

    fn intact(&self) {
        let dir = self.dir();
        assert_eq!(fs::read(dir.join("python/python.exe")).unwrap(), b"program");
        assert_eq!(fs::read(dir.join("venv/Scripts/pythonw.exe")).unwrap(), b"program");
        assert_eq!(
            fs::read(dir.join("venv/Lib/site-packages/torch/lib.dll")).unwrap(),
            b"torch"
        );
        assert_eq!(fs::read(self.qwen().join(CONFIG)).unwrap(), TOKENIZER);
    }
}

impl Drop for Install {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn failed_speech_keeps_the_previous_alpha_and_all_of_its_settings() {
    let alpha = Install::new();
    let dir = alpha.dir();
    put(&dir.join("server/kafka_server.py"), "existing server");
    let result = after_speech(&dir, false);
    assert!(result.removed.is_empty() && result.notes.is_empty());
    alpha.intact();
    assert_eq!(
        fs::read(dir.join("server/kafka_server.py")).unwrap(),
        b"existing server"
    );
    assert_eq!(fs::read(dir.join("kit-version.txt")).unwrap(), b"kit-v0.13.6");
    assert!(ours::whole_venv(&dir.join("venv")));
}

#[test]
fn a_spoken_line_retires_the_three_kit_folders_and_nothing_else() {
    let alpha = Install::new();
    let dir = alpha.dir();
    let theirs = [
        "models/My--Voice/model.safetensors",
        "server/engines/added/engine.json",
        "server/lexicon.txt",
        "voices/sovits-v2pro/voice.json",
        "piper/my-voice.onnx",
        "set aside/notes.txt",
    ];
    for name in theirs {
        put(&dir.join(name), "kept");
    }
    let result = after_speech(&dir, true);
    assert_eq!(result.removed, [dir.join("python"), dir.join("venv"), alpha.qwen()]);
    assert!(result.removed.iter().all(|path| !path.exists()));
    for name in theirs {
        assert_eq!(fs::read(dir.join(name)).unwrap(), b"kept");
    }
    assert_eq!(result.notes.len(), 1);
    assert!(result.notes[0].contains(&dir.join("models").display().to_string()));
    assert!(result.notes[0].contains("4 bytes"));
    assert!(after_speech(&dir, true).removed.is_empty());
}

#[test]
fn no_mark_an_unrelated_home_or_an_extra_file_keeps_both_python_folders() {
    for case in [
        "unmarked",
        "other home",
        "two homes",
        "extra",
        "nested",
        "script",
        "library",
        "planted",
    ] {
        let alpha = Install::new();
        let dir = alpha.dir();
        match case {
            "unmarked" => fs::remove_file(dir.join("venv/.kafka-ok")).unwrap(),
            "other home" => put(&dir.join("venv/pyvenv.cfg"), "home = another program"),
            "two homes" => put(
                &dir.join("venv/pyvenv.cfg"),
                format!("home = {}\nhome = another", dir.join("python").display()),
            ),
            "extra" => put(&dir.join("python/saved.txt"), "mine"),
            "nested" => put(&dir.join("python/Lib/saved.txt"), "mine"),
            "script" => put(&dir.join("venv/Scripts/my-script.py"), "mine"),
            "library" => put(&dir.join("venv/Lib/site-packages/torch/own.txt"), "mine"),
            _ => put(&dir.join("venv/notes"), "mine"),
        }
        let result = after_speech(&dir, true);
        assert_eq!(result.removed, [alpha.qwen()], "{case}");
        assert!(!result.notes.is_empty());
        assert!(dir.join("python/python.exe").is_file() && dir.join("venv/Scripts/python.exe").is_file());
    }
}

#[test]
fn an_unrecognized_package_or_a_record_outside_the_environment_stays() {
    for (package, record) in [
        ("unrelated-1", "unrelated-1.dist-info/RECORD,,"),
        ("torch-1", "torch-1.dist-info/RECORD,,"),
        ("pip-26.3", "../../../other,,"),
    ] {
        let alpha = Install::new();
        let folder = alpha.dir().join(format!("venv/Lib/site-packages/{package}.dist-info"));
        put(&folder.join("RECORD"), record);
        let result = after_speech(&alpha.dir(), true);
        assert_eq!(result.removed, [alpha.qwen()]);
        assert_eq!(fs::read_to_string(folder.join("RECORD")).unwrap(), record);
    }
}

#[test]
fn a_kit_environment_without_packages_or_an_interpreter_library_is_also_recognized() {
    let alpha = Install::new();
    let dir = alpha.dir();
    fs::remove_dir_all(dir.join("venv/Lib")).unwrap();
    fs::remove_file(dir.join("venv/Scripts/torchrun.exe")).unwrap();
    let result = after_speech(&dir, true);
    assert_eq!(result.removed, [dir.join("python"), dir.join("venv"), alpha.qwen()]);
    assert!(result.notes.is_empty());
}

#[test]
fn a_personal_model_or_an_unknown_extra_keeps_the_whole_model() {
    for case in ["same length", "weights", "extra", "more weights", "second name"] {
        let alpha = Install::new();
        let model = alpha.qwen();
        match case {
            "same length" => put(&model.join(CONFIG), vec![b'X'; TOKENIZER.len()]),
            "weights" => put(&model.join(ours::WEIGHTS), "my voice"),
            "extra" => put(&model.join("notes"), "keep this"),
            "more weights" => put(&model.join("training/epoch-3.bin"), "my weights"),
            _ => fs::hard_link(model.join(CONFIG), alpha.0.join("other")).unwrap(),
        }
        let result = after_speech(&alpha.dir(), true);
        assert_eq!(result.removed.len(), 2, "{case}");
        assert_eq!(fs::metadata(model.join(CONFIG)).unwrap().len(), TOKENIZER.len() as u64);
        assert!(!result.notes.is_empty());
    }
}

#[test]
fn the_downloads_note_only_counts_the_players_folder() {
    let alpha = Install::new();
    let state = alpha.0.join("player");
    let models = state.join("models");
    let own = models.join("mine/voice");
    let same = ours::under(&state, ours::KIT_MODEL).join(CONFIG);
    put(&own, "mine");
    put(&same, TOKENIZER);
    put(&state.join("logs"), "unrelated");
    let before = downloaded_note(&state).unwrap();
    assert!(before.contains(&models.display().to_string()) && before.contains("80 bytes"));
    after_speech(&alpha.dir(), true);
    assert_eq!(downloaded_note(&state).unwrap(), before);
    assert_eq!(fs::read(own).unwrap(), b"mine");
    assert_eq!(fs::read(same).unwrap(), TOKENIZER);
}

#[cfg(any(unix, windows))]
#[test]
fn linked_install_ancestor_model_python_and_nested_files_stay_untouched() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    #[cfg(windows)]
    fn symlink(from: &Path, to: &Path) -> io::Result<()> {
        if from.is_dir() {
            std::os::windows::fs::symlink_dir(from, to)
        } else {
            std::os::windows::fs::symlink_file(from, to)
        }
    }
    let alpha = Install::new();
    let dir = alpha.dir();
    let link = alpha.0.join("link");
    if let Err(error) = symlink(&alpha.0, &link) {
        #[cfg(windows)]
        if error.raw_os_error() == Some(1314) {
            return; // The account lacks permission to make symbolic links.
        }
        panic!("{error}");
    }
    assert!(after_speech(&link.join("install"), true).removed.is_empty());
    assert!(downloaded_note(&link.join("install")).is_none());
    alpha.intact();
    for rel in ["venv/Lib", "python/python.exe", "models"] {
        let target = dir.join(rel);
        let other = alpha.0.join(rel.replace('/', "-"));
        fs::rename(&target, &other).unwrap();
        symlink(&other, &target).unwrap();
    }
    let result = after_speech(&dir, true);
    assert!(result.removed.is_empty());
    alpha.intact();
    assert!(result.notes.iter().any(|line| line.contains("size unavailable")));
}

#[test]
fn an_unverified_install_cannot_trigger_cleanup() {
    let alpha = Install::new();
    assert!(after_speech(Path::new("install"), true).removed.is_empty());
    assert!(after_speech(&alpha.dir().join("../install"), true).removed.is_empty());
    fs::remove_file(alpha.dir().join(BRIDGE)).unwrap();
    assert!(after_speech(&alpha.dir(), true).removed.is_empty());
    alpha.intact();
}

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

// A real file of the Alpha, with its actual digest. No special model or bypass for a test build.
const TOKENIZER: &[u8] =
    br#"{"framework": "pytorch", "task": "feature-extraction", "allow_remote": true}"#;
const CONFIG: &str = "speech_tokenizer/configuration.json";
const PACKAGE: &str = "venv/Lib/site-packages/torch-2.10.0+cu128.dist-info/RECORD";
const RECORD: &str = concat!(
    "torch/lib.dll,sha256=N79Rv7pGmalAzjE0lCKySlvFWisXnteux0RZqa6NV7c,5\n",
    "torch/load.py,sha256=Eglw2BKDbxmIhiVYekYGpa0jzvMchoTmAXcVUlSPxrk,6\n",
    "torch/__pycache__/load.cpython-312.pyc,,\n",
    "../../Scripts/torchrun.exe,sha256=ExDKLIky29EYZovZdEJVij4fVGteFcaWmd-9YCT1SNg,7\n",
    "torch-2.10.0+cu128.dist-info/RECORD,,\n",
);

struct Install(PathBuf);

// Four distinct inert seven-byte files. Only this test module can supply their
// hashes to the private helper. The public cleanup always uses the release pins.
const FIXTURE: Launchers = Launchers {
    python: "715DC8493C36579A5B116995100F635E3572FDF8703E708EF1A08D943B36774E",
    pythonw: "713CD06717C4EE5E396C44EA9C7BD913C2AA721FD6033815AD095A2C8819D6B7",
    redirector: "93D8874C8C86F0FC893DBE15C765FFA0FCD342F798DBF669E08F8CBE095D230C",
    redirectorw: "340D600392818DF2413382DC7D8325C360D83EA49A262D31760348484BBC10B5",
};

fn spoken(dir: &Path) -> Cleanup {
    cleanup(dir, true, &FIXTURE)
}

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
        for (file, data) in [
            (APP_EXE, "program"),
            (BRIDGE, "program"),
            ("python/python.exe", "private"),
            ("python/pythonw.exe", "pythonw"),
            ("venv/Scripts/python.exe", "console"),
            ("venv/Scripts/pythonw.exe", "windows"),
        ] {
            put(&dir.join(file), data);
        }
        put(&dir.join("kit-version.txt"), "kit-v0.13.6");
        put(
            &dir.join("venv/.kafka-ok"),
            "installed yesterday, kit kit-v0.13.6",
        );
        put(&dir.join("venv/Lib/site-packages/torch/lib.dll"), "torch");
        put(&dir.join("venv/Lib/site-packages/torch/load.py"), "module");
        put(
            &dir.join("venv/Lib/site-packages/torch/__pycache__/load.cpython-312.pyc"),
            "cache",
        );
        put(&dir.join("venv/Scripts/torchrun.exe"), "program");
        put(&dir.join(PACKAGE), RECORD);
        put(
            &dir.join("venv/pyvenv.cfg"),
            format!(
                "home = {}\r\ninclude-system-site-packages = false\r\nversion = 3.12.16\r\n",
                dir.join("python").display()
            ),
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
        assert_eq!(fs::read(dir.join("python/python.exe")).unwrap(), b"private");
        assert_eq!(
            fs::read(dir.join("venv/Scripts/pythonw.exe")).unwrap(),
            b"windows"
        );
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
fn the_public_cleanup_never_accepts_test_programs_even_in_a_marked_partial_install() {
    for has_base in [true, false] {
        let alpha = Install::new();
        let dir = alpha.dir();
        if !has_base {
            fs::remove_dir_all(dir.join("python")).unwrap();
        }
        let result = after_speech(&dir, true);
        assert_eq!(result.removed, [alpha.qwen()]);
        assert!(dir.join("venv/Scripts/python.exe").is_file());
        assert_eq!(dir.join("python/python.exe").is_file(), has_base);
        assert!(!result.notes.is_empty());
    }
}

#[test]
fn same_size_edits_and_swapped_launchers_keep_the_entire_runtime() {
    for (name, bytes) in [
        ("python/python.exe", "prIvate"),
        ("python/pythonw.exe", "pythonW"),
        ("venv/Scripts/python.exe", "consoLe"),
        ("venv/Scripts/pythonw.exe", "Windows"),
        ("python/python.exe", "pythonw"),
        ("venv/Scripts/python.exe", "private"),
        ("venv/Scripts/pythonw.exe", "console"),
    ] {
        let alpha = Install::new();
        let dir = alpha.dir();
        let file = dir.join(name);
        assert_eq!(fs::metadata(&file).unwrap().len(), bytes.len() as u64);
        put(&file, bytes);
        assert_eq!(spoken(&dir).removed, [alpha.qwen()], "{name}");
        assert_eq!(fs::read_to_string(&file).unwrap(), bytes);
        assert!(dir.join("python/python.exe").is_file());
        assert!(dir.join("venv/Scripts/pythonw.exe").is_file());
    }
}

#[test]
fn a_missing_base_cannot_vouch_for_an_unknown_redirector_or_an_older_source() {
    for case in [
        "console",
        "windowed",
        "other home",
        "older version",
        "known",
    ] {
        let alpha = Install::new();
        let dir = alpha.dir();
        fs::remove_dir_all(dir.join("python")).unwrap();
        let cfg = dir.join("venv/pyvenv.cfg");
        match case {
            "console" => put(&dir.join("venv/Scripts/python.exe"), "unknown"),
            "windowed" => put(&dir.join("venv/Scripts/pythonw.exe"), "not the kit"),
            "other home" => put(&cfg, "home = another program"),
            "older version" => put(
                &cfg,
                fs::read_to_string(&cfg)
                    .unwrap()
                    .replace("3.12.16", "3.12.15"),
            ),
            _ => {}
        }
        let result = spoken(&dir);
        if case == "known" {
            assert_eq!(result.removed, [dir.join("venv"), alpha.qwen()]);
        } else {
            assert_eq!(result.removed, [alpha.qwen()], "{case}");
            assert!(dir.join("venv/Scripts/pythonw.exe").is_file());
        }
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
    assert_eq!(
        fs::read(dir.join("kit-version.txt")).unwrap(),
        b"kit-v0.13.6"
    );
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
    let result = spoken(&dir);
    assert_eq!(
        result.removed,
        [dir.join("python"), dir.join("venv"), alpha.qwen()]
    );
    assert!(result.removed.iter().all(|path| !path.exists()));
    for name in theirs {
        assert_eq!(fs::read(dir.join(name)).unwrap(), b"kept");
    }
    assert_eq!(result.notes.len(), 1);
    assert!(result.notes[0].contains(&dir.join("models").display().to_string()));
    assert!(result.notes[0].contains("4 bytes"));
    assert!(spoken(&dir).removed.is_empty());
}

#[test]
fn no_mark_an_unrelated_home_or_an_extra_file_keeps_both_python_folders() {
    for case in [
        "unmarked",
        "other home",
        "two homes",
        "system packages",
        "extra",
        "license",
        "dll",
        "ignore",
        "folder",
        "empty venv folder",
        "activation",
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
            "system packages" => put(
                &dir.join("venv/pyvenv.cfg"),
                format!(
                    "home = {}\ninclude-system-site-packages = true",
                    dir.join("python").display()
                ),
            ),
            "extra" => put(&dir.join("python/saved.txt"), "mine"),
            "license" => put(&dir.join("python/LICENSE.txt"), "my license"),
            "dll" => put(&dir.join("python/python312.dll"), "custom Python"),
            "ignore" => put(&dir.join("venv/.gitignore"), "my settings"),
            "folder" => fs::create_dir_all(dir.join("python/Lib/saved")).unwrap(),
            "empty venv folder" => {
                fs::create_dir_all(dir.join("venv/Lib/site-packages/my-work")).unwrap()
            }
            "activation" => put(&dir.join("venv/Scripts/Activate.ps1"), "my settings"),
            "nested" => put(&dir.join("python/Lib/saved.txt"), "mine"),
            "script" => put(&dir.join("venv/Scripts/my-script.py"), "mine"),
            "library" => put(&dir.join("venv/Lib/site-packages/torch/own.txt"), "mine"),
            _ => put(&dir.join("venv/notes"), "mine"),
        }
        let result = spoken(&dir);
        assert_eq!(result.removed, [alpha.qwen()], "{case}");
        assert!(!result.notes.is_empty());
        assert!(
            dir.join("python/python.exe").is_file()
                && dir.join("venv/Scripts/python.exe").is_file()
        );
    }
}

#[test]
fn the_activation_template_matches_windows_and_shell_quoting() {
    let root = r"C:\Test folder\it's here\venv";
    let text = "__VENV_DIR__ __VENV_PROMPT__ __VENV_BIN_NAME__";
    assert_eq!(
        activation(text, root, false),
        r"C:\Test folder\it's here\venv (venv)  Scripts"
    );
    assert_eq!(
        activation(text, root, true),
        r#"'C:\Test folder\it'"'"'s here\venv' '(venv) ' Scripts"#
    );
}

#[test]
fn activation_files_must_match_the_templates_and_launchers_the_copies() {
    let alpha = Install::new();
    let root = alpha.dir();
    let private = root.join("python");
    let venv = root.join("venv");
    let templates = private.join("Lib/venv/scripts");
    for name in ["python.exe", "pythonw.exe"] {
        put(
            &templates.join("nt").join(name),
            fs::read(venv.join("Scripts").join(name)).unwrap(),
        );
    }
    put(&templates.join("common/Activate.ps1"), "plain");
    put(&templates.join("nt/activate.bat"), "dir __VENV_DIR__");
    put(&venv.join("Scripts/Activate.ps1"), "plain");
    put(
        &venv.join("Scripts/activate.bat"),
        format!("dir {}", venv.display()),
    );
    assert!(scripts(&venv, Some(&private), &FIXTURE).is_ok());
    assert!(scripts(&venv, Some(&private), &ALPHA_LAUNCHERS).is_err());
    for name in ["python.exe", "pythonw.exe", "activate.bat", "Activate.ps1"] {
        let file = venv.join("Scripts").join(name);
        let original = fs::read(&file).unwrap();
        put(&file, vec![b'x'; original.len()]);
        assert!(scripts(&venv, Some(&private), &FIXTURE).is_err(), "{name}");
        put(&file, original);
    }
}

#[test]
fn an_unrecognized_package_or_a_record_outside_the_environment_stays() {
    for (package, record) in [
        ("unrelated-1", "unrelated-1.dist-info/RECORD,,"),
        ("torch-1", "torch-1.dist-info/RECORD,,"),
        (
            "torch-2.10.0+cu128-cp312",
            "torch-2.10.0+cu128-cp312.dist-info/RECORD,,",
        ),
        ("pip-26.3", "../../../other,,"),
    ] {
        let alpha = Install::new();
        let folder = alpha
            .dir()
            .join(format!("venv/Lib/site-packages/{package}.dist-info"));
        put(&folder.join("RECORD"), record);
        let result = spoken(&alpha.dir());
        assert_eq!(result.removed, [alpha.qwen()]);
        assert_eq!(fs::read_to_string(folder.join("RECORD")).unwrap(), record);
    }
}

#[test]
fn changed_package_files_keep_both_python_folders_even_when_the_size_matches() {
    for (path, bytes) in [
        ("venv/Lib/site-packages/torch/lib.dll", "looks longer"),
        ("venv/Lib/site-packages/torch/load.py", "edited"),
        ("venv/Scripts/torchrun.exe", "my tool"),
    ] {
        let alpha = Install::new();
        let dir = alpha.dir();
        put(&dir.join(path), bytes);
        assert_eq!(spoken(&dir).removed, [alpha.qwen()]);
        assert!(dir.join("python/python.exe").is_file());
        assert_eq!(fs::read_to_string(dir.join(path)).unwrap(), bytes);
    }
}

#[test]
fn even_a_recorded_editable_package_is_not_a_kit_wheel() {
    for name in [
        "torch-2.10.0+cu128.dist-info/direct_url.json",
        "__editable__.torch.pth",
        "torch.egg-link",
    ] {
        let alpha = Install::new();
        let dir = alpha.dir();
        let extra = dir.join("venv/Lib/site-packages").join(name);
        put(&extra, "mine");
        put(
            &dir.join(PACKAGE),
            format!("{RECORD}{name},sha256=P9MFQv4_YbFL1KSy3Atvsw-m9j685S3Rd4qqjE3ALP8,4\n"),
        );
        assert_eq!(spoken(&dir).removed, [alpha.qwen()]);
        assert_eq!(fs::read(extra).unwrap(), b"mine");
    }
}

#[test]
fn incomplete_or_inconsistent_records_cannot_vouch_for_package_files() {
    for record in [
        RECORD.replace(",5\n", ",6\n"),
        RECORD.replace("sha256=", "other="),
        RECORD.replace("torch-2.10.0+cu128.dist-info/RECORD,,\n", ""),
        RECORD.replace(
            "torch/__pycache__/load.cpython-312.pyc,,",
            "torch/lib.dll,,",
        ),
        RECORD.replace(
            "torch/__pycache__/load.cpython-312.pyc,,",
            "torch/lib.dll,sha256=Eglw2BKDbxmIhiVYekYGpa0jzvMchoTmAXcVUlSPxrk,6",
        ),
    ] {
        let alpha = Install::new();
        let dir = alpha.dir();
        put(&dir.join(PACKAGE), &record);
        assert_eq!(spoken(&dir).removed, [alpha.qwen()]);
        assert_eq!(fs::read_to_string(dir.join(PACKAGE)).unwrap(), record);
    }
}

#[test]
fn the_pinned_annotated_doc_wheel_accepts_empty_files() {
    // The kit still includes annotated-doc 0.0.7 and its empty py.typed marker.
    let alpha = Install::new();
    let packages = alpha.dir().join("venv/Lib/site-packages");
    put(&packages.join("annotated_doc/py.typed"), b"");
    put(
        &packages.join("annotated_doc-0.0.7.dist-info/RECORD"),
        concat!(
            "annotated_doc/py.typed,sha256=47DEQpj8HBSa-_TImW-5JCeuQeRkm5NMpJWZG3hSuFU,0\n",
            "annotated_doc-0.0.7.dist-info/RECORD,,\n",
        ),
    );
    let result = spoken(&alpha.dir());
    assert_eq!(result.removed.len(), 3);
    assert!(result.notes.is_empty());
}

#[test]
fn a_retired_six_wheel_keeps_the_environment_and_interpreter() {
    let alpha = Install::new();
    let dir = alpha.dir();
    let packages = dir.join("venv/Lib/site-packages");
    put(
        &packages.join("six-1.17.0.dist-info/top_level.txt"),
        b"six\n",
    );
    put(
        &packages.join("six-1.17.0.dist-info/RECORD"),
        concat!(
            "six-1.17.0.dist-info/top_level.txt,sha256=_iVH_iYEtEXnD8nYGQYpYFUvkUW9sEO1GYbkeKSAais,4\n",
            "six-1.17.0.dist-info/RECORD,,\n",
        ),
    );
    let result = spoken(&dir);
    assert_eq!(result.removed, [alpha.qwen()]);
    assert_eq!(
        fs::read(packages.join("six-1.17.0.dist-info/top_level.txt")).unwrap(),
        b"six\n"
    );
    assert!(dir.join("python/python.exe").is_file());
    assert!(dir.join("venv/Scripts/python.exe").is_file());
    assert!(!result.notes.is_empty());
}

#[test]
fn a_kit_environment_without_packages_or_an_interpreter_library_is_also_recognized() {
    let alpha = Install::new();
    let dir = alpha.dir();
    fs::remove_dir_all(dir.join("venv/Lib")).unwrap();
    fs::remove_file(dir.join("venv/Scripts/torchrun.exe")).unwrap();
    let result = spoken(&dir);
    assert_eq!(
        result.removed,
        [dir.join("python"), dir.join("venv"), alpha.qwen()]
    );
    assert!(result.notes.is_empty());
}

#[test]
fn a_personal_model_or_an_unknown_extra_keeps_the_whole_model() {
    for case in [
        "same length",
        "weights",
        "extra",
        "more weights",
        "second name",
    ] {
        let alpha = Install::new();
        let model = alpha.qwen();
        match case {
            "same length" => put(&model.join(CONFIG), vec![b'X'; TOKENIZER.len()]),
            "weights" => put(&model.join(ours::WEIGHTS), "my voice"),
            "extra" => put(&model.join("notes"), "keep this"),
            "more weights" => put(&model.join("training/epoch-3.bin"), "my weights"),
            _ => fs::hard_link(model.join(CONFIG), alpha.0.join("other")).unwrap(),
        }
        let result = spoken(&alpha.dir());
        assert_eq!(result.removed.len(), 2, "{case}");
        assert_eq!(
            fs::metadata(model.join(CONFIG)).unwrap().len(),
            TOKENIZER.len() as u64
        );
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
    spoken(&alpha.dir());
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
    assert!(spoken(&link.join("install")).removed.is_empty());
    assert!(downloaded_note(&link.join("install")).is_none());
    alpha.intact();
    for rel in ["venv/Lib", "python/python.exe", "models"] {
        let target = dir.join(rel);
        let other = alpha.0.join(rel.replace('/', "-"));
        fs::rename(&target, &other).unwrap();
        symlink(&other, &target).unwrap();
    }
    let result = spoken(&dir);
    assert!(result.removed.is_empty());
    alpha.intact();
    assert!(
        result
            .notes
            .iter()
            .any(|line| line.contains("size unavailable"))
    );
}

#[test]
fn an_unverified_install_cannot_trigger_cleanup() {
    let alpha = Install::new();
    assert!(spoken(Path::new("install")).removed.is_empty());
    assert!(spoken(&alpha.dir().join("../install")).removed.is_empty());
    fs::remove_file(alpha.dir().join(BRIDGE)).unwrap();
    assert!(spoken(&alpha.dir()).removed.is_empty());
    alpha.intact();
}

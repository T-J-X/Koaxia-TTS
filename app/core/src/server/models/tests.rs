//! The models module's tests: the Python ones in `server/tests/test_models.py` and
//! `server/tests/test_hardware_hf.py` (their pure parts), plus downloads and search against a stand-in Hugging
//! Face server (`--features test-hooks`).

use super::*;
use std::sync::atomic::AtomicUsize;

/// A folder under the system's temp folder, removed when dropped.
pub(super) struct TempDir(PathBuf);

impl TempDir {
    pub(super) fn new(tag: &str) -> TempDir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kafka-models-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn spec(id: &str) -> ModelSpec {
    get_spec(id).unwrap()
}

/// `_make_fake_model`: every required file of `spec_id`, holding "ok".
fn make_fake_model(folder: &Path, spec_id: &str) -> PathBuf {
    for rel in &spec(spec_id).required_files {
        let p = folder.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, b"ok").unwrap();
    }
    folder.to_path_buf()
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn tags(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn j(text: &str) -> Json {
    Json::parse(text).unwrap()
}

fn str_of<'a>(v: &'a Json, key: &str) -> &'a str {
    v.get(key).and_then(Json::as_str).unwrap_or_default()
}

#[test]
fn model_manager_is_send_and_sync() {
    fn check<T: Send + Sync + Clone + 'static>() {}
    check::<ModelManager>();
    check::<HfError>();
}

#[test]
fn the_catalog_is_the_python_one() {
    let ids: Vec<&str> = catalog().iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["qwen-1.7b", "qwen-0.6b", "luxtts"]);
    assert_eq!(get_spec(" LuxTTS ").unwrap().repo, "YatharthS/LuxTTS");
    assert_eq!(get_spec("nope"), None);
    assert_eq!(
        catalog_by_repo("qwen/qwen3-tts-12hz-0.6b-base").unwrap().id,
        "qwen-0.6b"
    );
}

/// Exactly one row more than the Python server's, and only where there is a voice.
#[test]
fn a_voice_the_exe_speaks_itself_is_one_more_model() {
    let tmp = TempDir::new("own-voice");
    let state = tmp.path().join("state");
    write(&state.join("voices/hers/voice.json"), "{}");
    let own = |state: &Path| vec![ModelSpec::own_voice(&state.join("voices/hers"))];
    let mm = ModelManager::new(&state, None, None).with_voices(own);
    let ids: Vec<String> = mm.listed().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["qwen-1.7b", "qwen-0.6b", "luxtts", "sovits-v2pro"]);
    let spec = mm.resolve_spec_by_id("SoVITS-v2pro").unwrap();
    assert_eq!(mm.check_activatable(&spec), (true, String::new()));
    assert!(!mm.delete_model(&spec.id).0 && !mm.start_download(spec.clone(), None).0);
    mm.save_active_id(&spec.id);
    // Picked, it stays picked after a restart; without it, or in a server that does not know it, the kit's model speaks.
    let again = ModelManager::new(&state, None, None).with_voices(own);
    let folder = state.join("voices/hers").to_string_lossy().into_owned();
    assert_eq!(again.active_checkpoint_and_backend(), (folder, SOVITS.to_string()));
    assert_eq!(ModelManager::new(&state, None, None).active_id(), "qwen-1.7b");
}

#[test]
fn validates_repositories() {
    assert_eq!(validate_hf_repo("  owner/My-Model_1.0 ").unwrap(), "owner/My-Model_1.0");
    assert_eq!(hf_folder_name("owner/name").unwrap(), "owner--name");
    for bad in ["badrepo", "a/b/c", ". /x", "", "/x", "x/", "a b/c", "own\u{e9}r/x"] {
        let err = validate_hf_repo(bad).unwrap_err();
        assert_eq!(
            err,
            format!("invalid Hugging Face repo '{bad}' (expected <owner>/<repo>)")
        );
    }
    for bad in ["../evil", "a/..", "./x", "a/.", "a..b/c", "x/y..z"] {
        assert_eq!(
            validate_hf_repo(bad).unwrap_err(),
            format!("unsafe Hugging Face repo '{bad}'"),
            "{bad}"
        );
    }
    assert!(validate_hf_repo("a/../../evil").is_err());
}

#[test]
fn refuses_unsafe_file_paths() {
    let tmp = TempDir::new("paths");
    let base = resolve_lenient(tmp.path());
    assert_eq!(
        safe_dest_path(tmp.path(), "config.json").unwrap(),
        base.join("config.json")
    );
    assert_eq!(
        safe_dest_path(tmp.path(), "vocoder\\vocos.bin").unwrap(),
        base.join("vocoder").join("vocos.bin")
    );
    assert_eq!(safe_dest_path(tmp.path(), "a/../b.bin").unwrap(), base.join("b.bin"));
    // The folder itself need not exist yet.
    let missing = tmp.path().join("not-yet");
    assert_eq!(
        safe_dest_path(&missing, "x/y.bin").unwrap(),
        base.join("not-yet").join("x").join("y.bin")
    );

    let err = safe_dest_path(tmp.path(), "../../etc/passwd").unwrap_err();
    assert_eq!(err, "path traversal rejected: '../../etc/passwd'");
    assert!(
        safe_dest_path(tmp.path(), "a/../../x")
            .unwrap_err()
            .contains("traversal")
    );
    for bad in ["", "/etc/passwd", "\\x", "C:/x", "c:x", ".", "a/..", "//"] {
        let err = safe_dest_path(tmp.path(), bad).unwrap_err();
        assert_eq!(err, format!("unsafe file path '{bad}'"), "{bad}");
    }
}

#[test]
fn is_hf_complete_rejects_partial_multishard_and_in_flight() {
    let tmp = TempDir::new("shards");
    let d = tmp.path().join("owner--sharded");
    write(&d.join("config.json"), r#"{"tts_model_type":"base"}"#);
    write(
        &d.join("model.safetensors.index.json"),
        &Json::obj()
            .with(
                "weight_map",
                Json::obj()
                    .with("a", "model-00001-of-00002.safetensors")
                    .with("b", "model-00002-of-00002.safetensors"),
            )
            .dumps(),
    );
    fs::write(d.join("model-00001-of-00002.safetensors"), b"shard1").unwrap();
    assert!(!is_hf_complete(&d));

    fs::write(d.join("model-00002-of-00002.safetensors"), b"shard2").unwrap();
    assert!(is_hf_complete(&d));

    fs::write(d.join(".kafka_downloading"), "owner/sharded").unwrap();
    assert!(!is_hf_complete(&d));
    fs::remove_file(d.join(".kafka_downloading")).unwrap();
    assert!(is_hf_complete(&d));

    fs::write(d.join("extra.safetensors.part"), b"partial").unwrap();
    assert!(!is_hf_complete(&d));
    fs::remove_file(d.join("extra.safetensors.part")).unwrap();
    write(&d.join("sub").join("deep.bin.part"), "x");
    assert!(!is_hf_complete(&d));
    fs::remove_dir_all(d.join("sub")).unwrap();
    assert!(is_hf_complete(&d));

    // The complete marker lists a file that is missing; then a bad index file.
    write(
        &d.join(".kafka_complete.json"),
        r#"{"repo": "owner/sharded", "files": ["config.json", "gone.bin"]}"#,
    );
    assert!(!is_hf_complete(&d));
    write(
        &d.join(".kafka_complete.json"),
        r#"{"repo": "owner/sharded", "files": ["config.json"]}"#,
    );
    assert!(is_hf_complete(&d));
    write(&d.join("broken.index.json"), "{not json");
    assert!(!is_hf_complete(&d));
    fs::remove_file(d.join("broken.index.json")).unwrap();

    // No weights at all, an empty config, no folder.
    let bare = tmp.path().join("owner--bare");
    write(&bare.join("config.json"), "{}");
    write(&bare.join("README.md"), "hi");
    assert!(!is_hf_complete(&bare));
    fs::write(bare.join("model.ONNX"), b"w").unwrap();
    assert!(is_hf_complete(&bare));
    fs::write(bare.join("config.json"), b"").unwrap();
    assert!(!is_hf_complete(&bare));
    assert!(!is_hf_complete(&tmp.path().join("missing")));
}

#[test]
fn classifies_runtime_support() {
    let base = |r: &str, t: &[&str]| classify_runtime_support(r, &tags(t), None).0;
    assert_eq!(base("YatharthS/LuxTTS", &[]), "native_luxtts");
    assert_eq!(base("Qwen/Qwen3-TTS-12Hz-1.7B-Base", &["qwen3_tts"]), "native_qwen");
    assert_eq!(
        base("Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice", &["qwen3_tts"]),
        "external_only"
    );
    assert_eq!(base("hexgrad/Kokoro-82M", &["kokoro"]), "external_only");
    assert_eq!(base("someone/qwen3-tts-finetune", &[]), "native_qwen");
    assert_eq!(base("Qwen/Qwen3-TTS-Tokenizer-12Hz", &[" Qwen3-TTS "]), "external_only");
    assert_eq!(
        classify_runtime_support("hexgrad/Kokoro-82M", &[], None),
        (
            "external_only".to_string(),
            "Downloadable (external/unsupported runtime)".to_string()
        )
    );
    assert_eq!(
        classify_runtime_support("Qwen/X-CustomVoice", &tags(&["qwen3_tts"]), None).1,
        "Downloadable (preset/tokenizer Qwen, no cloning)"
    );

    let cfg = j(r#"{"model_type": "qwen3_tts", "tts_model_type": "Base"}"#);
    assert_eq!(
        classify_runtime_support("org/anything", &[], Some(&cfg)),
        ("native_qwen".to_string(), "1-Click Hot-Swap Supported".to_string())
    );
    let cfg = j(r#"{"tts_model_type": "base"}"#);
    assert_eq!(
        classify_runtime_support("org/anything", &[], Some(&cfg)).0,
        "native_qwen"
    );
    let cfg = j(r#"{"model_type": "llama", "tts_model_type": "base"}"#);
    assert_eq!(
        classify_runtime_support("org/anything", &[], Some(&cfg)).0,
        "external_only"
    );
    let cfg = j(r#"{"model_type": "qwen3_tts", "tts_model_type": "custom_voice"}"#);
    assert_eq!(
        classify_runtime_support("org/x", &[], Some(&cfg)).1,
        "Downloadable (Qwen 'custom_voice', no zero-shot cloning)"
    );
    // A config without tts_model_type falls through to the tags.
    let cfg = j(r#"{"model_type": "vits"}"#);
    assert_eq!(
        classify_runtime_support("org/qwen3_tts-x", &[], Some(&cfg)).0,
        "native_qwen"
    );
}

fn hw_16gb() -> Json {
    j(
        r#"{"gpu": {"name": "RTX 4080", "vram_total_gb": 16.0, "vram_free_gb": 12.0, "cuda_available": true},
          "ram": {"total_gb": 32.0, "available_gb": 24.0}}"#,
    )
}

fn hw_cpu() -> Json {
    j(
        r#"{"gpu": {"name": "Integrated", "vram_total_gb": 0.0, "vram_free_gb": 0.0, "cuda_available": false},
          "ram": {"total_gb": 32.0, "available_gb": 16.0}}"#,
    )
}

fn sib(name: &str, size: i64) -> Json {
    Json::obj().with("rfilename", name).with("size", size)
}

fn meta(id: &str, siblings: Vec<Json>) -> Json {
    Json::obj().with("id", id).with("siblings", Json::Array(siblings))
}

const GIB_I: i64 = 1 << 30;

#[test]
fn hf_compat_classification_and_unknown_size_guard() {
    let unknown = evaluate_hf_compat(
        &j(r#"{"id": "org/mystery-tts", "siblings": [{"rfilename": "model.safetensors"}]}"#),
        &hw_16gb(),
    );
    assert_eq!(
        unknown.dumps(),
        r#"{"weights_gb": null, "est_vram_gb": null, "compat_level": "unknown", "compat_label": "SIZE UNKNOWN", "compat_reason": "Hugging Face metadata omitted model weight sizes", "lightweight": false, "zero_vram": false}"#
    );

    let st_fit = evaluate_hf_compat(
        &j(r#"{"id": "org/qwen-2b", "safetensors": {"total": 2000000000}}"#),
        &hw_16gb(),
    );
    assert_eq!(st_fit.get("weights_gb"), Some(&Json::Float(3.73)));
    assert_eq!(str_of(&st_fit, "compat_level"), "fits");
    assert_eq!(
        str_of(&st_fit, "compat_reason"),
        "~5.1 GB VRAM (3.73 GB weights + CUDA context/KV cache) fits 16.0 GB GPU with WoW headroom"
    );

    let tight = evaluate_hf_compat(
        &meta("org/big-tts", vec![sib("model.safetensors", 10 * GIB_I)]),
        &hw_16gb(),
    );
    assert_eq!(
        tight.dumps(),
        r#"{"weights_gb": 10.0, "est_vram_gb": 12.9, "compat_level": "tight", "compat_label": "TIGHT WITH WOW", "compat_reason": "~12.9 GB VRAM (10.00 GB weights + CUDA context/KV cache) fits 16.0 GB GPU (tight alongside WoW)", "lightweight": false, "zero_vram": false}"#
    );

    let mut cpu_light = meta(
        "rhasspy/piper-en",
        vec![sib("voice.onnx", (0.08 * GIB_I as f64) as i64)],
    );
    cpu_light.set("tags", Json::from(vec!["onnx"]));
    let cpu_light = evaluate_hf_compat(&cpu_light, &hw_cpu());
    assert_eq!(str_of(&cpu_light, "compat_level"), "cpu_only");
    assert_eq!(cpu_light.get("lightweight"), Some(&Json::Bool(true)));
    assert_eq!(cpu_light.get("zero_vram"), Some(&Json::Bool(true)));
    assert_eq!(
        str_of(&cpu_light, "compat_reason"),
        "0-VRAM CPU-friendly (~0.08 GB weights, ~0.8 GB RAM; no CUDA needed, ideal alongside WoW)"
    );

    let cpu_fit = evaluate_hf_compat(&meta("org/small-tts", vec![sib("model.pt", GIB_I)]), &hw_cpu());
    assert_eq!(str_of(&cpu_fit, "compat_level"), "cpu_only");
    assert_eq!(str_of(&cpu_fit, "compat_label"), "CPU / SLOW");
    assert_eq!(cpu_fit.get("lightweight"), Some(&Json::Bool(false)));
    assert_eq!(cpu_fit.get("zero_vram"), Some(&Json::Bool(false)));
    assert_eq!(
        str_of(&cpu_fit, "compat_reason"),
        "No CUDA GPU detected; ~2.0 GB fits 16.0 GB free RAM (CPU only)"
    );

    let gpu_light = evaluate_hf_compat(
        &meta(
            "hexgrad/Kokoro-82M",
            vec![sib("kokoro.onnx", (0.3 * GIB_I as f64) as i64)],
        ),
        &hw_16gb(),
    );
    assert_eq!(str_of(&gpu_light, "compat_level"), "fits");
    assert_eq!(str_of(&gpu_light, "compat_label"), "FITS (0-VRAM)");
    assert_eq!(gpu_light.get("est_vram_gb"), Some(&Json::Float(0.78)));
    let dash = char::from_u32(0x2014).unwrap();
    assert_eq!(
        str_of(&gpu_light, "compat_reason"),
        format!(
            "Lightweight / 0-VRAM CPU-friendly (~0.30 GB weights; ideal alongside WoW {dash} GPU neural TTS \
             uses ~2+ GB VRAM for CUDA context + weights + KV cache)"
        )
    );
    assert!(gpu_light.dumps().contains("WoW \\u2014 GPU"));

    let huge = evaluate_hf_compat(
        &meta("org/huge-tts", vec![sib("model.safetensors", 40 * GIB_I)]),
        &hw_16gb(),
    );
    assert_eq!(str_of(&huge, "compat_level"), "too_large");
    assert_eq!(
        str_of(&huge, "compat_reason"),
        "Needs ~50.4 GB VRAM / ~60.5 GB RAM (exceeds available memory)"
    );

    let mut gated = meta("org/gated-tts", vec![sib("model.safetensors", GIB_I)]);
    gated.set("gated", Json::from("manual"));
    let gated = evaluate_hf_compat(&gated, &hw_16gb());
    assert_eq!(
        gated.dumps(),
        r#"{"weights_gb": 1.0, "est_vram_gb": 1.65, "compat_level": "too_large", "compat_label": "GATED", "compat_reason": "Requires Hugging Face access approval / token", "lightweight": false, "zero_vram": false}"#
    );

    // CUDA, but more than the GPU holds and less than RAM.
    let over_vram = evaluate_hf_compat(&meta("org/mid-tts", vec![sib("model.bin", 14 * GIB_I)]), &hw_16gb());
    assert_eq!(
        over_vram.dumps(),
        r#"{"weights_gb": 14.0, "est_vram_gb": 17.9, "compat_level": "cpu_only", "compat_label": "CPU / SLOW", "compat_reason": "~17.9 GB VRAM (weights + CUDA context/KV cache) exceeds 16.0 GB VRAM; fits 24.0 GB free RAM", "lightweight": false, "zero_vram": false}"#
    );

    // No hardware at all, and the lightweight unknown-size reason.
    let mut onnx = j(r#"{"modelId": "org/onnx-voice"}"#);
    onnx.set("siblings", j(r#"[{"rfilename": "v.onnx"}, "junk"]"#));
    let onnx = evaluate_hf_compat(&onnx, &Json::obj());
    assert_eq!(
        str_of(&onnx, "compat_reason"),
        "Hugging Face metadata omitted model weight sizes (lightweight/ONNX candidate)"
    );
}

#[test]
fn estimates_weights() {
    assert_eq!(estimate_weights_gb(&j("{}")), None);
    assert_eq!(
        estimate_weights_gb(&j(
            r#"{"siblings": [{"rfilename": "a.BIN", "size": "1073741824"}, {"rfilename": "b.txt", "size": 99999999999}]}"#
        )),
        Some(1.0)
    );
    assert_eq!(
        estimate_weights_gb(&j(r#"{"siblings": [{"rfilename": "a.pt", "size": 1}]}"#)),
        Some(0.01)
    );
    assert_eq!(
        estimate_weights_gb(&j(
            r#"{"siblings": [{"rfilename": "a.pt", "size": "x"}], "safetensors": {"total": "1000"}}"#
        )),
        Some(0.01)
    );
    assert_eq!(estimate_weights_gb(&j(r#"{"siblings": {"a.pt": 5}}"#)), None);
}

#[test]
fn spots_lightweight_models() {
    let m = j("{}");
    assert_eq!(is_lightweight_model("org/x", &[], &m, Some(0.3)), (true, true));
    assert_eq!(is_lightweight_model("org/x", &[], &m, Some(0.5)), (false, false));
    assert_eq!(is_lightweight_model("org/piper-x", &[], &m, Some(0.5)), (true, true));
    assert_eq!(
        is_lightweight_model("org/x", &tags(&["Sherpa"]), &m, None),
        (true, true)
    );
    assert_eq!(
        is_lightweight_model("org/x", &tags(&["onnx"]), &m, Some(0.7)),
        (false, false)
    );
    let m = j(r#"{"siblings": [{"rfilename": "Model.ONNX"}]}"#);
    assert_eq!(is_lightweight_model("org/x", &[], &m, None), (true, true));
}

#[test]
fn quotes_like_urllib() {
    assert_eq!(quote("a b/c+d.safetensors", "/"), "a%20b/c%2Bd.safetensors");
    assert_eq!(quote("\u{e9}", ""), "%C3%A9");
    let params = vec![("search", "qwen tts/x".to_string()), ("limit", "10".to_string())];
    assert_eq!(urlencode(&params), "search=qwen+tts%2Fx&limit=10");
    assert_eq!(py_repr_str("custom_voice"), "'custom_voice'");
    assert_eq!(py_repr_str("it's"), "\"it's\"");
    assert_eq!(py_repr_str("a'\"\n"), "'a\\'\"\\n'");
}

#[test]
fn gated_payload_is_pythons() {
    let g = GatedModelError::new("owner/gated-tts", "gated: manual");
    assert_eq!(
        g.payload().dumps(),
        "{\"ok\": false, \"gated\": true, \"needs_login\": true, \"reason\": \"needs_hf_login\", \
         \"repo\": \"owner/gated-tts\", \"url\": \"https://huggingface.co/owner/gated-tts\", \"error\": \
         \"owner/gated-tts needs a Hugging Face login (it is gated or private). Kafka downloads models \
         without an account, so it cannot fetch this one: pick a model that is not gated.\"}"
    );
    assert_eq!(HfError::Gated(g).type_name(), "GatedModelError");
    assert_eq!(HfError::Cancelled.to_string(), "cancelled");
}

#[test]
fn model_manager_resolution_persistence_and_delete() {
    let tmp = TempDir::new("mm");
    let bundled = make_fake_model(
        &tmp.path().join("bundled").join("Qwen--Qwen3-TTS-12Hz-1.7B-Base"),
        "qwen-1.7b",
    );
    let state = tmp.path().join("state");
    let mm = ModelManager::new(&state, Some(&bundled), None);
    assert_eq!(mm.bundled_models_dir(), Some(tmp.path().join("bundled").as_path()));

    assert_eq!(mm.active_id(), "qwen-1.7b");
    let rows = mm.list_models();
    let ids: Vec<&str> = rows.iter().map(|r| str_of(r, "id")).collect();
    assert_eq!(ids, ["qwen-1.7b", "qwen-0.6b", "luxtts"]);
    assert_eq!(
        rows[0].dumps(),
        r#"{"id": "qwen-1.7b", "name": "Qwen3-TTS 1.7B", "badge": "HERO QUALITY", "tagline": "Richest Kafka likeness and emotional delivery (bundled default).", "repo": "Qwen/Qwen3-TTS-12Hz-1.7B-Base", "backend": "qwen", "size_gb": 4.5, "vram_gb": 4.2, "speed_hint": "1.7x RT", "installed": true, "active": true, "downloading": false, "download_pct": 100, "download_status": "", "download_error": "", "can_delete": false}"#
    );
    assert_eq!(rows[2].get("installed"), Some(&Json::Bool(false)));
    assert_eq!(rows[2].get("download_pct"), Some(&Json::Int(0)));

    let lux_dir = make_fake_model(&mm.user_folder(&spec("luxtts")), "luxtts");
    assert_eq!(mm.resolve_path(&spec("luxtts")), Some(lux_dir.clone()));
    assert!(mm.is_user_deletable(&spec("luxtts")));
    mm.save_active_id("luxtts");
    assert_eq!(
        fs::read_to_string(state.join("active-model.json")).unwrap(),
        "{\n  \"model_id\": \"luxtts\"\n}"
    );
    assert!(!state.join("active-model.tmp").exists());

    let mm2 = ModelManager::new(&state, Some(&bundled), None);
    assert_eq!(mm2.active_id(), "luxtts");
    assert_eq!(
        mm2.active_checkpoint_and_backend(),
        (lux_dir.to_string_lossy().into_owned(), "luxtts".to_string())
    );
    assert_eq!(mm2.check_activatable(&spec("luxtts")), (true, String::new()));

    let (ok, msg) = mm2.delete_model("luxtts");
    assert!(!ok);
    assert_eq!(msg, "switch away from LuxTTS Turbo before deleting it");
    mm2.save_active_id("qwen-1.7b");
    assert_eq!(mm2.delete_model("luxtts"), (true, "deleted LuxTTS Turbo".to_string()));
    assert!(!lux_dir.exists());
    assert_eq!(
        mm2.delete_model("luxtts"),
        (
            false,
            "LuxTTS Turbo is bundled or not downloaded in user storage".to_string()
        )
    );
    assert_eq!(mm2.delete_model("nope"), (false, "unknown model 'nope'".to_string()));

    // A saved model that is no longer installed falls back to the default; so does a broken file.
    mm2.save_active_id("qwen-0.6b");
    assert_eq!(ModelManager::new(&state, Some(&bundled), None).active_id(), "qwen-1.7b");
    fs::write(state.join("active-model.json"), "[1, 2]").unwrap();
    assert_eq!(ModelManager::new(&state, Some(&bundled), None).active_id(), "qwen-1.7b");

    // Without a bundled checkpoint and nothing installed: the repository name.
    let bare = ModelManager::new(&tmp.path().join("bare"), None, None);
    assert_eq!(
        bare.active_checkpoint_and_backend(),
        ("Qwen/Qwen3-TTS-12Hz-1.7B-Base".to_string(), "qwen".to_string())
    );
    assert_eq!(
        bare.check_activatable(&spec("qwen-0.6b")),
        (false, "model qwen-0.6b is not installed yet".to_string())
    );
    assert_eq!(bare.downloading_summary(), None);
    assert_eq!(
        bare.hf_status().dumps(),
        r#"{"downloading": false, "repo": null, "pct": 0, "status": "", "error": "", "error_kind": "", "needs_login": false, "installed_hf": []}"#
    );
    assert!(!bare.cancel_download());
}

#[test]
fn hf_active_id_persistence_and_custom_voice_guard() {
    let tmp = TempDir::new("hfactive");
    let bundled = make_fake_model(
        &tmp.path().join("bundled").join("Qwen--Qwen3-TTS-12Hz-1.7B-Base"),
        "qwen-1.7b",
    );
    write(
        &bundled.join("config.json"),
        r#"{"model_type": "qwen3_tts", "tts_model_type": "base"}"#,
    );
    let state = tmp.path().join("state");
    let mm = ModelManager::new(&state, Some(&bundled), None);
    let catalog_ids: Vec<String> = catalog().iter().map(|m| m.id.clone()).collect();
    let ids =
        |mm: &ModelManager| -> Vec<String> { mm.list_models().iter().map(|r| str_of(r, "id").to_string()).collect() };
    assert_eq!(ids(&mm), catalog_ids);

    let hf_base = mm.models_dir().join("SomeOrg--My-Qwen-Base");
    write(
        &hf_base.join("config.json"),
        r#"{"model_type": "qwen3_tts", "tts_model_type": "base"}"#,
    );
    fs::write(hf_base.join("model.safetensors"), b"weights").unwrap();

    let spec_base = mm.resolve_spec_by_id("hf:SomeOrg/My-Qwen-Base").unwrap();
    assert_eq!(spec_base.id, "hf:SomeOrg/My-Qwen-Base");
    assert_eq!(spec_base.name, "My-Qwen-Base");
    assert_eq!(spec_base.tagline, "Hugging Face model (SomeOrg/My-Qwen-Base).");
    assert_eq!(spec_base.required_files, ["config.json"]);
    assert_eq!(mm.check_activatable(&spec_base), (true, String::new()));
    mm.save_active_id(&spec_base.id);

    let mm2 = ModelManager::new(&state, Some(&bundled), None);
    assert_eq!(mm2.active_id(), "hf:SomeOrg/My-Qwen-Base");
    assert_eq!(
        mm2.active_checkpoint_and_backend(),
        (hf_base.to_string_lossy().into_owned(), "qwen".to_string())
    );
    assert_eq!(ids(&mm2), catalog_ids);

    let hf_cv = mm2.models_dir().join("Qwen--Qwen3-TTS-12Hz-1.7B-CustomVoice");
    write(
        &hf_cv.join("config.json"),
        r#"{"model_type": "qwen3_tts", "tts_model_type": "custom_voice"}"#,
    );
    fs::write(hf_cv.join("model.safetensors"), b"weights").unwrap();
    let spec_cv = mm2
        .resolve_spec_by_id("hf:Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice")
        .unwrap();
    let (ok, err) = mm2.check_activatable(&spec_cv);
    assert!(!ok);
    assert_eq!(
        err,
        "model Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice has tts_model_type='custom_voice'; only Qwen3-TTS 'base' \
         models support Kafka voice cloning (--ref-audio)"
    );

    // What /hf/status and /hf/search see installed.
    let installed: Vec<String> = mm2.installed_hf_repos().into_iter().collect();
    assert_eq!(
        installed,
        [
            "Qwen/Qwen3-TTS-12Hz-1.7B-Base",
            "Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice",
            "SomeOrg/My-Qwen-Base"
        ]
    );
    let listed: Vec<String> = mm2.list_installed_hf().iter().map(Json::dumps).collect();
    assert_eq!(
        listed,
        [
            r#"{"repo": "Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice", "name": "Qwen3-TTS-12Hz-1.7B-CustomVoice", "local_id": "hf:Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice", "runtime_support": "external_only", "runtime_label": "Downloadable (Qwen 'custom_voice', no zero-shot cloning)", "active": false}"#,
            r#"{"repo": "SomeOrg/My-Qwen-Base", "name": "My-Qwen-Base", "local_id": "hf:SomeOrg/My-Qwen-Base", "runtime_support": "native_qwen", "runtime_label": "1-Click Hot-Swap Supported", "active": true}"#,
        ]
    );

    assert!(mm2.delete_model("hf:Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice").0);
    assert!(!hf_cv.exists());
}

#[test]
fn resolves_specs_by_id() {
    let tmp = TempDir::new("specs");
    let mm = ModelManager::new(tmp.path(), None, None);
    assert_eq!(mm.resolve_spec_by_id("hf:YatharthS/LuxTTS").unwrap().id, "luxtts");
    assert_eq!(
        mm.resolve_spec_by_id(" HF:qwen/qwen3-tts-12hz-1.7b-base").unwrap().id,
        "qwen-1.7b"
    );
    assert_eq!(mm.resolve_spec_by_id("hf:../evil"), None);
    assert_eq!(mm.resolve_spec_by_id("hf:"), None);
    assert_eq!(mm.resolve_spec_by_id("other"), None);
    assert_eq!(mm.resolve_spec_by_id("h"), None);

    let lux = mm.build_hf_spec("yatharths/luxtts").unwrap();
    assert_eq!(lux.backend, "luxtts");
    assert_eq!(lux.files, spec("luxtts").files);
    assert_eq!(lux.folder_name, "yatharths--luxtts");
    assert!(mm.build_hf_spec("bad").is_err());

    // A missing catalog id falls back to the first catalog model.
    mm.save_active_id("gone");
    assert_eq!(mm.active_spec().id, "qwen-1.7b");
}

#[test]
fn hf_download_refuses_invalid_repositories() {
    let tmp = TempDir::new("invalid");
    let mm = ModelManager::new(tmp.path(), None, None);
    for bad in ["badrepo", "../evil", "a/../../evil", "a/b/c", ". /x"] {
        let (status, payload) = mm.start_hf_download(bad);
        assert_eq!(status, 400, "{bad}");
        assert_eq!(payload.get("ok"), Some(&Json::Bool(false)));
        assert!(str_of(&payload, "error").contains(bad));
    }
    assert!(!mm.hf_status().get("downloading").unwrap().truthy());
}

#[test]
fn checks_disk_space_against_the_disk() {
    let _env = hooks::env_lock();
    let tmp = TempDir::new("disk");
    assert!(check_disk_space(&tmp.path().join("a").join("b"), 0).is_ok());
    let err = check_disk_space(tmp.path(), i128::from(u64::MAX)).unwrap_err();
    assert!(matches!(err, HfError::Invalid(ref m) if m.starts_with("insufficient disk space: need ~")));
}

#[cfg(feature = "test-hooks")]
mod with_a_stand_in_hugging_face;

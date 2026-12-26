//! A kit without Python must stay that way, including on a PC that used the Alpha.
use super::*;
use crate::server::log::Log;

fn voice(folder: &Path) {
    write(&folder.join("sovits-onnx.json"), "{}");
    write(&folder.join("voice.json"), "{}");
}

fn native(dir: &Path) -> ModelManager {
    let own = OwnVoices::in_folder(&dir.join("own"), |folder| {
        read_json_file(&folder.join("sovits-onnx.json")).is_some()
    });
    ModelManager::native(&dir.join("state"), &dir.join("voices").join(SOVITS), own)
}

fn saved(mm: &ModelManager) -> Json {
    read_json_file(mm.state_file()).unwrap()
}

#[test]
fn fresh_or_broken_install_keeps_the_public_card_and_worker() {
    let tmp = TempDir::new("native");
    let public = tmp.path().join("voices").join(SOVITS);
    let command = (public.to_string_lossy().into_owned(), SOVITS.to_string());
    voice(&tmp.path().join("own/Another"));
    for file in [None, Some("sovits-onnx.json"), Some("voice.json")] {
        if let Some(name) = file {
            voice(&public);
            fs::remove_file(public.join(name)).unwrap();
        }
        let mm = native(tmp.path());
        assert!(mm.is_native());
        assert_eq!(mm.active_id(), SOVITS);
        assert_eq!(mm.active_checkpoint_and_backend(), command);
        let rows = mm.list_models();
        assert_eq!(rows.len(), 2);
        assert_eq!(str_of(&rows[0], "id"), SOVITS);
        assert_eq!(str_of(&rows[0], "name"), "GPT-SoVITS v2 Pro");
        assert_eq!(str_of(&rows[0], "badge"), "INCLUDED");
        assert_eq!(rows[0].get("installed"), Some(&Json::Bool(false)));
        assert!(str_of(&rows[0], "download_error").contains("Reinstall"));
        assert_eq!(str_of(&rows[1], "name"), "Another");
        assert!(!mm.check_activatable(&mm.active_spec()).0);
        assert!(!mm.start_download(mm.active_spec(), None).0);
        assert!(!mm.delete_model(SOVITS).0);
    }

    voice(&public);
    write(&public.join("sovits-onnx.json"), "{");
    let mm = native(tmp.path());
    assert_eq!(mm.active_checkpoint_and_backend(), command);
    assert!(!mm.check_activatable(&mm.active_spec()).0);
    assert!(str_of(&mm.list_models()[0], "download_error").contains("Reinstall"));
    voice(&public);
    assert!(mm.check_activatable(&mm.active_spec()).0);
    assert_eq!(mm.resolve_path(&mm.active_spec()), Some(public));
    let row = &mm.list_models()[0];
    assert_eq!(row.get("installed"), Some(&Json::Bool(true)));
    assert_eq!(row.get("active"), Some(&Json::Bool(true)));
    assert_eq!(row.get("can_delete"), Some(&Json::Bool(false)));
    assert_eq!(str_of(row, "download_error"), "");
}

#[test]
fn saved_personal_voice_is_kept_only_if_the_export_still_works() {
    let tmp = TempDir::new("native-own");
    let folder = tmp.path().join("own").join("Personal");
    voice(&folder);
    voice(&tmp.path().join("voices").join(SOVITS));
    let mm = native(tmp.path());
    let own = mm.listed().pop().unwrap();
    assert_eq!(own.label(), "Personal");
    mm.save_active_id(&own.id.to_uppercase());
    let again = native(tmp.path());
    assert_eq!(again.active_spec(), own);
    assert_eq!(
        again.active_checkpoint_and_backend(),
        (folder.to_string_lossy().into_owned(), SOVITS.into())
    );
    assert!(!again.delete_model(&own.id).0);
    for id in ["qwen-1.7b", "luxtts", "hf:some/model", "demo", "", "sovits-v2pro:gone"] {
        again.save_active_id(id);
        assert_eq!(again.active_id(), own.id);
        assert_eq!(saved(&again), Json::obj().with("model_id", &own.id));
    }

    voice(&tmp.path().join("own/Alternative"));
    write(&folder.join("sovits-onnx.json"), "{");
    let repaired = native(tmp.path());
    assert_eq!(repaired.active_id(), SOVITS);
    assert_eq!(saved(&repaired), Json::obj().with("model_id", SOVITS));
    repaired.save_active_id(&own.id);
    assert_eq!(repaired.active_id(), SOVITS);
    voice(&folder);
    repaired.save_active_id(&own.id);
    fs::remove_dir_all(&folder).unwrap();
    assert_eq!(native(tmp.path()).active_id(), SOVITS);
}

#[test]
fn older_kits_choices_migrate_without_touching_installed_models_or_engines() {
    let tmp = TempDir::new("native-upgrade");
    let root = tmp.path();
    voice(&root.join("voices").join(SOVITS));
    let engines = root.join("server/engines");
    let module = engines.join("demo/demo.py");
    write(&module, "# untouched");
    write(
        &engines.join("demo/engine.json"),
        r#"{"id":"demo","name":"Demo","module":"demo","class":"Demo","enabled":true}"#,
    );
    let log = Arc::new(Log::open(&root.join("server.log"), false));
    let old = ModelManager::new(&root.join("state"), None, None).with_engines(&engines, log.clone());
    assert!(!old.is_native());
    for spec in catalog() {
        make_fake_model(&old.user_folder(spec), &spec.id);
    }
    let external = old.build_hf_spec("some/model").unwrap();
    let downloaded = old.user_folder(&external);
    write(&downloaded.join("config.json"), "{}");
    write(&downloaded.join("weights.bin"), "weights");
    assert!(old.installed_hf_repos().contains("some/model"));

    for id in [
        "qwen-1.7b",
        "qwen-0.6b",
        "luxtts",
        "demo",
        "hf:some/model",
        "HF:YatharthS/LuxTTS",
    ] {
        let stale = old.resolve_spec_by_id(id).unwrap();
        assert!(old.resolve_path(&stale).is_some());
        old.save_active_id(id);
        let mm = native(root).with_engines(&engines, log.clone());
        assert_eq!(mm.active_id(), SOVITS);
        assert_eq!(saved(&mm), Json::obj().with("model_id", SOVITS));
        assert_eq!(mm.listed(), [mm.active_spec()]);
        assert!(mm.engine_specs().is_empty());
        assert!(mm.installed_hf_repos().is_empty());
        assert_eq!(mm.hf_status().get("installed_hf"), Some(&Json::Array(vec![])));
        assert_eq!(mm.resolve_spec_by_id(id), None);
        assert_eq!(mm.resolve_path(&stale), None);
        assert!(!mm.is_user_deletable(&stale));
        assert!(!mm.delete_model(id).0);
        assert!(mm.build_hf_spec(&stale.repo).is_err());
        assert_eq!(mm.start_hf_download(&stale.repo).0, 400);
        assert!(!mm.start_download(stale.clone(), None).0);
        assert!(mm.downloading_summary().is_none());
        assert!(old.resolve_path(&stale).is_some());
    }
    assert_eq!(fs::read_to_string(&module).unwrap(), "# untouched");
    assert_eq!(fs::read_to_string(downloaded.join("weights.bin")).unwrap(), "weights");

    for broken in ["{", "[]", r#"{"model_id":5}"#] {
        write(old.state_file(), broken);
        assert_eq!(native(root).active_id(), SOVITS);
        assert_eq!(saved(&old), Json::obj().with("model_id", SOVITS));
    }
}

#[test]
fn interrupted_saves_and_links_cannot_damage_another_file() {
    let tmp = TempDir::new("native-interrupted");
    let root = tmp.path();
    let public = root.join("voices").join(SOVITS);
    voice(&public);
    let old = ModelManager::new(&root.join("state"), None, None);
    old.save_active_id("luxtts");
    let scratch = old.state_file().with_extension("tmp");
    write(&scratch, "{");
    assert_eq!(saved(&native(root)), Json::obj().with("model_id", SOVITS));
    assert!(!scratch.exists());

    // Hard links work without special permissions on Windows. Neither the temporary name nor
    // the destination can cause the voice file itself to be opened for writing.
    let keep = public.join("voice.json");
    for link in [scratch.as_path(), old.state_file()] {
        old.save_active_id("qwen-1.7b");
        if link == old.state_file() {
            fs::remove_file(link).unwrap();
        }
        fs::hard_link(&keep, link).unwrap();
        assert_eq!(saved(&native(root)), Json::obj().with("model_id", SOVITS));
        assert_eq!(fs::read_to_string(&keep).unwrap(), "{}");
        assert!(!scratch.exists());
    }
}

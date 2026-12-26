//! The previews' answers for the Models tab and the live readout (`app/ui/dev/models.json`, used by
//! `dev/mock.js` and `tools/shot_app.js`) must be what the app itself makes of the same server answers.
//! `KAFKA_UPDATE_MOCK=1 cargo test -p kafka_app_core --test mock_models` writes them.

use std::fs;
use std::path::Path;

use kafka_app_core::health::live_status;
use kafka_app_core::models::{self, Answer, HfSearch, IDLE_CHIPS, ModelsPanel, STABILITY_PRESETS};
use kafka_app_core::server::models::{ModelSpec, VOICE_NOT_WHOLE};
use kafka_app_core::sysstats::{self, GpuReading};
use serde_json::{Map, Value, json};

const STATES: [&str; 4] = ["ready", "loading", "piper", "offline"];

fn answer(v: &Value) -> Answer {
    if v.is_null() {
        Answer::no_answer("connection refused")
    } else {
        Answer::reply(200, v.clone())
    }
}

fn to(v: impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}

/// What each command answers in one state, from what the server says in it.
fn answers(server: &Value, health: Option<&Value>, last_list: &Value) -> Value {
    let online = !server["models"].is_null();
    let active_id = models::active_id(health);
    let list = &server["models"]["models"];
    let mut out = Map::new();

    // Offline, the tab shows the last list it read: the previews' ready list.
    let panel = if online {
        let state = health
            .and_then(|h| h.get("state"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        models::models_panel_in(Some(list), state)
    } else {
        models::models_offline(Some(last_list))
    };
    out.insert("models_panel".into(), to(panel));

    // A card's button: the server switches (its list then has that model active), or Remove deletes it.
    let (mut uses, mut removes) = (Map::new(), Map::new());
    let ids: Vec<String> = list
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| m["id"].as_str().unwrap().to_string())
        .collect();
    for id in &ids {
        let id = id.as_str();
        let reply = |f: &dyn Fn(&mut Value)| {
            if !online {
                return Answer::no_answer("connection refused");
            }
            let mut l = list.clone();
            for m in l.as_array_mut().unwrap() {
                f(m);
            }
            Answer::reply(200, json!({"ok": true, "action": "switched", "model": id, "models": l}))
        };
        let switched = reply(&|m| {
            let me = m["id"] == id;
            m["active"] = json!(me);
            if me {
                m["installed"] = json!(true);
                m["can_delete"] = json!(false);
            }
        });
        uses.insert(id.into(), to(models::model_switched(&switched)));
        let removed = reply(&|m| {
            if m["id"] == id {
                m["installed"] = json!(false);
                m["can_delete"] = json!(false);
            }
        });
        removes.insert(id.into(), to(models::model_removed(&removed)));
    }
    out.insert("model_use".into(), Value::Object(uses));
    out.insert("model_remove".into(), Value::Object(removes));

    let vs = &server["voice_settings"];
    out.insert(
        "voice_settings".into(),
        to(if online {
            models::voice_settings_view(Some(vs))
        } else {
            models::voice_settings_offline()
        }),
    );
    let set = |change: &Value| {
        let mut body = vs.clone();
        if !online {
            return Answer::no_answer("connection refused");
        }
        for (k, v) in change.as_object().unwrap() {
            body[k] = v.clone();
        }
        body["ok"] = json!(true);
        body["restarting"] = json!(change.get("consistency").is_some());
        body["resting"] = json!(false);
        Answer::reply(200, body)
    };
    let mut stab = Map::new();
    for (p, _, _) in STABILITY_PRESETS {
        stab.insert(
            p.into(),
            to(models::stability_set(&set(&json!({"consistency": p})), Some(vs))),
        );
    }
    out.insert("set_stability".into(), Value::Object(stab));
    let mut idle = Map::new();
    for (m, _, _) in IDLE_CHIPS {
        idle.insert(
            m.to_string(),
            to(models::idle_set(&set(&json!({"idle_unload_minutes": m})), Some(vs))),
        );
    }
    out.insert("set_idle_unload".into(), Value::Object(idle));
    let unloaded = if online {
        json!({"ok": true, "state": "unloaded", "ended_pid": 4242})
    } else {
        Value::Null
    };
    out.insert("free_vram".into(), to(models::vram_freed(&answer(&unloaded), false)));
    out.insert(
        "hardware_line".into(),
        to(models::hardware_line(online.then_some(&server["hardware"]))),
    );

    // Find more voices: the search, a download of the first row that can be downloaded (the mock answers it for
    // any row), while it runs, its end or its cancel, and Use.
    let mut hf = HfSearch::default();
    out.insert(
        "hf_search".into(),
        to(hf.searched(&answer(&server["hf_search"]), &active_id)),
    );
    let status = answer(&server["hf_status"]);
    out.insert("hf_status".into(), to(hf.clone().status(&status, &active_id)));
    let (mut started, mut running, mut done, mut cancelled) = (Map::new(), Map::new(), Map::new(), Map::new());
    let repos: Vec<String> = server["hf_search"]["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| models::hf_action(r, &active_id).kind == models::ActionKind::Download)
        .map(|r| r["repo"].as_str().unwrap().to_string())
        .take(1)
        .collect();
    for repo in &repos {
        let mut h = hf.clone();
        // A server may refuse (`server.<state>.hf_download`: its code and body), as one busy with a download.
        if let Some(refusal) = server.get("hf_download") {
            let code = refusal["code"].as_u64().unwrap() as u16;
            started.insert(
                repo.clone(),
                to(h.download_started(&Answer::reply(code, refusal["body"].clone()), &active_id)),
            );
            continue;
        }
        let ok = json!({"ok": true, "repo": repo, "status": format!("Downloading {repo}...")});
        started.insert(repo.clone(), to(h.download_started(&answer(&ok), &active_id)));
        let ended = |error: &str| {
            let mut body = server["hf_status"].clone();
            body["downloading"] = json!(false);
            body["error"] = json!(error);
            if error.is_empty() {
                body["installed_hf"].as_array_mut().unwrap().push(json!({"repo": repo}));
            }
            body
        };
        let mut body = server["hf_status"].clone();
        body["downloading"] = json!(true);
        body["repo"] = json!(repo);
        body["pct"] = json!(37);
        body["status"] = json!("Downloading model.safetensors");
        running.insert(repo.clone(), to(h.clone().status(&answer(&body), &active_id)));
        done.insert(repo.clone(), to(h.clone().status(&answer(&ended("")), &active_id)));
        cancelled.insert(repo.clone(), to(h.status(&answer(&ended("cancelled")), &active_id)));
    }
    if !online {
        started.insert(
            "*".into(),
            to(hf.clone().download_started(&Answer::no_answer("refused"), &active_id)),
        );
    }
    out.insert("hf_download".into(), Value::Object(started));
    out.insert("hf_running".into(), Value::Object(running));
    out.insert("hf_done".into(), Value::Object(done));
    out.insert("hf_cancelled".into(), Value::Object(cancelled));
    let mut uses = Map::new();
    for r in server["hf_search"]["results"].as_array().into_iter().flatten() {
        let id = r["local_id"].as_str().unwrap();
        let ok = json!({"ok": true, "action": "switched", "model": id});
        uses.insert(id.into(), to(models::hf_used(&answer(&ok))));
    }
    out.insert("hf_use".into(), Value::Object(uses));

    out.insert("system_stats".into(), stats(server, health));
    Value::Object(out)
}

/// The readout, from the PC's numbers and the frame's /health.
fn stats(server: &Value, health: Option<&Value>) -> Value {
    let s = &server["stats"];
    let gpu = GpuReading {
        name: s["gpu"]["name"].as_str().unwrap().into(),
        busy_pct: s["gpu"]["busy_pct"].as_f64(),
        used_bytes: s["gpu"]["used_bytes"].as_u64(),
        total_bytes: s["gpu"]["total_bytes"].as_u64(),
    };
    to(sysstats::system_stats(s["cpu_pct"].as_f64(), Some(&gpu), health))
}

/// The cards with a voice of the player's own, as the Rust server lists it (`ModelSpec::own_voice`), and the hint
/// while the Python one runs, each with its `/health` and the readout (`index.html?own=...`). `ready`: the kit's voice.
fn own_voice(list: &Value, server: &Value, ready: &Value) -> Value {
    let scene = |panel: ModelsPanel, health: Option<&Value>| {
        let mut settings = server["voice_settings"].clone();
        let status = live_status(health, 41729, "there");
        if status.sovits && health.is_some_and(|h| h["backend"] == "sovits-v2pro (CPU)") {
            settings["idle_unload_minutes"] = json!(0); // the processor's own rest time: none
        }
        let settings = match health {
            Some(_) => models::voice_settings_view(Some(&settings)),
            None => models::voice_settings_offline(),
        };
        json!({"models_panel": to(panel), "health": health, "status": to(&status), "voice_settings": to(settings),
            "free_vram": to(models::vram_freed(&answer(&json!({"ok": true})), status.sovits)),
            "system_stats": stats(server, health)})
    };
    let personal_card = |installed: bool, active: bool| {
        let spec = ModelSpec::own_voice(Path::new("My Kafka"), "sovits-v2pro:0a1b2c3d4e5f");
        json!({"id": spec.id, "name": spec.label(), "badge": spec.badge, "tagline": spec.tagline,
            "repo": spec.repo, "backend": spec.backend, "size_gb": spec.size_gb, "vram_gb": spec.vram_gb,
            "speed_hint": spec.speed_hint, "installed": installed, "active": active, "downloading": false,
            "download_pct": 0, "download_status": "",
            "download_error": if installed { "" } else { VOICE_NOT_WHOLE }, "can_delete": false})
    };
    let with_mine = |installed: bool, active: bool| {
        let mut l = list.clone();
        let rows = l.as_array_mut().unwrap();
        for m in rows.iter_mut().filter(|_| active) {
            m["active"] = json!(false);
        }
        rows.push(personal_card(installed, active));
        l
    };
    let with = |installed: bool, active: bool, health: &Value| {
        let state = health["state"].as_str().unwrap();
        scene(
            models::models_panel_in(Some(&with_mine(installed, active)), state),
            Some(health),
        )
    };
    let mine = |state: &str, more: Value| {
        let mut h = ready.clone();
        let fields = h.as_object_mut().unwrap();
        fields.extend(
            json!({"state": state, "backend": "sovits-v2pro", "model_id": "sovits-v2pro:0a1b2c3d4e5f",
                "model_name": "GPT-SoVITS v2 Pro", "voice": if state == "ready" { "qwen" } else { "piper" }})
            .as_object()
            .unwrap()
            .clone(),
        );
        fields.extend(more.as_object().unwrap().clone());
        with(true, true, &h)
    };
    let picked = |state: &str, backend: &str, why: Value| {
        mine(
            state,
            json!({"backend": backend, "worker": {"pid": 4242, "starts": 1, "status": why}}),
        )
    };
    // She has said nothing yet: a load that goes on for `secs`, or one that failed.
    let waiting = |state: &str, error: Value, secs: u32| {
        mine(
            state,
            json!({"error": error, "loading_s": secs, "last_load_s": 25, "speed": 0, "lines": 0, "cache_hits": 0,
                "lines_by_voice": {"qwen": 0, "piper": 3}}),
        )
    };
    let slow = "DirectML: ONNX Runtime: too slow: 1.40 s of work for a second of speech";
    let python = ModelsPanel {
        hint: models::own_voice_hint(Some(list), true),
        ..models::models_panel_in(Some(list), "ready")
    };
    let mut scenes = json!({
        "offered": with(true, false, ready),
        "incomplete": with(false, false, ready),
        "card": picked("ready", "sovits-v2pro (DirectML)", Value::Null),
        "processor": picked("ready", "sovits-v2pro (CPU)", json!(slow)),
        "resting": picked("idle", "sovits-v2pro", json!("ended to free memory; the next line starts it")),
        "loading": waiting("loading", Value::Null, 12),
        "backup": waiting("error", json!("the voice's files cannot be read; starting it again in 40 s"), 0),
        "offline": scene(models::models_offline(Some(&with_mine(true, true))), None),
        "python": scene(python, Some(ready)),
        "native-cold": scene(models::models_offline(None), None),
    });

    // The included voice, on its own or alongside a personal export. The worker reports the same
    // device and reason as it does with a personal export.
    for (preview, source) in [
        ("native-only", "card"),
        ("native-card", "card"),
        ("native-personal", "card"),
        ("native-processor", "processor"),
        ("native-loading", "loading"),
        ("native-resting", "resting"),
        ("native-backup", "backup"),
        ("native-repair", "backup"),
        ("native-offline", "offline"),
    ] {
        let personal = preview == "native-personal";
        let broken = preview == "native-repair";
        let mut list = json!([{
            "id":"sovits-v2pro", "name":"GPT-SoVITS v2 Pro", "badge":"INCLUDED",
            "tagline":"Included with Koaxia TTS. Runs on your graphics card or processor.",
            "repo":"kit/sovits-v2pro", "backend":"sovits-v2pro", "installed":!broken, "active":!personal,
            "download_error": if broken { "The included voice is missing or incompatible. Reinstall Koaxia TTS to restore it." } else { "" }
        }]);
        if preview != "native-only" {
            list.as_array_mut().unwrap().push(personal_card(true, personal));
        }
        let mut health = scenes[source]["health"].clone();
        scenes[preview] = if health.is_null() {
            scene(models::models_offline(Some(&list)), None)
        } else {
            if !personal {
                health["model_id"] = json!("sovits-v2pro");
            }
            let panel = models::models_panel_in(Some(&list), health["state"].as_str().unwrap());
            scene(panel, Some(&health))
        };
    }
    scenes
}

#[test]
fn mock_models_answers_are_what_core_computes() {
    let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/dev");
    let path = dev.join("models.json");
    let mut data: Value = serde_json::from_str(&fs::read_to_string(&path).expect("ui/dev/models.json")).expect("JSON");
    let health: Value = serde_json::from_str(&fs::read_to_string(dev.join("health.json")).unwrap()).unwrap();
    let mut want = Map::new();
    for state in STATES {
        let h = &health["states"][state]["health"];
        let last = &data["server"]["ready"]["models"]["models"];
        want.insert(
            state.into(),
            answers(&data["server"][state], (!h.is_null()).then_some(h), last),
        );
    }
    let want = Value::Object(want);
    let own = own_voice(
        &data["server"]["ready"]["models"]["models"],
        &data["server"]["ready"],
        &health["states"]["ready"]["health"],
    );
    if std::env::var_os("KAFKA_UPDATE_MOCK").is_some() {
        data["answers"] = want;
        data["own_voice"] = own;
        fs::write(&path, write(&data)).unwrap();
        return;
    }
    assert!(
        data["own_voice"] == own,
        "ui/dev/models.json's own_voice: KAFKA_UPDATE_MOCK=1, as below"
    );
    for state in STATES {
        assert!(
            data["answers"][state] == want[state],
            "ui/dev/models.json's {state} answers are not what core computes: \
             run KAFKA_UPDATE_MOCK=1 cargo test -p kafka_app_core --test mock_models"
        );
    }
}

/// The file as it is kept: the server's answers indented, each command's answer on one line.
fn write(data: &Value) -> String {
    let line = |v: &Value| serde_json::to_string(v).unwrap();
    let mut out = format!("{{\n \"_about\": {},\n \"server\": {{\n", line(&data["_about"]));
    let server: Vec<String> = STATES
        .iter()
        .map(|s| format!("  \"{s}\": {}", line(&data["server"][s])))
        .collect();
    out += &server.join(",\n");
    out += "\n },\n \"answers\": {\n";
    let answers: Vec<String> = STATES
        .iter()
        .map(|s| {
            let cmds: Vec<String> = data["answers"][s]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| format!("   \"{k}\": {}", line(v)))
                .collect();
            format!("  \"{s}\": {{\n{}\n  }}", cmds.join(",\n"))
        })
        .collect();
    out += &answers.join(",\n");
    out += "\n },\n \"own_voice\": {\n";
    let own: Vec<String> = data["own_voice"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| format!("  \"{k}\": {}", line(v)))
        .collect();
    out += &own.join(",\n");
    out + "\n }\n}\n"
}

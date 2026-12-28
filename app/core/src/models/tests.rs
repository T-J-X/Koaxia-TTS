//! The Models tab's rules, from `install/tests/test_models_tab.py` (which runs the same functions of
//! `helper-ui.ps1` in PowerShell), fed with the server's own output: `fixture.json` holds what
//! `server/kafkatts/models.py` answers for the five Hugging Face entries that test uses.

use super::*;
use serde_json::json;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixture.json")).unwrap()
}

fn search_answer() -> Answer {
    Answer::reply(200, fixture()["search"].clone())
}

fn row<'a>(view: &'a HfView, repo: &str) -> &'a HfRow {
    view.rows
        .iter()
        .find(|r| r.repo == repo)
        .unwrap_or_else(|| panic!("{repo} is not a row"))
}

// ---- test_result_rows_from_real_search_output ------------------------------------------------------------

#[test]
fn result_rows_from_real_search_output() {
    let mut hf = HfSearch::default();
    let got = hf.searched(&search_answer(), "luxtts");
    assert!(got.ok && got.failed.is_none());
    let view = got.view;

    let base = row(&view, "Qwen/Qwen3-TTS-12Hz-0.6B-Base");
    assert_eq!(
        (base.fit.text.as_str(), base.action.text.as_str()),
        ("RUNS GREAT", "DOWNLOAD")
    );
    assert_eq!(
        (base.action.kind, base.usable, base.action.enabled),
        (ActionKind::Download, true, true)
    );
    assert!(base.meta.contains("GB on disk") && base.meta.contains("GB VRAM") && base.meta.contains("apache-2.0"));
    assert_eq!(
        base.meta,
        "Qwen  \u{b7}  1.8 GB on disk  \u{b7}  ~2.6 GB VRAM  \u{b7}  apache-2.0"
    );
    assert!(base.note.text.contains(r"refs\kafka_ref_clean.wav"));
    assert_eq!(base.action_tip, "Download from Hugging Face");
    assert!(
        base.fit_tip.contains("fits"),
        "the badge's hint is the server's reason: {}",
        base.fit_tip
    );

    let custom = row(&view, "Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice");
    assert!(!custom.usable && custom.note.text.starts_with("Download only"));
    assert_eq!(custom.note.tone, Tone::Muted);

    let huge = row(&view, "someone/huge-tts");
    assert_eq!(
        (huge.fit.text.as_str(), huge.action.text.as_str(), huge.action.enabled),
        ("TOO BIG", "TOO BIG", false)
    );
    assert_eq!(huge.fit.tone, Tone::Bad);

    let locked = row(&view, "someone/locked-tts");
    assert_eq!(
        (
            locked.fit.text.as_str(),
            locked.action.text.as_str(),
            locked.action.enabled
        ),
        ("NEEDS LOGIN", "LOGIN NEEDED", false)
    );
    assert!(locked.note.text.contains("Hugging Face login"));
    assert_eq!((locked.note.tone, locked.action.tone), (Tone::Warn, Tone::Warn));
    assert_eq!(locked.action_tip, locked.note.text);

    let lux = row(&view, "YatharthS/LuxTTS");
    assert_eq!(
        (lux.action.text.as_str(), lux.action.enabled, lux.usable),
        ("ACTIVE", false, true)
    );

    // Those Kafka can speak with first, in the server's order; then the rest.
    let order: Vec<_> = view.rows.iter().map(|r| r.usable).collect();
    // (The huge and the gated repos are tagged qwen3_tts: the server counts them as Qwen.)
    assert_eq!(order, [true, true, true, true, false]);
    assert_eq!(view.rows.last().unwrap().repo, "Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice");
    assert_eq!(
        view.status,
        "Kafka can speak with 4 of these models. 1 more cannot clone her voice (tick the box to see them)."
    );
    assert_eq!(view.status_all, "5 models found. Kafka can speak with 4 of them.");
    assert_eq!(
        got.hardware.as_deref(),
        Some("This PC: RTX 3070 Ti 8 GB VRAM  \u{b7}  CPU 16 threads  \u{b7}  32 GB RAM  \u{b7}  200 GB free disk")
    );
}

// ---- test_installed_usable_model_says_use --------------------------------------------------------------------

#[test]
fn installed_usable_model_says_use() {
    let mut r = json!({"repo": "Qwen/Qwen3-TTS-12Hz-0.6B-Base", "runtime_support": "native_qwen", "compat_level": "fits",
        "gated": false, "installed": true, "downloading": false, "download_pct": 100, "local_id": "qwen-0.6b",
        "tags": [], "weights_gb": null, "est_vram_gb": null, "author": "Qwen"});
    let a = hf_action(&r, "qwen-1.7b");
    assert_eq!(
        (a.text.as_str(), a.kind, a.tone),
        ("USE MODEL", ActionKind::Use, Tone::Hi)
    );
    assert_eq!(hf_row(&r, "qwen-1.7b").action_tip, "Switch Kafka to this model");
    r["installed"] = json!(false);
    r["downloading"] = json!(true);
    r["download_pct"] = json!(42);
    let b = hf_action(&r, "qwen-1.7b");
    assert_eq!((b.text.as_str(), b.enabled), ("42%", false));
    let meta = hf_meta(&r);
    assert!(
        meta.contains("size unknown") && meta.contains("license not listed"),
        "{meta}"
    );
    // [int] in PowerShell rounds half to even.
    r["download_pct"] = json!(42.5);
    assert_eq!(hf_action(&r, "").text, "42%");
    // A downloaded model Kafka cannot speak with says so and does nothing.
    let other = json!({"runtime_support": "external_only", "installed": true, "local_id": "hf:a/b"});
    assert_eq!(hf_action(&other, "").text, "DOWNLOADED");
    assert!(!hf_action(&other, "").enabled);
    // The active model is compared without case (PowerShell's -eq), and only when Kafka can speak with it.
    let lux = json!({"runtime_support": "native_luxtts", "installed": true, "local_id": "LuxTTS"});
    assert_eq!(hf_action(&lux, "luxtts").text, "ACTIVE");
    assert_eq!(hf_action(&lux, "").text, "USE MODEL");
}

#[test]
fn fit_badges_and_meta() {
    let fit = |level: &str| hf_fit(&json!({ "compat_level": level })).text;
    assert_eq!(fit("fits"), "Runs great");
    assert_eq!(fit("tight"), "Runs");
    assert_eq!(fit("cpu_only"), "Runs");
    assert_eq!(fit("too_large"), "Too big");
    assert_eq!(fit("unknown"), "Size unknown");
    assert_eq!(fit("FITS"), "Runs great");
    let cpu = json!({"compat_level": "cpu_only", "weights_gb": 0.123, "est_vram_gb": 0.1, "tags": ["License:MIT"]});
    assert_eq!(hf_meta(&cpu), "0.12 GB on disk  \u{b7}  CPU only  \u{b7}  MIT");
    assert_eq!(
        hf_note(&json!({"runtime_support": "native_luxtts"})),
        r"LuxTTS: clones Kafka from refs\kafka_ref_short.wav (4.75 s)."
    );
}

// ---- test_hardware_line_and_settings_words ---------------------------------------------------------------------

#[test]
fn hardware_line_and_settings_words() {
    let hw = &fixture()["search"]["hardware"];
    let line = hardware_line(Some(hw));
    assert!(line.starts_with("This PC: RTX 3070 Ti 8 GB VRAM"), "{line}");
    assert!(line.contains("CPU 16 threads") && line.contains("32 GB RAM") && line.contains("200 GB free disk"));
    assert!(hardware_line(None).contains("start the TTS server"));
    let nogpu = json!({"gpu": {"name": "None / Unknown", "vram_total_gb": 0, "cuda_available": false}});
    assert!(hardware_line(Some(&nogpu)).contains("No GPU found"));
    let amd = json!({"gpu": {"name": "AMD Radeon RX 7800 XT", "vram_total_gb": 16, "cuda_available": false}, "ram": {"total_gb": 15.94}});
    assert_eq!(
        hardware_line(Some(&amd)),
        "This PC: AMD Radeon RX 7800 XT (no CUDA)  \u{b7}  15.9 GB RAM"
    );
    let quadro = json!({"gpu": {"name": "NVIDIA RTX A2000", "vram_total_gb": 5.99, "cuda_available": true}, "disk_free_gb": 12.5});
    assert_eq!(
        hardware_line(Some(&quadro)),
        "This PC: RTX A2000 6 GB VRAM  \u{b7}  12 GB free disk"
    );

    assert_eq!(
        ["deterministic", "consistent", "EXPRESSIVE", "odd"].map(stability_name),
        ["Steady", "Balanced", "Expressive", ""]
    );
    assert_eq!(idle_note(Some(0.0)), "Stays loaded");
    assert_eq!(idle_note(Some(10.0)), "Unloads after 10 idle min");
    assert_eq!(idle_note(Some(2.5)), "Unloads after 2.5 idle min");
    assert_eq!(idle_note(None), "");
}

#[test]
fn the_stability_names_are_the_server_presets() {
    // CONSISTENCY_PRESET_ORDER in server/kafkatts/backends.py, in its order.
    let backends = include_str!("../../../../server/kafkatts/backends.py");
    let line = backends
        .lines()
        .find(|l| l.starts_with("CONSISTENCY_PRESET_ORDER"))
        .unwrap();
    let server: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
    let ours: Vec<&str> = STABILITY_PRESETS.iter().map(|(p, _, _)| *p).collect();
    assert_eq!(ours, server);
    assert_eq!(
        STABILITY_PRESETS.map(|(_, n, _)| n),
        ["Steady", "Balanced", "Expressive"]
    );
    assert_eq!(IDLE_CHIPS.map(|(m, _, _)| m), [0, 5, 10, 30]);
}

#[test]
fn a_voice_of_the_players_own_is_a_card_like_no_other() {
    let row = |more: Value| {
        let mut m = json!({"id": "sovits-v2pro:0a1b2c3d4e5f", "name": "My Kafka", "badge": "YOUR VOICE",
            "repo": "voices/sovits-v2pro:0a1b2c3d4e5f", "backend": "sovits-v2pro", "tagline": "Your own.",
            "size_gb": 0.0, "vram_gb": 0.0, "speed_hint": "", "installed": true, "active": false, "can_delete": false});
        m.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        m
    };
    let mut list = fixture()["models"]["models"].clone();
    assert_eq!(own_voice_hint(Some(&list), false), None);
    assert_eq!(own_voice_hint(None, true), None, "nobody knows which server it is");
    assert!(own_voice_hint(Some(&list), true).unwrap().contains("ServerEngine"));
    list.as_array_mut().unwrap().push(row(json!({})));
    assert_eq!(own_voice_hint(Some(&list), true), None);
    let panel = models_panel(Some(&list));
    let mine = panel.cards.last().unwrap();
    assert_eq!(
        (mine.button.as_str(), mine.enabled, mine.locked),
        ("USE MODEL", true, false)
    );
    assert_eq!(
        (mine.name.as_str(), mine.spec.as_str(), mine.can_delete),
        ("My Kafka", "", false)
    );
    assert!(!panel.vram_note.contains("My Kafka"), "{}", panel.vram_note);
    assert!(!panel.sovits, "it is there, and another speaks");
    let mine = json!([row(json!({"active": true}))]);
    assert!(models_panel(Some(&mine)).sovits && models_offline(Some(&mine)).sovits);
    let freed = |code| vram_freed(&Answer::reply(code, json!({"ok": code == 200})), true).text;
    assert!(!format!("{}{}", freed(200), freed(500)).contains("VRAM"));
    assert!(may_use("sovits-v2pro:0a1b2c3d4e5f", Some(&list)));

    let not_whole = json!({"installed": false, "download_error": "Make it again."});
    let broken = card(&row(not_whole.clone()));
    assert_eq!((broken.button.as_str(), broken.enabled), ("INCOMPLETE", false));
    assert_eq!(broken.progress.unwrap().text, "Make it again.");
    let mut picked = row(not_whole);
    picked["active"] = json!(true);
    let picked = card(&picked);
    assert_eq!((picked.state, picked.progress.is_some()), (CardState::Active, true));
}

#[test]
fn native_list_lets_the_player_return_to_the_included_voice_without_a_download() {
    let mut list = json!([
        {"id":"sovits-v2pro", "name":"GPT-SoVITS v2 Pro", "repo":"kit/sovits-v2pro", "installed":true},
        {"id":"sovits-v2pro:123", "name":"Personal", "repo":"voices/sovits-v2pro:123", "installed":true, "active":true}
    ]);
    let panel = models_panel(Some(&list));
    assert!(panel.sovits);
    let included = &panel.cards[0];
    assert_eq!(included.button, "USE MODEL");
    assert!(included.enabled && !included.locked && !included.can_delete);
    assert_eq!(own_voice_hint(Some(&list), true), None);
    for id in ["sovits-v2pro", "sovits-v2pro:123"] {
        assert!(may_use(id, Some(&list)));
    }
    for id in ["qwen-1.7b", "luxtts", "hf:some/model", "sovits-v2pro:gone"] {
        assert!(!may_use(id, Some(&list)));
    }
    list[0]["installed"] = json!(false);
    list[0]["download_error"] = json!("Reinstall the kit.");
    assert!(!may_use("sovits-v2pro", Some(&list)));
    let broken = card(&list[0]);
    assert_eq!(broken.button, "INCOMPLETE");
    assert!(!broken.enabled && !broken.locked && broken.spec.is_empty());
    assert_eq!(broken.progress.unwrap().text, "Reinstall the kit.");
}

#[test]
fn every_model_the_server_lists_gets_a_card() {
    // Engines are data (owner, 2026-12-14): a model the server adds gets its own card, in the server's order.
    let mut list = fixture()["models"]["models"].clone();
    list.as_array_mut().unwrap().push(json!({"id": "sovits-v4", "name": "GPT-SoVITS v4", "badge": "NEW ENGINE",
        "tagline": "Another engine.", "vram_gb": 3.1, "speed_hint": "2x RT", "size_gb": 1.2, "installed": false,
        "active": false, "downloading": false, "download_pct": 0, "download_status": "", "download_error": "", "can_delete": false}));
    let panel = models_panel(Some(&list));
    let names: Vec<&str> = panel.cards.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        ["Qwen3-TTS 1.7B", "Qwen3-TTS 0.6B", "LuxTTS Turbo", "GPT-SoVITS v4"]
    );
    let new = &panel.cards[3];
    assert_eq!(
        (new.badge.as_str(), new.badge_tone, new.button.as_str()),
        ("NEW ENGINE", Tone::Muted, "DOWNLOAD")
    );
    assert_eq!(new.spec, "3.1 GB VRAM  \u{b7}  2x RT  \u{b7}  1.2 GB HF");
    assert_eq!(
        panel.vram_note,
        "VRAM in use: LuxTTS Turbo about 0.5 GB, Qwen3-TTS 0.6B about 2.2 GB, GPT-SoVITS v4 about 3.1 GB, \
         Qwen3-TTS 1.7B about 4.2 GB. Piper and the bridge use none."
    );
    // It can be picked: its id is one the tab sends, and the server's answer to it is drawn like any other.
    assert_eq!(clean_id("sovits-v4").as_deref(), Some("sovits-v4"));
    let mut switched = list.clone();
    for m in switched.as_array_mut().unwrap() {
        m["active"] = json!(m["id"] == "sovits-v4");
        m["downloading"] = json!(false);
    }
    let r = model_switched(&Answer::reply(
        200,
        json!({"ok": true, "action": "switched", "models": switched}),
    ));
    let p = r.panel.unwrap();
    assert_eq!(
        (p.cards[3].button.as_str(), p.note.text.as_str()),
        ("ACTIVE", "Active: GPT-SoVITS v4")
    );
    // An entry with no id is not a card.
    list.as_array_mut().unwrap().push(json!({"name": "nameless"}));
    assert_eq!(models_panel(Some(&list)).cards.len(), 4);
    // A native engine the tab does not know by name can still say Use.
    let r = json!({"runtime_support": "native_sovits", "installed": true, "local_id": "sovits-v4"});
    assert_eq!(hf_action(&r, "").text, "USE MODEL");
    assert!(hf_note(&r).contains(r"refs\kafka_ref_clean.wav"));
}

// ---- The cards (Update-ModelsPanel) ----------------------------------------------------------------------------

#[test]
fn cards_follow_the_server_list() {
    let f = fixture();
    let panel = models_panel(Some(&f["models"]["models"]));
    assert!(panel.online && panel.downloading);
    assert_eq!(panel.note.text, "Downloading from Hugging Face...");
    let [big, half, lux] = &panel.cards[..] else {
        panic!("three cards")
    };

    assert_eq!(
        (big.state, big.button.as_str(), big.enabled, big.button_tone),
        (CardState::Active, "ACTIVE", false, Tone::Ok)
    );
    assert_eq!(big.spec, "4.2 GB VRAM  \u{b7}  1.7x RT");
    assert!(!big.can_delete && big.progress.is_none());

    assert_eq!(
        (half.state, half.button.as_str(), half.enabled),
        (CardState::Downloading, "42%", false)
    );
    assert_eq!(
        half.spec, "2.2 GB VRAM  \u{b7}  1.7x RT  \u{b7}  2.4 GB HF",
        "not downloaded: its size on Hugging Face"
    );
    let p = half.progress.as_ref().unwrap();
    assert_eq!(
        (p.pct, p.text.as_str(), p.tone),
        (42.0, "Downloading model.safetensors (1.0 of 2.4 GB)", Tone::Accent)
    );

    // LuxTTS is allowed (owner, 0.13.1): USE MODEL works, and Remove.
    assert_eq!(
        (lux.state, lux.button.as_str(), lux.enabled, lux.locked, lux.button_tone),
        (CardState::Installed, "USE MODEL", true, false, Tone::Hi)
    );
    assert!(lux.can_delete);
    assert_eq!((lux.badge.as_str(), lux.badge_tone), ("ULTRA FAST", Tone::Ok));

    // No download: the note names the active model.
    let mut list = f["models"]["models"].clone();
    list[1]["downloading"] = json!(false);
    list[1]["download_error"] = json!("connection reset");
    let panel = models_panel(Some(&list));
    assert!(!panel.downloading);
    assert_eq!(panel.note.text, "Active: Qwen3-TTS 1.7B");
    let half = &panel.cards[1];
    assert_eq!(
        (half.state, half.button.as_str(), half.enabled, half.locked),
        (CardState::Download, "DOWNLOAD", true, false)
    );
    let p = half.progress.as_ref().unwrap();
    assert_eq!(
        (p.pct, p.text.as_str(), p.tone),
        (
            0.0,
            "The download stopped. Check the connection, then press Download again: connection reset.",
            Tone::Warn
        )
    );
    // A full drive is not the connection's doing: the check before a download, and a drive that filled up during it
    for (err, why) in [
        (
            "ValueError: insufficient disk space: need ~2.90 GB (including 512 MB buffer), have 1.00 GB free",
            "need ~2.90 GB (including 512 MB buffer), have 1.00 GB free",
        ),
        (
            "OSError: [Errno 28] No space left on device",
            "OSError: [Errno 28] No space left on device",
        ),
        (
            "OSError: Es steht nicht genug Speicherplatz zur Verf\u{fc}gung. (os error 112)",
            "OSError: Es steht nicht genug Speicherplatz zur Verf\u{fc}gung. (os error 112)",
        ),
    ] {
        list[1]["download_error"] = json!(err);
        assert_eq!(
            models_panel(Some(&list)).cards[1].progress.as_ref().unwrap().text,
            format!("Make room on the drive Windows is on (usually C:), then press Download again: {why}.")
        );
    }
    // A status-less download names the model.
    list[1]["downloading"] = json!(true);
    list[1]["download_status"] = json!("");
    assert_eq!(
        models_panel(Some(&list)).cards[1].progress.as_ref().unwrap().text,
        "Downloading Qwen3-TTS 0.6B..."
    );
    // None active: the XAML's note.
    for m in list.as_array_mut().unwrap() {
        m["active"] = json!(false);
        m["downloading"] = json!(false);
    }
    assert_eq!(
        models_panel(Some(&list)).note.text,
        "1 active  \u{b7}  Piper covers swaps"
    );
}

#[test]
fn no_server_shows_the_last_list_with_nothing_to_press() {
    for panel in [models_panel(None), models_panel(Some(&json!([]))), models_offline(None)] {
        assert!(!panel.online && panel.cards.is_empty());
        assert_eq!(panel.note.text, "Start the TTS server to swap models");
        assert_eq!(panel.vram_note, "VRAM in use: Piper and the bridge use none.");
    }
    let last = fixture()["models"]["models"].clone();
    let panel = models_offline(Some(&last));
    assert!(!panel.online && !panel.downloading);
    let names: Vec<&str> = panel.cards.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Qwen3-TTS 1.7B", "Qwen3-TTS 0.6B", "LuxTTS Turbo"]);
    assert!(panel.cards.iter().all(|c| !c.enabled
        && !c.can_delete
        && c.progress.is_none()
        && c.state == CardState::Offline
        && c.button == "OFFLINE"));
}

#[test]
fn a_card_switch_says_what_went_wrong() {
    let f = fixture();
    let ok = model_switched(&Answer::reply(
        200,
        json!({"ok": true, "action": "switched", "models": f["models"]["models"]}),
    ));
    assert!(ok.ok && ok.note.is_none() && ok.panel.is_some());
    let off = model_switched(&Answer::no_answer("connection refused"));
    assert_eq!(
        off.note.unwrap().text,
        "TTS server offline - click Start server at the top first"
    );
    // (the 0.6B downloads in this list)
    let busy = model_switched(&Answer::reply(
        409,
        json!({"ok": false, "error": "wait for qwen-0.6b to finish downloading first", "models": f["models"]["models"]}),
    ));
    let note = busy.note.unwrap();
    assert_eq!(
        (note.text.as_str(), note.tone),
        (
            "Only one model downloads at a time. Press the button again once the other one is done.",
            Tone::Warn
        )
    );
    assert!(busy.panel.is_some_and(|p| p.downloading));
    // Refused for another reason, while a download runs too: the server's words say what to do, and neither waiting nor a
    // Restart is it
    let by_hand = model_switched(&Answer::reply(
        409,
        json!({"ok": false, "error": "My engine is an engine added by hand: put its model files in its folder", "models": f["models"]["models"]}),
    ));
    assert_eq!(
        by_hand.note.unwrap().text,
        "Could not switch: My engine is an engine added by hand: put its model files in its folder."
    );
    let broken = model_switched(&Answer::reply(500, json!({"ok": false, "error": "boom"})));
    assert_eq!(
        broken.note.unwrap().text,
        "Could not switch: boom. Try again in a moment; if it keeps failing, press Restart at the bottom left of this window."
    );
    let gone = model_removed(&Answer::reply(
        400,
        json!({"ok": false, "message": "switch away from LuxTTS Turbo before deleting it", "models": []}),
    ));
    assert_eq!(
        gone.note.unwrap().text,
        "Not removed: switch away from LuxTTS Turbo before deleting it"
    );
    assert!(!gone.panel.unwrap().online);
}

// ---- Stability and memory ------------------------------------------------------------------------------------

#[test]
fn settings_chips_and_notes() {
    let view = voice_settings_view(Some(
        &json!({"consistency": "Consistent", "seed": 1234, "idle_unload_minutes": 10.0}),
    ));
    assert_eq!((view.stability, view.idle), (Some("consistent"), Some(10)));
    assert_eq!(view.stability_now.text, "Now: Balanced");
    assert_eq!(view.memory_note.text, "Unloads after 10 idle min");
    let odd = voice_settings_view(Some(&json!({"consistency": "wild", "idle_unload_minutes": 7})));
    assert_eq!((odd.stability, odd.idle), (None, None));
    assert_eq!(
        (odd.stability_now.text.as_str(), odd.memory_note.text.as_str()),
        ("Now: wild", "Unloads after 7 idle min")
    );
    let none = voice_settings_view(None);
    assert_eq!(
        (none.stability, none.idle, none.stability_now.text.as_str()),
        (None, None, "Checking...")
    );
    assert_eq!(
        voice_settings_offline().memory_note,
        Line::new("TTS server offline", Tone::Muted)
    );
}

#[test]
fn stability_change_says_how_it_went() {
    let prev = json!({"consistency": "consistent", "idle_unload_minutes": 0});
    let set = |body: Value| stability_set(&Answer::reply(200, body), Some(&prev));
    let r = set(
        json!({"ok": true, "consistency": "expressive", "idle_unload_minutes": 0, "restarting": true, "resting": false}),
    );
    assert_eq!(
        r.line,
        Line::new(
            "Reloading the voice as Expressive. Piper speaks until it is back.",
            Tone::Warn
        )
    );
    assert_eq!(r.view.stability, Some("expressive"));
    let r = set(json!({"ok": true, "consistency": "deterministic", "restarting": false, "resting": true}));
    assert_eq!(
        r.line.text,
        "Voice stability is Steady. The voice is resting; the next line wakes it with this."
    );
    let r = set(json!({"ok": true, "consistency": "consistent"}));
    assert_eq!(r.line, Line::new("Voice stability is Balanced.", Tone::Ok));
    let r = stability_set(&Answer::no_answer("timed out"), Some(&prev));
    assert_eq!(
        r.line,
        Line::new(
            "The TTS server did not answer. Click Start server at the top first.",
            Tone::Bad
        )
    );
    assert_eq!(r.view, voice_settings_offline(), "no chip lights from an old reading");
    let r = stability_set(&Answer::reply(500, json!({"error": "boom"})), Some(&prev));
    assert_eq!(
        r.view.stability,
        Some("consistent"),
        "the chips go back to what the server has"
    );
    let r = stability_set(
        &Answer::reply(400, json!({"ok": false, "error": "unknown consistency preset"})),
        Some(&prev),
    );
    assert_eq!(
        r.line.text,
        "Not saved: unknown consistency preset. Try again in a moment; if it keeps failing, press Restart at the bottom left of this window."
    );
}

#[test]
fn idle_and_free_vram_say_how_it_went() {
    let r = idle_set(
        &Answer::reply(
            200,
            json!({"ok": true, "consistency": "consistent", "idle_unload_minutes": 30.0}),
        ),
        None,
    );
    assert!(r.ok);
    assert_eq!(
        (r.view.idle, r.line.text.as_str()),
        (Some(30), "Unloads after 30 idle min")
    );
    let r = idle_set(&Answer::no_answer("refused"), None);
    assert_eq!(r.line, Line::new("TTS server offline", Tone::Bad));
    let r = idle_set(&Answer::reply(500, json!({})), None);
    assert_eq!(r.view.memory_note, Line::new("Not saved", Tone::Bad));
    assert_eq!(
        vram_freed(&Answer::reply(200, json!({"ok": true, "state": "unloaded"})), false).text,
        "VRAM freed. The next line loads the voice again."
    );
    assert_eq!(
        vram_freed(&Answer::no_answer("x"), false),
        Line::new("TTS server offline", Tone::Bad)
    );
    assert_eq!(
        vram_freed(&Answer::reply(500, json!({"error": "boom"})), false).text,
        "Could not free VRAM: boom. Try again in a moment; if it keeps failing, press Restart at the bottom left of this window."
    );
    assert_eq!(idle_chip(10.0), Some(10));
    assert_eq!(idle_chip(7.0), None);
}

// ---- The search, one download and Use --------------------------------------------------------------------------

#[test]
fn search_paths_escape_the_query() {
    assert_eq!(hf_search_path(""), "/hf/search?limit=20&q=");
    assert_eq!(hf_search_path("  qwen tts "), "/hf/search?limit=20&q=qwen%20tts");
    assert_eq!(
        hf_search_path("a&b=c/ü#"),
        "/hf/search?limit=20&q=a%26b%3Dc%2F%C3%BC%23"
    );
    let long = hf_search_path(&"x".repeat(5000));
    assert!(long.len() < 200);
    assert!(crate::server_api::route_allowed(
        crate::server_api::Method::Get,
        &hf_search_path("a b\r\nOrigin: x")
    ));
}

#[test]
fn a_failed_search_says_why() {
    let mut hf = HfSearch::default();
    let off = hf.searched(&Answer::no_answer("refused"), "");
    assert_eq!(
        off.failed.unwrap(),
        Line::new(
            "The TTS server did not answer. Click Start server at the top first, then search again.",
            Tone::Bad
        )
    );
    assert!(!off.view.searched);
    assert_eq!(off.view.status, HF_STATUS_START);
    let hw = fixture()["search"]["hardware"].clone();
    let down = hf.searched(
        &Answer::reply(
            502,
            json!({"ok": false, "hardware": hw, "results": [], "error": "Hugging Face search failed: timed out"}),
        ),
        "",
    );
    assert_eq!(down.failed.unwrap().tone, Tone::Warn);
    assert_eq!(down.failed_tip, "Hugging Face search failed: timed out");
    assert!(down.hardware.unwrap().starts_with("This PC: RTX 3070 Ti"));
}

#[test]
fn an_empty_search_says_so() {
    let mut hf = HfSearch::default();
    let v = hf
        .searched(
            &Answer::reply(200, json!({"ok": true, "query": "zzz", "results": []})),
            "",
        )
        .view;
    assert_eq!(v.status, "No text-to-speech models found for 'zzz'.");
    assert_eq!(v.status_all, v.status);
    let v = hf
        .searched(&Answer::reply(200, json!({"ok": true, "query": "", "results": []})), "")
        .view;
    assert_eq!(v.status, "No text-to-speech models found.");
    let only_other =
        json!({"ok": true, "query": "x", "results": [{"repo": "a/b", "runtime_support": "external_only"}]});
    let v = hf.searched(&Answer::reply(200, only_other), "").view;
    assert_eq!(
        v.status,
        "None of these models can clone Kafka's voice. 1 more cannot clone her voice (tick the box to see them)."
    );
}

#[test]
fn a_download_is_followed_to_the_end() {
    let mut hf = HfSearch::default();
    hf.searched(&search_answer(), "luxtts");
    let repo = "Qwen/Qwen3-TTS-12Hz-0.6B-Base";

    // Nothing followed yet: a quiet /hf/status changes nothing.
    let idle = json!({"downloading": false, "repo": null, "pct": 0, "status": "", "error": "", "installed_hf": []});
    assert!(hf.status(&Answer::reply(200, idle.clone()), "luxtts").is_none());

    let started = hf.download_started(
        &Answer::reply(202, json!({"ok": true, "repo": repo, "status": "Downloading"})),
        "luxtts",
    );
    assert!(started.downloading && hf.watching());
    assert_eq!(started.progress.unwrap().text, format!("Downloading {repo}..."));
    assert_eq!(row(&started.view, repo).action.text, "1%");

    let running = json!({"downloading": true, "repo": repo, "pct": 37, "status": "model.safetensors", "error": "", "installed_hf": []});
    let step = hf.status(&Answer::reply(200, running), "luxtts").unwrap();
    assert_eq!(step.progress.as_ref().unwrap().text, "37%  \u{b7}  model.safetensors");
    assert_eq!(row(&step.view, repo).action.text, "37%");

    let done = json!({"downloading": false, "repo": null, "pct": 100, "status": "", "error": "", "installed_hf": [{"repo": repo}]});
    let end = hf.status(&Answer::reply(200, done), "luxtts").unwrap();
    assert!(end.ended && !end.downloading && !hf.watching());
    assert_eq!(
        end.progress.unwrap(),
        Progress {
            pct: 100.0,
            text: "Download finished. Press Use model to switch Kafka to it.".into(),
            tone: Tone::Ok
        }
    );
    assert_eq!(row(&end.view, repo).action.text, "USE MODEL");
    // Once told, a quiet status changes nothing again.
    assert!(hf.status(&Answer::reply(200, idle), "luxtts").is_none());
    // The model in use changes: the rows follow (Update-StudioExtras).
    assert_eq!(row(&hf.view("qwen-0.6b"), repo).action.text, "ACTIVE");
}

#[test]
fn a_download_that_ends_badly_says_how() {
    let ended = |error: &str, needs_login: bool| {
        let mut hf = HfSearch::default();
        hf.searched(&search_answer(), "");
        hf.download_started(&Answer::reply(200, json!({"ok": true, "repo": "a/b"})), "");
        let a = Answer::reply(
            200,
            json!({"downloading": false, "error": error, "needs_login": needs_login, "installed_hf": []}),
        );
        hf.status(&a, "").unwrap().progress.unwrap()
    };
    // No error, but the model never arrived (the server restarted mid-download): not "finished".
    assert_eq!(
        ended("", false),
        Progress {
            pct: 0.0,
            text: "The download stopped before it finished. Try it again.".into(),
            tone: Tone::Warn
        }
    );
    assert_eq!(
        ended("cancelled", false),
        Progress {
            pct: 0.0,
            text: "Download cancelled.".into(),
            tone: Tone::Muted
        }
    );
    assert_eq!(ended("gated repo", false).tone, Tone::Warn);
    assert_eq!(
        ended("401 unauthorized", true).text,
        "That model needs a Hugging Face login, so Koaxia TTS cannot download it."
    );
    assert_eq!(
        ended("disk full", false),
        Progress {
            pct: 0.0,
            text: "Download failed: disk full".into(),
            tone: Tone::Bad
        }
    );
}

#[test]
fn a_download_that_cannot_start_says_why() {
    let mut hf = HfSearch::default();
    let status = |hf: &mut HfSearch, a: Answer| hf.download_started(&a, "").status.unwrap();
    assert_eq!(
        status(&mut hf, Answer::reply(403, json!({"ok": false, "gated": true}))).text,
        "That model needs a Hugging Face login, so Koaxia TTS cannot download it."
    );
    assert_eq!(
        status(&mut hf, Answer::reply(409, json!({"ok": false, "error": "busy"}))).text,
        "Another download is running. Wait for it, or cancel it, then try again."
    );
    assert_eq!(
        status(&mut hf, Answer::no_answer("x")),
        Line::new(
            "The TTS server did not answer. Click Start server at the top first.",
            Tone::Bad
        )
    );
    assert_eq!(
        status(
            &mut hf,
            Answer::reply(400, json!({"ok": false, "error": "unknown repo"}))
        )
        .text,
        "Download failed: unknown repo"
    );
    assert!(!hf.watching());
}

#[test]
fn use_says_what_happens_next() {
    assert_eq!(
        hf_used(&Answer::reply(200, json!({"ok": true, "action": "switched"}))).text,
        "Switching models. Piper speaks while the new one loads."
    );
    assert_eq!(
        hf_used(&Answer::reply(202, json!({"ok": true, "action": "downloading"}))).text,
        "Downloading it first. Kafka switches to it when it is ready."
    );
    assert_eq!(hf_used(&Answer::no_answer("x")).tone, Tone::Bad);
    assert_eq!(
        hf_used(&Answer::reply(400, json!({"ok": false, "error": "not downloaded"}))).text,
        "Could not switch: not downloaded. Try again in a moment; if it keeps failing, press Restart at the bottom left of this window."
    );
    assert_eq!(active_id(Some(&json!({"model_id": "luxtts"}))), "luxtts");
    assert_eq!(active_id(None), "");
}

#[test]
fn call_errors_read_like_the_wpf_app() {
    assert_eq!(
        Answer::reply(502, json!({"error": "Hugging Face down"})).error_text(),
        "Hugging Face down"
    );
    assert_eq!(Answer::reply(500, Value::Null).error_text(), "HTTP 500");
    assert_eq!(Answer::no_answer("timed out").error_text(), "timed out");
    assert_eq!(Answer::no_answer("").error_text(), "no answer");
    assert!(!Answer::reply(200, json!({"ok": false})).ok());
    assert!(Answer::reply(202, json!({"ok": true})).ok());
}

#[test]
fn only_plain_ids_are_sent() {
    assert_eq!(clean_id(" luxtts "), Some("luxtts".into()));
    assert_eq!(
        clean_id("hf:Qwen/Qwen3-TTS-12Hz-0.6B-Base").as_deref(),
        Some("hf:Qwen/Qwen3-TTS-12Hz-0.6B-Base")
    );
    for bad in ["", "a b", "a\"b", "x\r\ny", &"a".repeat(201)] {
        assert_eq!(clean_id(bad), None, "{bad:?}");
    }
}

#[test]
fn call_reads_the_servers_refusals() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = sock.read(&mut buf).unwrap();
        let body = br#"{"ok":false,"error":"another download is running"}"#;
        write!(
            sock,
            "HTTP/1.1 409 Conflict\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .unwrap();
        sock.write_all(body).unwrap();
    });
    let a = call(
        &Client::new(port),
        Method::Post,
        "/hf/download",
        Some(&json!({"repo": "a/b"})),
        Duration::from_secs(5),
    );
    server.join().unwrap();
    assert_eq!(a.code, 409);
    assert_eq!(a.error_text(), "another download is running");
    let closed = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    assert_eq!(
        call(
            &Client::new(closed),
            Method::Get,
            "/models",
            None,
            Duration::from_millis(300)
        )
        .code,
        0
    );
}

// ---- The tab against the server's own code (as install/tests/test_models_tab.py checks the WPF tab) ----------

const SUPERVISOR: &str = include_str!("../../../../server/kafkatts/supervisor.py");
const SERVER_MODELS: &str = include_str!("../../../../server/kafkatts/models.py");
const COMMANDS: &str = include_str!("../../../shell/src/commands/models.rs");

/// Every server source file, for "does the server write this field".
fn server_text() -> String {
    [
        SUPERVISOR,
        SERVER_MODELS,
        include_str!("../../../../server/kafkatts/hardware.py"),
        include_str!("../../../../server/kafkatts/backends.py"),
    ]
    .join("\n")
}

/// The string literals that follow `prefix` in `src` (`get(client, "/models"` gives `/models`).
fn literals_after<'a>(src: &'a str, prefix: &str) -> Vec<&'a str> {
    src.match_indices(prefix)
        .filter_map(|(i, _)| {
            let rest = &src[i + prefix.len()..];
            let rest = rest.strip_prefix('"')?;
            Some(&rest[..rest.find('"')?])
        })
        .collect()
}

/// The body of `def do_<method>` in supervisor.py.
fn handler(method: &str) -> &'static str {
    let start = SUPERVISOR.find(&format!("def do_{method}")).unwrap();
    let rest = &SUPERVISOR[start..];
    &rest[..rest[10..].find("\n    def ").map_or(rest.len(), |e| e + 10)]
}

#[test]
fn every_route_the_tab_calls_is_served() {
    // The commands' source without whitespace: a call split over lines reads the same.
    let compact: String = COMMANDS.split_whitespace().collect();
    let mut calls: Vec<(&str, &str)> = Vec::new();
    calls.extend(literals_after(&compact, "get(client,").into_iter().map(|r| ("GET", r)));
    calls.extend(
        literals_after(&compact, "post(client,")
            .into_iter()
            .map(|r| ("POST", r)),
    );
    calls.push(("GET", "/hf/search"));
    let have: Vec<String> = calls.iter().map(|(m, r)| format!("{m} {r}")).collect();
    for want in [
        "GET /models",
        "GET /hardware",
        "GET /voice-settings",
        "GET /hf/status",
        "GET /hf/search",
        "POST /model",
        "POST /model/delete",
        "POST /voice-settings",
        "POST /unload",
        "POST /hf/download",
        "POST /hf/cancel",
    ] {
        assert!(have.iter().any(|h| h == want), "the tab does not call {want}: {have:?}");
    }
    for (method, route) in calls {
        assert!(
            handler(method).contains(&format!("\"{route}\"")),
            "supervisor.py do_{method} does not serve {route}"
        );
        let m = if method == "GET" {
            crate::server_api::Method::Get
        } else {
            crate::server_api::Method::Post
        };
        assert!(
            crate::server_api::route_allowed(m, route),
            "{method} {route} is not in server_api's allowlist"
        );
    }
    assert!(hf_search_path("x").starts_with("/hf/search?"));
    // The bodies the tab sends: every key of every json!({...}) in the commands is one supervisor.py reads.
    let mut keys: Vec<&str> = Vec::new();
    for (i, _) in compact.match_indices("json!({") {
        let body = &compact[i + 7..];
        let body = &body[..body.find("})").unwrap()];
        keys.extend(
            body.split(',')
                .filter_map(|kv| kv.strip_prefix('"')?.split_once("\":").map(|(k, _)| k)),
        );
    }
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(
        keys,
        ["consistency", "id", "idle_unload_minutes", "repo"],
        "the keys the tab sends"
    );
    for key in keys {
        assert!(
            SUPERVISOR.contains(&format!("req.get(\"{key}\")")),
            "supervisor.py reads no {key}"
        );
    }
}

#[test]
fn every_field_the_tab_reads_is_written_by_the_server() {
    let ours = [include_str!("../models.rs"), include_str!("../sysstats.rs")].join("\n");
    let mut fields: Vec<&str> = literals_after(&ours, ".get(");
    fields.sort_unstable();
    fields.dedup();
    for f in [
        "compat_level",
        "runtime_support",
        "gated",
        "local_id",
        "est_vram_gb",
        "weights_gb",
        "model_id",
        "installed_hf",
    ] {
        assert!(fields.contains(&f), "{f} is not read: {fields:?}");
    }
    let server = server_text();
    let missing: Vec<&&str> = fields
        .iter()
        .filter(|f| !server.contains(&format!("\"{f}\"")))
        .collect();
    assert!(missing.is_empty(), "fields the server never writes: {missing:?}");
}

#[test]
fn the_fixture_is_the_servers_catalogue() {
    // The fixture's models are the server's CATALOG (server/kafkatts/models.py): as many, and each one's fields
    // in its own ModelSpec(...) block.
    // Windows checks the Python sources out with CRLF line endings.
    let models_py = SERVER_MODELS.replace("\r\n", "\n");
    let catalog = &models_py[models_py.find("CATALOG: tuple").unwrap()..];
    let catalog = &catalog[..catalog.find("\n)\n").unwrap()];
    let specs: Vec<&str> = catalog.split("    ModelSpec(").skip(1).collect();
    let fixture_models = fixture()["models"]["models"].as_array().unwrap().clone();
    assert_eq!(
        specs.len(),
        fixture_models.len(),
        "the fixture has another number of models than CATALOG"
    );
    for m in &fixture_models {
        let id = m["id"].as_str().unwrap();
        let spec = specs
            .iter()
            .find(|b| b.contains(&format!("id=\"{id}\",")))
            .unwrap_or_else(|| panic!("{id} is not in CATALOG"));
        for key in ["name", "badge", "tagline", "repo", "speed_hint"] {
            let v = m[key].as_str().unwrap();
            assert!(
                spec.contains(&format!("{key}=\"{v}\",")),
                "{id}: {key}={v:?} is not its ModelSpec's"
            );
        }
        for key in ["size_gb", "vram_gb"] {
            let v = m[key].as_f64().unwrap();
            assert!(
                spec.contains(&format!("{key}={v},")),
                "{id}: {key}={v} is not its ModelSpec's"
            );
        }
        // And list_models writes every key the fixture has.
        let list = &SERVER_MODELS[SERVER_MODELS.find("def list_models").unwrap()..];
        for key in m.as_object().unwrap().keys() {
            assert!(list.contains(&format!("\"{key}\"")), "list_models writes no {key}");
        }
    }
    // The search rows have the keys search_hf_models writes, no more.
    let search = &SERVER_MODELS[SERVER_MODELS.find("def search_hf_models").unwrap()..];
    for r in fixture()["search"]["results"].as_array().unwrap() {
        for key in r.as_object().unwrap().keys() {
            assert!(
                search.contains(&format!("\"{key}\"")),
                "search_hf_models writes no {key}"
            );
        }
    }
}

// ---- the chosen model while it is not loaded ------------------------------------------------------------------

#[test]
fn the_chosen_model_says_selected_while_it_is_not_loaded() {
    let f = fixture();
    let list = &f["models"]["models"];
    let active = |p: &ModelsPanel| {
        p.cards
            .iter()
            .find(|c| c.state == CardState::Active)
            .map(|c| c.button.clone())
    };
    assert_eq!(active(&models_panel_in(Some(list), "ready")).as_deref(), Some("ACTIVE"));
    assert_eq!(active(&models_panel_in(Some(list), "")).as_deref(), Some("ACTIVE"));
    for state in ["loading", "idle", "error"] {
        let panel = models_panel_in(Some(list), state);
        assert_eq!(active(&panel).as_deref(), Some("SELECTED"), "{state}");
        assert!(!panel.note.text.starts_with("Active: "), "{state}: {}", panel.note.text);
    }
}

#[test]
fn the_note_says_selected_while_the_chosen_model_is_not_loaded() {
    let list = json!([{"id": "qwen-1.7b", "name": "Qwen3-TTS 1.7B", "active": true, "installed": true}]);
    assert_eq!(
        models_panel_in(Some(&list), "ready").note.text,
        "Active: Qwen3-TTS 1.7B"
    );
    assert_eq!(
        models_panel_in(Some(&list), "idle").note.text,
        "Selected: Qwen3-TTS 1.7B"
    );
}

// ---- Only the kit's voices (owner, 2026-12-15, Alpha 0.13.1) ----------------------------------------------------

#[test]
fn the_allowed_models_are_the_ones_true_kafka_ships() {
    // The kit's own model (tools/kit.py MODEL_REPO) first, then Qwen3-TTS 0.6B and LuxTTS (owner, 2026-12-15),
    // each under the id models.py's CATALOG gives its repo: today, the whole catalogue.
    let kit_py = include_str!("../../../../tools/kit.py").replace("\r\n", "\n");
    let kit_repo = kit_py
        .lines()
        .find_map(|l| l.strip_prefix("MODEL_REPO = \""))
        .unwrap()
        .trim_end_matches('"');
    let ids: Vec<&str> = ALLOWED_MODELS.iter().map(|(i, _)| *i).collect();
    assert_eq!(ids, ["qwen-1.7b", "qwen-0.6b", "luxtts"]);
    assert_eq!(ALLOWED_MODELS[0].1, kit_repo);
    let models_py = SERVER_MODELS.replace("\r\n", "\n");
    for (id, repo) in ALLOWED_MODELS {
        let spec = models_py
            .split("    ModelSpec(")
            .find(|b| b.contains(&format!("id=\"{id}\",")))
            .unwrap();
        assert!(
            spec.contains(&format!("repo=\"{repo}\",")),
            "{id} is not {repo} in models.py"
        );
    }
}

#[test]
fn only_the_allowed_voices_can_be_used() {
    const { assert!(PACK_ONLY) };
    let list = fixture()["models"]["models"].clone();
    let panel = models_panel(Some(&list));
    assert_eq!(panel.hf_locked, Some(PACK_ONLY_TIP), "Find more voices is greyed out");
    assert_eq!(models_offline(None).hf_locked, Some(PACK_ONLY_TIP));
    // The kit's model is never locked, in any state.
    let mut kit = list[0].clone();
    for (active, installed) in [(true, true), (false, true), (false, false)] {
        kit["active"] = json!(active);
        kit["installed"] = json!(installed);
        let c = models_panel(Some(&json!([kit.clone()]))).cards.remove(0);
        assert!(
            !c.locked,
            "the kit's model locked when active={active} installed={installed}"
        );
        assert_eq!(c.enabled, !active, "{}", c.button);
    }
    // LuxTTS too: downloaded, not downloaded (DOWNLOAD works), in use.
    let mut lux = list[2].clone();
    for (active, installed, button) in [
        (false, true, "USE MODEL"),
        (false, false, "DOWNLOAD"),
        (true, true, "ACTIVE"),
    ] {
        lux["active"] = json!(active);
        lux["installed"] = json!(installed);
        let c = models_panel(Some(&json!([lux.clone()]))).cards.remove(0);
        assert_eq!(
            (c.button.as_str(), c.locked, c.enabled),
            (button, false, !active),
            "LuxTTS"
        );
    }
    // Qwen3-TTS 0.6B too ("these are what we ship").
    let mut half = list[1].clone();
    half["downloading"] = json!(false);
    let c = models_panel(Some(&json!([half]))).cards.remove(0);
    assert_eq!((c.button.as_str(), c.locked, c.enabled), ("DOWNLOAD", false, true));
    // A model from any other repo stays in view, greyed out with the hint; one in use keeps saying so.
    let mut custom = json!({"id": "hf:Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice", "name": "Qwen3-TTS-12Hz-1.7B-CustomVoice",
        "repo": "Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice", "installed": true, "active": false});
    let c = models_panel(Some(&json!([custom.clone()]))).cards.remove(0);
    assert_eq!(
        (c.button.as_str(), c.locked, c.enabled, c.button_tip.as_str()),
        ("USE MODEL", true, false, PACK_ONLY_TIP)
    );
    custom["active"] = json!(true);
    let c = models_panel(Some(&json!([custom]))).cards.remove(0);
    assert_eq!((c.button.as_str(), c.locked), ("ACTIVE", false));
    // An engine the server adds later is greyed out too (it would come from Hugging Face).
    let other = json!({"id": "sovits-v4", "name": "GPT-SoVITS v4", "repo": "someone/sovits", "installed": false});
    let c = models_panel(Some(&json!([other]))).cards.remove(0);
    assert!(c.locked && !c.enabled);

    // What the commands allow: the allowed models by id, or by repo in the list; nothing else.
    assert!(may_use("qwen-1.7b", None));
    assert!(may_use("QWEN-1.7B", Some(&list)));
    assert!(may_use("luxtts", Some(&list)));
    assert!(may_use("luxtts", None));
    assert!(may_use("qwen-0.6b", None));
    assert!(!may_use("hf:Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice", None));
    assert!(!may_use("hf:Qwen/Qwen3-TTS-12Hz-0.6B-Base", Some(&list)));
    // An engine added by hand (server/engines/<id>) is local, so it stays usable.
    let tone = json!([{"id": "tone", "repo": "engines/tone", "installed": true, "active": false}]);
    assert!(may_use("tone", Some(&tone)));
    assert!(!models_panel(Some(&tone)).cards[0].locked);
    assert!(!may_use("tone", None), "unknown without the list");
    let renamed = json!([{"id": "kafka-main", "repo": "Qwen/Qwen3-TTS-12Hz-1.7B-Base"}]);
    assert!(may_use("kafka-main", Some(&renamed)), "the kit's repo under another id");
}

//! The readout's maths with counter samples in the shape Windows writes them (`typeperf "\GPU Engine(*)\
//! Utilization Percentage"` and `"\GPU Adapter Memory(*)\Dedicated Usage"` on a PC with a GeForce card and
//! Intel graphics: the voice model on CUDA, a game on 3D, a video decoding on the integrated GPU).

use super::*;
use serde_json::json;

const NV: Luid = Luid { high: 0, low: 0xD1A5 };
const INTEL: Luid = Luid { high: 0, low: 0xC2F1 };

fn engines() -> Vec<(String, f64)> {
    [
        // The game: two processes' 3D work on the same engine add up.
        ("pid_9120_luid_0x00000000_0x0000D1A5_phys_0_eng_0_engtype_3D", 41.5),
        ("pid_2204_luid_0x00000000_0x0000D1A5_phys_0_eng_0_engtype_3D", 6.25),
        ("pid_9120_luid_0x00000000_0x0000D1A5_phys_0_eng_1_engtype_Copy", 88.0),
        // The voice model on CUDA, an engine of its own.
        (
            "pid_5032_luid_0x00000000_0x0000D1A5_phys_0_eng_5_engtype_Compute_0",
            23.0,
        ),
        ("pid_5032_luid_0x00000000_0x0000D1A5_phys_0_eng_7_engtype_Cuda", 12.0),
        (
            "pid_5032_luid_0x00000000_0x0000D1A5_phys_0_eng_3_engtype_VideoDecode",
            95.0,
        ),
        // The integrated GPU decodes a video and draws the desktop.
        ("pid_1188_luid_0x00000000_0x0000C2F1_phys_0_eng_0_engtype_3D", 71.0),
        (
            "pid_1188_luid_0x00000000_0x0000C2F1_phys_0_eng_2_engtype_VideoDecode",
            30.0,
        ),
        // Not an engine instance: ignored.
        ("_Total", 100.0),
        ("pid_x_luid_0x0_0x0_phys_0_eng_0_engtype_3D", 50.0),
    ]
    .iter()
    .map(|(n, v)| (n.to_string(), *v))
    .collect()
}

fn memory() -> Vec<(String, f64)> {
    [
        ("luid_0x00000000_0x0000D1A5_phys_0", 3_328_599_654.0),
        ("luid_0x00000000_0x0000C2F1_phys_0", 134_217_728.0),
        ("not an adapter", 9e12),
    ]
    .iter()
    .map(|(n, v)| (n.to_string(), *v))
    .collect()
}

fn adapters() -> Vec<AdapterInfo> {
    vec![
        AdapterInfo {
            luid: INTEL,
            name: "Intel(R) UHD Graphics 770".into(),
            dedicated_bytes: 128 << 20,
        },
        AdapterInfo {
            luid: NV,
            name: "NVIDIA GeForce RTX 3070 Ti".into(),
            dedicated_bytes: 8 << 30,
        },
    ]
}

#[test]
fn cpu_use_is_busy_time_over_all_time() {
    let a = CpuTimes {
        idle: 1_000,
        kernel: 1_500,
        user: 500,
    };
    // 1000 ticks passed (kernel 600, idle included, and user 400), 250 of them idle: 75% busy.
    let b = CpuTimes {
        idle: 1_250,
        kernel: 2_100,
        user: 900,
    };
    assert_eq!(cpu_percent(a, b), Some(75.0));
    assert_eq!(cpu_percent(a, a), None, "no time passed");
    assert_eq!(cpu_percent(b, a), None, "the counters went backwards");
    let all_idle = CpuTimes {
        idle: 2_000,
        kernel: 2_500,
        user: 500,
    };
    assert_eq!(cpu_percent(a, all_idle), Some(0.0));
    let bad = CpuTimes {
        idle: 5_000,
        kernel: 1_600,
        user: 500,
    };
    assert_eq!(cpu_percent(a, bad), None, "more idle than time");
}

#[test]
fn counter_names_are_read() {
    let e = parse_engine("pid_5032_luid_0x00000000_0x0000D1A5_phys_0_eng_5_engtype_Compute_0").unwrap();
    assert_eq!(
        e,
        EngineInstance {
            pid: Some(5032),
            luid: NV,
            phys: 0,
            eng: 5,
            engtype: "Compute_0"
        }
    );
    let e = parse_engine("pid_4_luid_0x00000001_0x0000ABCD_phys_1_eng_12_engtype_").unwrap();
    assert_eq!(
        (e.luid, e.phys, e.eng, e.engtype),
        (Luid { high: 1, low: 0xABCD }, 1, 12, "")
    );
    let e = parse_engine("luid_0x00000000_0x0000D1A5_phys_0_eng_0_engtype_3D").unwrap();
    assert_eq!(e.pid, None);
    for bad in [
        "",
        "_Total",
        "pid_x_luid_0x0_0x0_phys_0_eng_0_engtype_3D",
        "pid_1_luid_0x00000000_phys_0_eng_0_engtype_3D",
        "pid_1_luid_0x00000000_0x123456789_phys_0_eng_0_engtype_3D",
        "pid_1_luid_0x00000000_0x0000D1A5_phys_0_eng_zero_engtype_3D",
        "pid_1_luid_0x00000000_0x0000D1A5_phys_0_eng_0",
    ] {
        assert_eq!(parse_engine(bad), None, "{bad}");
    }
    assert_eq!(parse_adapter("luid_0x00000000_0x0000D1A5_phys_0"), Some((NV, 0)));
    assert_eq!(
        parse_adapter("luid_0x00000000_0x0000D1A5_phys_0_eng_0_engtype_3D"),
        None
    );
    assert_eq!(parse_adapter("luid_0x00000000_0x0000D1A5"), None);
}

#[test]
fn busy_engines_are_3d_and_compute() {
    for t in ["3D", "Compute_0", "Compute_1", "Cuda", "Graphics_1", "3d"] {
        assert!(busy_engine(t), "{t}");
    }
    for t in [
        "Copy",
        "VideoDecode",
        "VideoEncode",
        "VideoProcessing",
        "Security",
        "LegacyOverlay",
        "",
    ] {
        assert!(!busy_engine(t), "{t}");
    }
}

#[test]
fn the_card_with_the_most_memory_is_read() {
    let g = gpu_reading(&engines(), &memory(), &adapters()).unwrap();
    assert_eq!(g.name, "NVIDIA GeForce RTX 3070 Ti");
    // The game's 3D engine: 41.5 + 6.25 from two processes; the copy and video engines do not count, and
    // the busiest engine wins over the CUDA ones.
    assert_eq!(g.busy_pct, Some(47.75));
    assert_eq!(g.used_bytes, Some(3_328_599_654));
    assert_eq!(g.total_bytes, Some(8 << 30));
}

#[test]
fn engines_add_up_per_engine_and_stop_at_100() {
    let e: Vec<(String, f64)> = (0..5)
        .map(|pid| {
            (
                format!("pid_{pid}_luid_0x00000000_0x0000D1A5_phys_0_eng_5_engtype_Compute_0"),
                30.0,
            )
        })
        .collect();
    let g = gpu_reading(&e, &memory(), &adapters()).unwrap();
    assert_eq!(g.busy_pct, Some(100.0));
}

#[test]
fn a_first_reading_has_memory_but_no_use() {
    // A rate counter has nothing on its first collection: no engine values, the memory is there.
    let g = gpu_reading(&[], &memory(), &adapters()).unwrap();
    assert_eq!((g.busy_pct, g.used_bytes), (None, Some(3_328_599_654)));
    let s = system_stats(None, Some(&g), None);
    let gpu = s.gpu.unwrap();
    assert_eq!(
        (s.cpu_text.as_str(), gpu.busy_text.as_str(), gpu.vram_text.as_str()),
        ("--", "--", "3.1 / 8.0 GB")
    );
    assert_eq!(
        (gpu.short_name.as_str(), gpu.vram_used_text.as_str()),
        ("RTX 3070 Ti", "3.1 GB")
    );
    assert!((gpu.vram_pct.unwrap() - 38.75).abs() < 0.01);
}

#[test]
fn without_dxgi_the_busiest_memory_names_the_gpu() {
    let g = gpu_reading(&engines(), &memory(), &[]).unwrap();
    assert_eq!((g.name.as_str(), g.total_bytes, g.busy_pct), ("GPU", None, Some(47.75)));
    let s = system_stats(Some(12.4), Some(&g), None);
    assert_eq!(s.gpu.unwrap().vram_text, "3.1 GB");
    assert_eq!(s.cpu_text, "12%");
    assert_eq!(gpu_reading(&[], &[], &[]), None, "no adapter at all");
    // Only engine counters (no memory instance): the adapter they name.
    let g = gpu_reading(&engines(), &[], &[]).unwrap();
    assert!(g.busy_pct.is_some() && g.used_bytes.is_none());
}

#[test]
fn dxgi_and_counters_that_disagree_fall_back_to_the_counters() {
    // A CI runner's display: DXGI lists one adapter the counters do not know (another LUID, no memory).
    let basic = [AdapterInfo {
        luid: Luid { high: 0, low: 0x695E },
        name: "Microsoft Basic Render Driver".into(),
        dedicated_bytes: 0,
    }];
    let g = gpu_reading(&engines(), &memory(), &basic).unwrap();
    assert_eq!(
        (g.name.as_str(), g.busy_pct, g.used_bytes),
        ("GPU", Some(47.75), Some(3_328_599_654))
    );
    // The big card is in the counters but the integrated one is not: the big card.
    let g = gpu_reading(&engines(), &memory(), &adapters()).unwrap();
    assert_eq!(g.name, "NVIDIA GeForce RTX 3070 Ti");
}

#[test]
fn the_adapter_the_counters_know_is_read() {
    // Only the integrated GPU has counters: it is the one read, its memory unknown.
    let only_intel_counters: Vec<(String, f64)> = engines().into_iter().filter(|(n, _)| n.contains("C2F1")).collect();
    let g = gpu_reading(&only_intel_counters, &[], &adapters()).unwrap();
    assert_eq!(
        (g.name.as_str(), g.busy_pct, g.used_bytes),
        ("Intel(R) UHD Graphics 770", Some(71.0), None)
    );
    assert_eq!(system_stats(None, Some(&g), None).gpu.unwrap().vram_text, "");
    // The integrated GPU alone: its numbers.
    let g = gpu_reading(&engines(), &memory(), &adapters()[..1]).unwrap();
    assert_eq!(
        (g.name.as_str(), g.busy_pct, g.used_bytes),
        ("Intel(R) UHD Graphics 770", Some(71.0), Some(134_217_728))
    );
    assert_eq!(short_gpu_name(&g.name), "UHD Graphics 770");
}

#[test]
fn short_names() {
    assert_eq!(short_gpu_name("NVIDIA GeForce RTX 4090"), "RTX 4090");
    assert_eq!(short_gpu_name("NVIDIA RTX A2000"), "RTX A2000");
    assert_eq!(short_gpu_name("AMD Radeon RX 7800 XT"), "RX 7800 XT");
    assert_eq!(short_gpu_name("AMD Radeon(TM) Graphics"), "Graphics");
    assert_eq!(short_gpu_name("  Intel(R) Arc(TM) A770 Graphics "), "Arc A770 Graphics");
    assert_eq!(short_gpu_name("NVIDIA "), "NVIDIA");
    // A name with non-ASCII where a prefix would end is left whole, never cut mid-character.
    assert_eq!(short_gpu_name("Intel® Iris® Xe Graphics"), "Intel® Iris® Xe Graphics");
    assert_eq!(short_gpu_name("NVIDIA GeForce® RTX 4070"), "GeForce® RTX 4070");
}

#[test]
fn the_loaded_model_follows_health() {
    let m = |h: Value| loaded_model(Some(&h));
    let ready = m(json!({"state": "ready", "model_name": "LuxTTS Turbo"}));
    assert_eq!((ready.state, ready.text.as_str()), (ModelState::Loaded, "LuxTTS Turbo"));
    let loading = m(json!({"state": "loading", "model_name": "Qwen3-TTS 0.6B"}));
    assert_eq!((loading.state, loading.text.as_str()), (ModelState::Loading, "loading"));
    assert_eq!(
        loading.detail,
        "Loading Qwen3-TTS 0.6B into VRAM. Piper speaks until it is ready."
    );
    // Free VRAM and an idle unload both leave the worker resting: "none".
    let parked = m(json!({"state": "idle", "parked": true, "model_name": "Qwen3-TTS 1.7B"}));
    assert_eq!(
        (parked.state, parked.text.as_str(), parked.name.as_str()),
        (ModelState::None, "none", "Qwen3-TTS 1.7B")
    );
    assert!(parked.detail.contains("next line loads Qwen3-TTS 1.7B"));
    let failed = m(json!({"state": "error", "voice": "piper"}));
    assert_eq!(
        (failed.state, failed.text.as_str(), failed.name.as_str()),
        (ModelState::None, "none", DEFAULT_MODEL_NAME)
    );
    // An engine the app does not know (engines are data): named the way the server names it.
    let new = m(json!({"state": "ready", "model_id": "sovits-test", "model_name": "GPT-SoVITS test"}));
    assert_eq!((new.state, new.text.as_str()), (ModelState::Loaded, "GPT-SoVITS test"));
    let off = loaded_model(None);
    assert_eq!((off.state, off.text.as_str()), (ModelState::Offline, "offline"));
}

#[test]
fn the_mock_health_states_read_as_expected() {
    // dev/health.json is what previews show: the strip's model in each state.
    let data: Value = serde_json::from_str(include_str!("../../../ui/dev/health.json")).unwrap();
    let want = [
        ("ready", "Qwen3-TTS 1.7B"),
        ("loading", "loading"),
        ("piper", "none"),
        ("offline", "offline"),
    ];
    for (state, text) in want {
        let h = &data["states"][state]["health"];
        assert_eq!(loaded_model(Some(h).filter(|h| !h.is_null())).text, text, "{state}");
    }
}

#[test]
fn texts() {
    assert_eq!(pct_text(Some(99.6)), "100%");
    assert_eq!(pct_text(Some(-3.0)), "0%");
    assert_eq!(pct_text(None), "--");
    assert_eq!(gb(0), "0.0");
    assert_eq!(gb(12 << 30), "12.0");
}

#[test]
fn the_monitor_without_windows_reads_nothing() {
    let mut m = Monitor::default();
    if cfg!(windows) {
        return;
    }
    assert_eq!(m.sample(), (None, None));
    m.pause();
}

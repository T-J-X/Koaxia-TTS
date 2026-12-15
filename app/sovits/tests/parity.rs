//! The Rust engine against upstream GPT-SoVITS in PyTorch, stage by stage, on the real weights.
//!
//! Needs the exported graphs (`KAFKA_SOVITS_MODEL`, from `tools/export_sovits_onnx.py`), the reference run's
//! folder (`KAFKA_SOVITS_FIXTURES`, from `tools/sovits_reference.py --top-k 1`), and ONNX Runtime
//! (`ORT_DYLIB_PATH`). Without them the test says so and passes: CI's `sovits` workflow sets all three.

use std::path::PathBuf;

use kafka_sovits::{EngineOptions, Provider, SovitsEngine, Split};

fn f32s(path: &PathBuf) -> Vec<f32> {
    let b = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    b.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

fn max_err(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len(), "lengths differ");
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

#[test]
fn rust_matches_upstream_pytorch() {
    let (Some(model), Some(fixtures)) = (
        std::env::var_os("KAFKA_SOVITS_MODEL"),
        std::env::var_os("KAFKA_SOVITS_FIXTURES"),
    ) else {
        eprintln!("KAFKA_SOVITS_MODEL and KAFKA_SOVITS_FIXTURES are not set: skipped");
        return;
    };
    let (model, fx) = (PathBuf::from(model), PathBuf::from(fixtures));
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let summary: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fx.join("lines.json")).expect("lines.json")).expect("json");
    assert_eq!(
        summary["top_k"], 1,
        "the fixtures must come from a greedy run (--top-k 1)"
    );
    let ref_text = std::fs::read_to_string(root.join("refs/kafka_ref_short.txt")).expect("transcript");
    let opts = EngineOptions {
        provider: Provider::Cpu,
        ..EngineOptions::default()
    };
    let mut engine = SovitsEngine::load(
        &model,
        &root.join("refs/kafka_ref_short.wav"),
        ref_text.trim(),
        &[],
        &opts,
    )
    .expect("load");
    engine.settings.sampling.top_k = 1;
    engine.settings.speed = 1.0;
    engine.settings.split = Split::None;

    let r = engine.reference().clone();
    let ids = |v: &serde_json::Value| {
        v.as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_i64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(r.ids, ids(&summary["ref_ids"]), "the transcript's phonemes");
    let e16 = max_err(&r.wav16k, &f32s(&fx.join("wav16k.f32")));
    let erefer = max_err(&r.refer, &f32s(&fx.join("refer.f32")));
    let efbank = max_err(&r.fbank, &f32s(&fx.join("fbank.f32")));
    let esv = max_err(&r.sv_emb, &f32s(&fx.join("sv_emb.f32")));
    let ege = max_err(&r.ge, &f32s(&fx.join("ge.f32")));
    let want_prompt = ids(&summary["prompt"]);
    let prompt_diff =
        r.prompt.iter().zip(&want_prompt).filter(|(a, b)| a != b).count() + r.prompt.len().abs_diff(want_prompt.len());
    eprintln!(
        "reference: 16 kHz clip {e16:.2e}, spectrogram {erefer:.2e}, fbank {efbank:.2e}, sv_emb {esv:.2e}, ge {ege:.2e}; \
         prompt tokens differing {prompt_diff} of {}",
        want_prompt.len()
    );
    assert!(
        e16 < 1e-3 && erefer < 1e-2 && efbank < 1e-2,
        "reference features drifted"
    );

    let mut tokens_differing = 0;
    for (i, line) in summary["lines"].as_array().unwrap().iter().enumerate() {
        let text = line["text"].as_str().unwrap();
        let phones = engine.front_end().phones(text);
        assert_eq!(
            phones.symbols,
            line["symbols"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_string())
                .collect::<Vec<_>>(),
            "line {i}: phonemes"
        );
        let want = ids(&line["semantic"]);
        if prompt_diff == 0 {
            let (tokens, ..) = engine.generate(&phones.ids, 1).expect("generate");
            let d = tokens.iter().zip(&want).filter(|(a, b)| a != b).count() + tokens.len().abs_diff(want.len());
            tokens_differing += d;
            eprintln!("line {i}: {} tokens, {d} differ", want.len());
        }
        // The decoder on upstream's own tokens, with PyTorch's noise for seed 1234.
        let audio = engine.vocode(&want, &phones.ids, None, 1234).expect("vocode");
        let ea = max_err(&audio, &f32s(&fx.join(format!("line{i}.f32"))));
        eprintln!("line {i}: audio largest error {ea:.2e}");
        assert!(ea < 5e-3, "line {i}: audio drifted ({ea})");
    }
    if prompt_diff == 0 {
        assert_eq!(tokens_differing, 0, "greedy tokens differ from PyTorch's");
    }
}

//! The Rust engine against the kit's PyTorch LuxTTS, on one line, end to end.
//!
//! The backup test needs only the bundled model and `ORT_DYLIB_PATH`.
//! The LuxTTS comparison needs three things and skips with a note if they are missing:
//! - `KAFKA_LUX_FIXTURES`: a folder written by `tools/export_luxtts_onnx.py --fixtures` (the line's phonemes,
//!   tokens, the reference clip's features, the noise and PyTorch's outputs);
//! - `KAFKA_LUX_ONNX`: the graphs exported in the same run;
//! - `ORT_DYLIB_PATH`: an ONNX Runtime library (the one in Python's onnxruntime wheel will do).
//!
//! CI's `lux` workflow sets all three on the real weights, downloaded and exported in the same run, on Linux and
//! on Windows. The reference clip is `refs/kafka_ref_short.wav`, as in the export tool.

use std::path::{Path, PathBuf};

use kafka_lux::dsp;
use kafka_lux::noise::torch_randn;
use kafka_lux::tokens::TokenTable;
use kafka_lux::{EngineOptions, LuxEngine, Provider};
use serde_json::Value;

fn setup() -> Option<(PathBuf, PathBuf)> {
    let fx = std::env::var_os("KAFKA_LUX_FIXTURES").map(PathBuf::from);
    let onnx = std::env::var_os("KAFKA_LUX_ONNX").map(PathBuf::from);
    match (fx, onnx, std::env::var_os("ORT_DYLIB_PATH")) {
        (Some(f), Some(o), Some(_)) => Some((f, o)),
        _ => {
            eprintln!("skipped: set KAFKA_LUX_FIXTURES, KAFKA_LUX_ONNX and ORT_DYLIB_PATH to run the parity test");
            None
        }
    }
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn f32s(dir: &Path, name: &str) -> Vec<f32> {
    let bytes = std::fs::read(dir.join(format!("{name}.f32"))).unwrap();
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

fn ids(v: &Value) -> Vec<i64> {
    v.as_array().unwrap().iter().map(|x| x.as_i64().unwrap()).collect()
}

fn max_err(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len(), "lengths differ");
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

#[test]
fn matches_pytorch() {
    let Some((fx, onnx)) = setup() else { return };
    let meta: Value = serde_json::from_slice(&std::fs::read(fx.join("fixture.json")).unwrap()).unwrap();
    let phonemes = meta["phonemes"].as_str().unwrap();
    let ref_phonemes = meta["ref_phonemes"].as_str().unwrap();

    // Phonemes to tokens, as _text_to_ids.
    let table = TokenTable::load(&onnx.join("tokens.txt")).unwrap();
    assert_eq!(table.ids(phonemes), ids(&meta["tokens"]));
    assert_eq!(table.ids(ref_phonemes), ids(&meta["prompt_tokens"]));

    // The reference clip's features, against torchaudio's.
    let ref_wav = repo().join("refs/kafka_ref_short.wav");
    let wav = dsp::read_wav(&ref_wav).unwrap();
    let prompt = dsp::prompt_features(&wav, 0.1, 0.1).unwrap();
    let want = f32s(&fx, "prompt_features");
    assert_eq!(prompt.frames as i64, meta["prompt_features_len"].as_i64().unwrap());
    let mel_err = max_err(&prompt.features, &want);
    // The same clip at 44.1 kHz: Rust's resampler against torchaudio's, through the backend's own load.
    let clip_44k = dsp::read_wav(&fx.join("ref_44k.wav")).unwrap();
    assert_eq!(clip_44k.sample_rate, 44_100);
    let resample_err = max_err(
        &dsp::resample(&clip_44k.samples, 44_100, 24_000),
        &f32s(&fx, "ref_44k_to_24k"),
    );
    let prompt_44k = dsp::prompt_features(&clip_44k, 0.1, 0.1).unwrap();
    let mel_44k_err = max_err(&prompt_44k.features, &f32s(&fx, "prompt_features_44k"));
    let rms_err = (prompt.rms - meta["prompt_rms"].as_f64().unwrap() as f32).abs();

    // The noise, against torch.randn after manual_seed.
    let noise = f32s(&fx, "noise");
    let noise_err = max_err(&torch_randn(meta["seed"].as_u64().unwrap(), noise.len()), &noise);

    // The inverse STFT alone, on PyTorch's spectrum.
    let re = f32s(&fx, "spec_re");
    let frames = re.len() / dsp::N_BINS;
    let istft_err = max_err(
        &dsp::Istft::new().run(&re, &f32s(&fx, "spec_im"), frames),
        &f32s(&fx, "audio_raw"),
    );

    // The whole line through ONNX Runtime with the seeded noise.
    let opts = EngineOptions {
        provider: Provider::Cpu,
        ..EngineOptions::default()
    };
    // A runtime that is not there fails, and the failure is not kept: the real one loads next.
    let missing = EngineOptions {
        runtime: Some("/nonexistent/onnxruntime-lib".into()),
        ..opts.clone()
    };
    assert!(LuxEngine::load(&onnx, &ref_wav, ref_phonemes, &missing).is_err());
    let mut engine = LuxEngine::load(&onnx, &ref_wav, ref_phonemes, &opts).unwrap();
    // Once one library is loaded, another is refused rather than silently ignored.
    let other = EngineOptions {
        runtime: Some(onnx.join("tokens.txt")),
        ..opts.clone()
    };
    let refused = LuxEngine::load(&onnx, &ref_wav, ref_phonemes, &other).err().unwrap();
    assert!(refused.to_string().contains("already loaded"), "{refused}");
    let trace = engine.run(&table.ids(phonemes), None).unwrap();
    let tc_err = max_err(&trace.text_condition, &f32s(&fx, "text_condition"));
    let feat_err = max_err(&trace.features, &f32s(&fx, "features"));
    let audio_err = max_err(&trace.audio, &f32s(&fx, "audio"));
    // The same with PyTorch's own noise (equal to the seeded draw, but kept separate from the RNG check).
    let trace2 = engine.run(&table.ids(phonemes), Some(&noise)).unwrap();
    let audio_err2 = max_err(&trace2.audio, &f32s(&fx, "audio"));

    println!(
        "parity: prompt_mel {mel_err:.2e}, resample {resample_err:.2e}, prompt_mel_from_44k {mel_44k_err:.2e}, prompt_rms {rms_err:.2e}, noise {noise_err:.2e}, istft {istft_err:.2e}, \
         text_condition {tc_err:.2e}, mel {feat_err:.2e}, audio {audio_err:.2e} (given noise {audio_err2:.2e})"
    );
    assert!(mel_err < 1e-3, "reference features differ by {mel_err}");
    assert!(
        resample_err < 1e-5,
        "resampling differs from torchaudio by {resample_err}"
    );
    // The top mel band lies above the resampler's 11.88 kHz cutoff, nearly silent, where the log turns a
    // 1e-6 sample difference into about 5e-3; torchaudio's own mel of the two resampled signals differs as
    // much there, and by under 3e-4 in every band below it.
    assert!(
        mel_44k_err < 1e-2,
        "features of the 44.1 kHz clip differ by {mel_44k_err}"
    );
    assert!(rms_err < 1e-5);
    assert!(noise_err < 1e-5, "noise differs by {noise_err}");
    assert!(istft_err < 1e-4, "istft differs by {istft_err}");
    assert!(tc_err < 1e-3, "text condition differs by {tc_err}");
    assert!(feat_err < 1e-2, "mel differs by {feat_err}");
    assert!(
        audio_err < 1e-2 && audio_err2 < 1e-2,
        "audio differs by {audio_err} / {audio_err2}"
    );
}

/// Phonemes from a map (the fixture's, made by the helper's rule).
struct MapPhonemizer(std::collections::HashMap<String, String>);

impl kafka_lux::Phonemizer for MapPhonemizer {
    fn phonemize(&mut self, text: &str) -> kafka_lux::Result<String> {
        self.0
            .get(text)
            .cloned()
            .ok_or_else(|| kafka_lux::Error::Phonemizer(format!("no phonemes for {text:?}")))
    }
}

#[test]
fn streams_as_python_does() {
    let Some((fx, onnx)) = setup() else { return };
    let meta: Value = serde_json::from_slice(&std::fs::read(fx.join("fixture.json")).unwrap()).unwrap();
    let stream = &meta["stream"];
    let text = stream["text"].as_str().unwrap();
    let map = stream["phonemes"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
        .collect();
    let mut phonemizer = MapPhonemizer(map);
    let opts = EngineOptions {
        provider: Provider::Cpu,
        ..EngineOptions::default()
    };
    let ref_wav = repo().join("refs/kafka_ref_short.wav");
    let ref_phonemes = meta["ref_phonemes"].as_str().unwrap();
    let mut engine = LuxEngine::load(&onnx, &ref_wav, ref_phonemes, &opts).unwrap();
    engine.force_streaming(true);
    let mut pieces: Vec<Vec<f32>> = Vec::new();
    let said = engine
        .say_streaming(text, &mut phonemizer, 1.0, 0.0, &mut |w| pieces.push(w.to_vec()))
        .unwrap();
    assert_eq!(said.clauses, 2);
    let want_pieces: Vec<usize> = stream["pieces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_u64().unwrap() as usize)
        .collect();
    assert_eq!(pieces.iter().map(Vec::len).collect::<Vec<_>>(), want_pieces);
    let audio: Vec<f32> = pieces.concat();
    let err = max_err(&audio, &f32s(&fx, "stream_audio"));
    println!(
        "stream parity: audio {err:.2e}, first audio {:?} of {:?}",
        said.first_audio, said.elapsed
    );
    assert!(err < 1e-2, "streamed audio differs by {err}");
    // Off, the same line is made whole.
    let mut whole = EngineOptions {
        provider: Provider::Cpu,
        ..EngineOptions::default()
    };
    whole.stream = false;
    let mut engine = LuxEngine::load(&onnx, &ref_wav, ref_phonemes, &whole).unwrap();
    engine.force_streaming(true);
    let said = engine
        .say_streaming(text, &mut phonemizer, 1.0, 0.0, &mut |_| {})
        .unwrap();
    assert_eq!(said.clauses, 1);
}

/// The bundled backup graph draws its own noise. Check the format and the scale of its
/// output, without comparing two different takes sample by sample.
#[test]
fn backup_speaks_on_the_processor() {
    use kafka_lux::backup::BackupVoice;

    let Some(lib) = std::env::var_os("ORT_DYLIB_PATH") else {
        eprintln!("skipped: set ORT_DYLIB_PATH to test the backup voice");
        return;
    };
    let model = repo().join("piper/en_US-kafka-medium.onnx");
    let mut voice = BackupVoice::load(&model, Path::new(&lib)).unwrap();
    assert!(voice.say("", 1.0).unwrap().is_empty());
    // "Keep your voice down." from the standard lines, already phonemised.
    let sentence = "kˈiːp jʊɹ vˈɔɪs dˈaʊn.";
    let samples = voice.say(sentence, 1.0).unwrap();
    let peak = samples.iter().map(|x| x.abs()).fold(0.0, f32::max);
    let rms = (samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt();
    assert!((12_000..96_000).contains(&samples.len()));
    assert!((0.8..1.3).contains(&peak));
    assert!((0.02..0.4).contains(&rms));
    assert!(voice.say(sentence, 2.5).unwrap().len() < samples.len());
}

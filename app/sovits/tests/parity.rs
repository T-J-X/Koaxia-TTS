//! The Rust engine against a PyTorch run, stage by stage, on the real weights.
//!
//! Needs an exported folder (`KAFKA_SOVITS_MODEL`, from `tools/export_sovits_onnx.py`), a run to compare with
//! (`KAFKA_SOVITS_FIXTURES`), and ONNX Runtime (`ORT_DYLIB_PATH`). The run is either this repository's own networks
//! (the same tool's `--fixtures`) or GPT-SoVITS itself (`tools/sovits_reference.py --top-k 1`); both write the
//! same files. A folder exported without `--voice-graphs` cannot encode the clip: its `voice.json` speaks, and the
//! clip's features are compared all the same. A folder with the GPT as two graphs is held to it in both layouts. Without
//! the first two the test says so and passes.
//!
//! The speed work that changes a line's samples (`kafka_sovits::Faster`) has no PyTorch run to be held to: it is held
//! to the engine without it, on the same folder. The tokens must be equal; the sound is another take of the sentence,
//! so only what a take cannot do without being wrong is asked of it: the same length, and loud where the other is loud.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kafka_lux::dsp::read_wav;
use kafka_sovits::voice::Clip;
use kafka_sovits::{
    EngineOptions, FIRST_CHUNK, Faster, Fragment, Provider, Settings, SovitsConfig, SovitsEngine, Split, Stop, Voice,
};

fn floats(path: PathBuf) -> Vec<f32> {
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

fn apart(what: &str, a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len(), "{what}: the lengths differ");
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

/// Together over 300 phonemes with no full stop: what they may take is more than the longest cache, what they take is not.
const LONG: [&str; 7] = [
    "Keep your voice down",
    "the guards at the northern gate change their watch when the second bell rings",
    "and the one who carries the lantern always looks towards the harbour first",
    "so we follow the old wall as far as the broken tower",
    "wait there until the patrol has gone past the market square",
    "cross the bridge before the light comes back around",
    "and if anybody asks what you are doing out so late you tell them that you are looking for a lost dog",
];

#[test]
fn rust_matches_pytorch() {
    let folder = |name| std::env::var_os(name).map(PathBuf::from);
    let (Some(model), Some(reference)) = (folder("KAFKA_SOVITS_MODEL"), folder("KAFKA_SOVITS_FIXTURES")) else {
        eprintln!("KAFKA_SOVITS_MODEL and KAFKA_SOVITS_FIXTURES are not set: skipped");
        return;
    };
    let refs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../refs");
    let clip = refs.join("kafka_ref_short.wav");
    let words = std::fs::read_to_string(refs.join("kafka_ref_short.txt")).unwrap();
    let text = std::fs::read_to_string(reference.join("lines.json")).unwrap();
    let summary: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(summary["top_k"], 1, "the reference must be a greedy run (--top-k 1)");
    eprintln!(
        "against {}",
        summary["source"].as_str().unwrap_or("GPT-SoVITS's own run")
    );
    let ints = |v: &serde_json::Value| -> Vec<i64> { serde_json::from_value(v.clone()).unwrap() };

    let cfg = SovitsConfig::load(&model).unwrap();
    let ready = Clip::prepare(&read_wav(&clip).unwrap(), &cfg).unwrap();
    let wav16k = apart("16 kHz", &ready.wav16k, &floats(reference.join("wav16k.f32")));
    let refer = apart("spectrogram", &ready.refer, &floats(reference.join("refer.f32")));
    let fbank = apart("filterbank", &ready.fbank, &floats(reference.join("fbank.f32")));

    let opts = EngineOptions {
        provider: Provider::Cpu,
        ..EngineOptions::default()
    };
    let encodes = model.join("hubert.onnx").is_file();
    let mut voice = if encodes {
        Voice::encode(&model, &cfg, &[clip], &words, Default::default(), &opts).unwrap()
    } else {
        Voice::read(&model.join("voice.json")).unwrap()
    };
    let ge = apart("voice", &voice.ge, &floats(reference.join("ge.f32")));
    let theirs = ints(&summary["prompt"]);
    let prompt_differs = voice.prompt.iter().zip(&theirs).filter(|(a, b)| a != b).count();
    eprintln!(
        "clip: 16 kHz {wav16k:.1e}, spectrogram {refer:.1e}, filterbank {fbank:.1e}, voice {ge:.1e}; \
         {prompt_differs} of {} prompt tokens differ ({})",
        theirs.len(),
        if encodes { "encoded here" } else { "from voice.json" }
    );
    assert_eq!(voice.prompt.len(), theirs.len());
    assert!(
        wav16k < 1e-3 && refer < 1e-2 && fbank < 2e-2 && ge < 5e-2,
        "the clip's features drifted"
    );
    // Each line from the reference's prompt, so one flipped token in the clip does not hide the rest.
    voice.prompt = theirs;

    let both = model.join("t2s_step.onnx").is_file();
    let mut grown = Vec::new();
    for fixed in if both { &[false, true][..] } else { &[false] } {
        let fixed = *fixed;
        let opts = EngineOptions {
            fixed_cache: Some(fixed),
            ..opts.clone()
        };
        let mut engine = SovitsEngine::load_with_voice(&model, voice.clone(), &opts).unwrap();
        engine.settings = Settings {
            speed: 1.0,
            split: Split::None,
            ..Settings::default()
        };
        engine.settings.sampling.top_k = 1;
        engine.settings.sampling.top_p = 1.0;
        engine.settings.sampling.temperature = 1.0;
        assert_eq!(
            engine.transcript_ids(),
            ints(&summary["ref_ids"]),
            "the transcript's phonemes"
        );
        for (i, line) in summary["lines"].as_array().unwrap().iter().enumerate() {
            let phones = engine.front_end().phones(line["text"].as_str().unwrap());
            let symbols: Vec<String> = serde_json::from_value(line["symbols"].clone()).unwrap();
            assert_eq!(phones.symbols, symbols, "line {i}: the phonemes of {}", line["text"]);
            let theirs = ints(&line["semantic"]);
            let made = engine.generate(&phones.ids, 1, &Stop::new()).unwrap();
            assert_eq!(made.tokens, theirs, "line {i}: greedy tokens");
            let seed = summary["seed"].as_u64().unwrap();
            let audio = engine.vocode(&theirs, &phones.ids, seed).unwrap();
            let far = apart("audio", &audio, &floats(reference.join(format!("line{i}.f32"))));
            eprintln!(
                "line {i}, {}: {} tokens match, {:.1} ms each; audio {far:.1e}",
                if fixed {
                    "caches of a fixed length"
                } else {
                    "caches that grow"
                },
                theirs.len(),
                1e3 * made.steps.iter().sum::<Duration>().as_secs_f64() / made.steps.len() as f64
            );
            assert!(far < 5e-3, "line {i}: the audio drifted by {far}");

            // Its time runs out in the middle: the token under way is the last, and the next line is right at once.
            let whole = made.prefill + made.steps.iter().sum::<Duration>();
            let time = whole / 2;
            let e = engine.generate(&phones.ids, 1, &Stop::at(Instant::now() + time)).err();
            assert!(matches!(e, Some(kafka_sovits::Error::Stopped)), "{e:?}");
            let (start, steps) = engine.unfinished();
            assert!(steps.len() < theirs.len());
            if let Some((_, before)) = steps.split_last() {
                assert!(
                    start + before.iter().sum::<Duration>() <= time,
                    "it went on after its time"
                );
            }
            let again = engine.generate(&phones.ids, 1, &Stop::new()).unwrap();
            assert_eq!(again.tokens, theirs, "line {i}: after a line that was stopped");
        }
        // Short, usual, too long for the usual cache, and short again: the two layouts say the same in every cache.
        let long = LONG.join(", ");
        let made: Vec<Vec<i64>> = [LONG[0], &LONG[..2].join(", "), &long, LONG[0]]
            .iter()
            .map(|text| {
                let ids = engine.front_end().phones(text).ids;
                engine.generate(&ids, 1, &Stop::new()).unwrap().tokens
            })
            .collect();
        eprintln!(
            "short, usual, long, short: {:?} tokens",
            made.iter().map(Vec::len).collect::<Vec<_>>()
        );
        if fixed {
            assert!(made == grown, "the two layouts differ");
        } else {
            grown = made;
        }
    }

    // Half precision may pick another token now and then: the export holds it to PyTorch. Here, that it speaks.
    if model.join("t2s_step_fp16.onnx").is_file() {
        let opts = EngineOptions { fp16: true, ..opts };
        let mut engine = SovitsEngine::load_with_voice(&model, voice, &opts).unwrap();
        let said = engine.say("Keep your voice down.").unwrap();
        assert!(engine.fixed_cache() && said.seconds() > 0.5 && said.seconds() < 8.0);
        eprintln!("half precision: {} tokens, {:.1} s", said.tokens(), said.seconds());
    }
}

/// How loud a take is in each 50 ms, for [`alike`]: long enough that a frame more or less does not count.
fn loudness(audio: &[f32]) -> Vec<f32> {
    audio
        .chunks(1600)
        .map(|c| (c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32).sqrt())
        .collect()
}

/// How far two takes of a sentence are loud in the same places: the correlation of their loudness, 1 for the same
/// take. A take with a piece left out, said twice or out of place falls far under what two takes of one sentence get.
fn alike(a: &[f32], b: &[f32]) -> f32 {
    let (a, b) = (loudness(a), loudness(b));
    let n = a.len().min(b.len());
    let mean = |x: &[f32]| x.iter().sum::<f32>() / x.len() as f32;
    let (ma, mb) = (mean(&a[..n]), mean(&b[..n]));
    let (mut ab, mut aa, mut bb) = (0.0, 0.0, 0.0);
    for (x, y) in a[..n].iter().zip(&b[..n]) {
        ab += (x - ma) * (y - mb);
        aa += (x - ma) * (x - ma);
        bb += (y - mb) * (y - mb);
    }
    ab / (aa * bb).sqrt().max(1e-12)
}

/// The decoder with its inputs padded, and a sentence's sound in pieces, each against the same line without it.
#[test]
fn the_speed_work_says_the_same_line() {
    let Some(model) = std::env::var_os("KAFKA_SOVITS_MODEL").map(PathBuf::from) else {
        eprintln!("KAFKA_SOVITS_MODEL is not set: skipped");
        return;
    };
    let opts = EngineOptions {
        provider: Provider::Cpu,
        seed: Some(1234),
        ..EngineOptions::default()
    };
    let mut engine = SovitsEngine::load(&model, &opts).unwrap();
    // Two sentences that come in pieces (the second in several), and one too short for that.
    let line = "Meet me at the inn in Stormwind after the raid, and bring the potions. Imagine getting accepted like \
                L G D, celebrating with two liquor chocolates, and strolling into work in a dress. Really?";
    let trials = [
        (
            "padded",
            Faster {
                padded_decoder: true,
                chunks: None,
            },
        ),
        (
            "in pieces",
            Faster {
                padded_decoder: false,
                chunks: Some(FIRST_CHUNK),
            },
        ),
        (
            "padded and in pieces",
            Faster {
                padded_decoder: true,
                chunks: Some(FIRST_CHUNK),
            },
        ),
    ];
    for speed in [1.0, Settings::default().speed] {
        engine.settings.speed = speed;
        let mut say = |faster: Faster| {
            engine.faster = faster;
            engine.set_seed(Some(1234));
            let mut pieces: Vec<Fragment> = Vec::new();
            let said = engine
                .say_streaming(line, &Stop::new(), &mut |piece| pieces.push(piece.clone()))
                .unwrap();
            (said, pieces)
        };
        let (whole, handed) = say(Faster::default());
        assert_eq!(whole.fragments.len(), 3);
        assert!(handed.iter().all(|f| !f.more) && handed.len() == 3);
        for (name, faster) in trials {
            let (said, pieces) = say(faster);
            let what = format!("{name}, speed {speed}");
            // What was handed over is the line, piece by piece, and each sentence ends with a piece that is its last.
            let handed: Vec<f32> = pieces.iter().flat_map(|f| f.audio.iter().copied()).collect();
            assert!(handed == said.audio, "{what}: the pieces are not the line");
            assert_eq!(pieces.iter().filter(|f| !f.more).count(), 3, "{what}");
            assert!(!pieces.last().unwrap().more, "{what}");
            let joins = pieces.iter().filter(|f| f.more).count();
            assert_eq!(joins > 0, faster.chunks.is_some(), "{what}: {joins} joins");
            let mut worst = 1f32;
            for (i, (ours, theirs)) in said.fragments.iter().zip(&whole.fragments).enumerate() {
                assert_eq!(ours.tokens, theirs.tokens, "{what}, sentence {i}: the tokens");
                // Each window of a sentence in pieces is stretched by itself, to a whole frame: up to a frame each.
                let frames = 1 + ours.tokens.len() / 48;
                let apart = ours.audio.len().abs_diff(theirs.audio.len());
                let most = if speed == 1.0 { 0 } else { 640 * frames };
                assert!(apart <= most, "{what}, sentence {i}: {apart} samples longer or shorter");
                assert!(ours.audio.iter().all(|s| s.is_finite() && s.abs() <= 1.0), "{what}");
                let same = alike(&ours.audio, &theirs.audio);
                worst = worst.min(same);
                assert!(same > 0.75, "{what}, sentence {i}: loud in other places ({same:.3})");
            }
            // A sentence too short for a first piece is decoded whole, with the same noise: the same samples.
            if !faster.padded_decoder {
                assert!(
                    said.fragments[2].audio == whole.fragments[2].audio,
                    "{what}: the short sentence"
                );
            }
            eprintln!("{what}: the tokens match; {joins} joins; loudness alike to {worst:.3} at least");
        }
    }
}

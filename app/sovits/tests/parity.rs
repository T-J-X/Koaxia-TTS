//! The Rust engine against a PyTorch run, stage by stage, on the real weights.
//!
//! Needs an exported folder (`KAFKA_SOVITS_MODEL`, from `tools/export_sovits_onnx.py`), a run to compare with
//! (`KAFKA_SOVITS_FIXTURES`), and ONNX Runtime (`ORT_DYLIB_PATH`). The run is either this repository's own networks
//! (the same tool's `--fixtures`) or GPT-SoVITS itself (`tools/sovits_reference.py --top-k 1`); both write the
//! same files. A folder exported without `--voice-graphs` cannot encode the clip: its `voice.json` speaks, and the
//! clip's features are compared all the same. A folder with the GPT as two graphs is held to it in both layouts. Without
//! the first two the test says so and passes.
//!
//! What a graphics card gets (sentences padded to a few lengths, their sound in windows, `kafka_sovits::decoder`) is held
//! to PyTorch here as well, on the processor, and at the recipe's speed to the same sentences as they are. A sentence that
//! is heard in pieces (`SovitsEngine::early`) has no such run to be held to: the tokens must be equal, and of the sound,
//! which is another take, only what a take cannot do without being wrong is asked: every frame, and loud where the
//! sentence made whole is loud.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kafka_lux::dsp::read_wav;
use kafka_sovits::voice::Clip;
use kafka_sovits::{
    EngineOptions, Fragment, Provider, Settings, SovitsConfig, SovitsEngine, Split, Stop, Synthesis, Voice,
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
        threads: 2,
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
            padded_decoder: fixed,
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
            let expected = engine.greedy_reference(&phones.ids, &theirs, &Stop::new()).unwrap();
            let cut = expected.len() < theirs.len();
            if cut {
                eprintln!(
                    "line {i}: all {} greedy tokens match, the player keeps {}",
                    theirs.len(),
                    expected.len()
                );
            }
            let made = engine.generate(&phones.ids, 1, &Stop::new()).unwrap();
            assert_eq!(made.cut, cut, "line {i}: generation limit");
            assert!(made.tokens == expected, "line {i}: greedy tokens differ");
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
                expected.len(),
                1e3 * made.steps.iter().sum::<Duration>().as_secs_f64() / made.steps.len() as f64
            );
            assert!(far < 5e-3, "line {i}: the audio drifted by {far}");

            // Its time runs out in the middle: the token under way is the last, and the next line is right at once.
            let whole = made.prefill + made.steps.iter().sum::<Duration>();
            let time = whole / 2;
            let e = engine.generate(&phones.ids, 1, &Stop::at(Instant::now() + time)).err();
            assert!(matches!(e, Some(kafka_sovits::Error::Stopped)), "{e:?}");
            let (start, steps) = engine.unfinished();
            assert!(steps.len() < expected.len());
            if let Some((_, before)) = steps.split_last() {
                assert!(
                    start + before.iter().sum::<Duration>() <= time,
                    "it went on after its time"
                );
            }
            let again = engine.generate(&phones.ids, 1, &Stop::new()).unwrap();
            assert_eq!(
                again.cut, cut,
                "line {i}: generation limit after a line that was stopped"
            );
            assert!(
                again.tokens == expected,
                "line {i}: tokens differ after a line that was stopped"
            );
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

/// A line as a graphics card gets it, against the same line as it is, and its long first sentence in pieces.
#[test]
fn a_card_says_the_same_line_and_a_long_sentence_comes_early() {
    let Some(model) = std::env::var_os("KAFKA_SOVITS_MODEL").map(PathBuf::from) else {
        eprintln!("KAFKA_SOVITS_MODEL is not set: skipped");
        return;
    };
    // The second sentence is long as well, but the first leaves the time to make it whole.
    let line = "Imagine getting accepted like that, and strolling into work in a dress. Meet me at the inn in Stormwind \
                after the raid. Of course.";
    let engine = |padded_decoder| {
        let opts = EngineOptions {
            provider: Provider::Cpu,
            padded_decoder,
            threads: 2,
            ..EngineOptions::default()
        };
        SovitsEngine::load(&model, &opts).unwrap()
    };
    let say = |engine: &mut SovitsEngine, early| -> Synthesis {
        engine.early = early;
        engine.set_seed(Some(1234));
        let mut handed: Vec<Fragment> = Vec::new();
        let said = engine
            .say_streaming(line, &Stop::new(), &mut |piece| handed.push(piece.clone()))
            .unwrap();
        // What was handed over is the line, and each sentence ends with a piece that is its last.
        let all: Vec<f32> = handed.iter().flat_map(|f| f.audio.iter().copied()).collect();
        assert!(all == said.audio, "the pieces are not the line");
        assert_eq!(handed.iter().filter(|f| !f.more).count(), 3);
        assert!(!handed.last().unwrap().more && said.audio.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        if !early {
            assert_eq!(handed.iter().any(|f| f.more), engine.padded_decoder());
            if engine.padded_decoder() {
                // Collect the very same windows, this time without any handoffs. The last piece adds the pause.
                let first = &said.fragments[0];
                let collected = engine.vocode(&first.tokens, &first.phones.ids, 1234).unwrap();
                assert_eq!(
                    first.audio.len(),
                    collected.len() + (engine.settings.fragment_interval * said.sample_rate as f32) as usize
                );
                assert_eq!(
                    apart("delivered windows", &first.audio[..collected.len()], &collected),
                    0.0
                );
            }
        }
        said
    };
    let (mut plain, mut card) = (engine(false), engine(true));
    let split = card.config().decoder().len() == 2;
    assert_eq!(card.padded_decoder(), split);
    assert!(!plain.padded_decoder() && !plain.early_enabled());
    let (whole, on_a_card) = (say(&mut plain, false), say(&mut card, false));
    let (early, early_on_a_card) = (say(&mut plain, true), say(&mut card, true));
    for (i, whole) in whole.fragments.iter().enumerate() {
        let [padded, early, early_padded] = [&on_a_card, &early, &early_on_a_card].map(|take| &take.fragments[i]);
        for take in [padded, early, early_padded] {
            assert_eq!(take.tokens, whole.tokens, "sentence {i}: other tokens");
        }
        let far = apart("padded", &padded.audio, &whole.audio);
        let far_early = apart("early, padded", &early_padded.audio, &early.audio);
        let (other, alike) = (
            apart("early", &early.audio, &whole.audio),
            alike(&early.audio, &whole.audio),
        );
        eprintln!(
            "sentence {i}: as a card gets it {far:.1e}, and early {far_early:.1e}; early and not {other:.1e}, loudness \
             alike to {alike:.3}"
        );
        assert!(
            far < 5e-3 && far_early < 5e-3,
            "sentence {i}: padding or windows change it"
        );
        // Made in pieces it is another take, of the same length. The others are made whole, and nothing changes.
        assert!(
            if split && i == 0 {
                other > 5e-3 && alike > 0.9
            } else {
                other < 5e-3
            },
            "sentence {i}: early and not {other}, loudness alike to {alike}"
        );
    }
}

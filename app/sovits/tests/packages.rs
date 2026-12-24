//! The English front end against the Python packages it replaces, on what they gave for fixed inputs
//! (`tests/data/english_packages.json`, written by `tools/sovits_text_cases.py`).
//!
//! Number words and tokens need nothing else. Compounds and unknown words need the model folder's data files
//! (`KAFKA_SOVITS_MODEL`); without it that test says so and passes.

use std::path::PathBuf;

use kafka_sovits::text::g2p::{Gru, homograph_reading, tokenize};
use kafka_sovits::text::normalize::expand;
use kafka_sovits::text::numbers;
use kafka_sovits::text::segment::Segmenter;
use serde_json::Value;

fn cases() -> Value {
    serde_json::from_str(include_str!("data/english_packages.json")).unwrap()
}

fn strings(v: &Value) -> Vec<String> {
    serde_json::from_value(v.clone()).unwrap()
}

/// `[input, output]` pairs that `ours` does not give, as "input: ours, not theirs".
fn differing(pairs: &Value, ours: impl Fn(&str) -> String) -> Vec<String> {
    let pairs = pairs.as_array().unwrap();
    assert!(!pairs.is_empty());
    pairs
        .iter()
        .filter_map(|p| {
            let (input, theirs) = (p[0].as_str().unwrap(), p[1].as_str().unwrap());
            let ours = ours(input);
            (ours != theirs).then(|| format!("{input}: {ours:?}, not {theirs:?}"))
        })
        .collect()
}

#[test]
fn numbers_read_as_inflect_reads_them() {
    let all = &cases()["inflect"];
    let none: Vec<String> = Vec::new();
    assert_eq!(differing(&all["plain"], |n| numbers::cardinal(n, "")), none);
    assert_eq!(differing(&all["with_and"], |n| numbers::cardinal(n, "and")), none);
    assert_eq!(differing(&all["pairs"], |n| numbers::pairs(n.parse().unwrap())), none);
    assert_eq!(differing(&all["ordinal_suffix"], numbers::ordinal_suffix), none);
    assert_eq!(
        differing(&all["ordinal_words"], |n| numbers::ordinal_words(&numbers::cardinal(
            n, "and"
        ))),
        none
    );
    let digits = |n: &str| numbers::ordinal_from_digits(n.trim_end_matches(|c: char| c.is_ascii_alphabetic()));
    assert_eq!(differing(&all["ordinal_from_digits"], digits), none);
}

#[test]
fn accented_letters_are_the_ones_unicode_takes_apart() {
    let all = cases();
    let table = all["unicodedata"].as_object().unwrap();
    assert!(table.len() > 40);
    for (plain, accented) in table {
        for c in accented.as_str().unwrap().chars() {
            assert_eq!(expand(&c.to_string()), *plain, "U+{:04X}", c as u32);
        }
    }
}

#[test]
fn tokens_are_tweet_tokenizers() {
    for case in cases()["tweet_tokenizer"].as_array().unwrap() {
        let line = case[0].as_str().unwrap();
        assert_eq!(tokenize(line), strings(&case[1]), "{line}");
    }
}

/// GPT-SoVITS picks a homograph's reading with nltk's tagger; here a rule reads the words beside it.
#[test]
fn homographs_read_right_at_least_as_often_as_with_nltks_tagger() {
    let all = cases();
    let lines = all["homographs"].as_array().unwrap();
    let (mut wrong, mut tagger_wrong) = (Vec::new(), Vec::new());
    for case in lines {
        let (line, at) = (case[0].as_str().unwrap(), case[1].as_u64().unwrap() as usize);
        let words: Vec<String> = tokenize(line).iter().map(|t| t.to_lowercase()).collect();
        let first = homograph_reading(case[2].as_str().unwrap(), &words, at);
        let right = case[3].as_bool().unwrap();
        if first != right {
            wrong.push(line);
        }
        if case[4].as_bool().unwrap() != right {
            tagger_wrong.push(line);
        }
    }
    eprintln!(
        "of {} homographs, {} read wrong: {wrong:#?}\nand {} with nltk's tagger: {tagger_wrong:#?}",
        lines.len(),
        wrong.len(),
        tagger_wrong.len()
    );
    assert!(wrong.len() <= tagger_wrong.len());
}

#[test]
fn compounds_and_unknown_words_read_as_wordsegment_and_g2p_en_read_them() {
    let Some(model) = std::env::var_os("KAFKA_SOVITS_MODEL").map(PathBuf::from) else {
        eprintln!("KAFKA_SOVITS_MODEL is not set: skipped");
        return;
    };
    let text = |name| std::fs::read_to_string(model.join(name)).unwrap();
    let segmenter = Segmenter::parse(&text("en_unigrams.txt"), &text("en_bigrams.txt"));
    let gru = Gru::parse(&std::fs::read(model.join("en_g2p.bin")).unwrap()).unwrap();
    let all = cases();
    let none: Vec<String> = Vec::new();
    assert_eq!(differing(&all["g2p_en"], |w| gru.predict(w).join(" ")), none);
    for case in all["wordsegment"].as_array().unwrap() {
        let word = case[0].as_str().unwrap();
        assert_eq!(segmenter.segment(word), strings(&case[1]), "{word}");
    }
}

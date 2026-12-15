//! The English front end: a chat line to GPT-SoVITS v2 phoneme ids, as upstream's
//! `get_phones_and_bert(text, "en", "v2")` gives them, in Rust and without espeak-ng.
//!
//! The data comes from the model folder (written by `tools/export_sovits_onnx.py`): `symbols.txt` (the v2
//! symbol table, one per line), `en_dict.txt` and `en_names.txt` (word, tab, ARPAbet), `en_homographs.txt`,
//! `en_g2p.bin` (the `g2p_en` GRU), `en_unigrams.txt` and `en_bigrams.txt` (`wordsegment`'s counts).

pub mod g2p;
pub mod normalize;
pub mod numbers;
pub mod segment;

use std::collections::HashMap;
use std::path::Path;

use crate::{Error, Result, read_text};
use g2p::{EnglishG2p, Gru};
use segment::Segmenter;

pub const FILES: [&str; 7] = [
    "symbols.txt",
    "en_dict.txt",
    "en_names.txt",
    "en_homographs.txt",
    "en_g2p.bin",
    "en_unigrams.txt",
    "en_bigrams.txt",
];

/// One line's phonemes: what upstream prints as the normalised text, the symbols and their ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phones {
    pub norm: String,
    pub symbols: Vec<String>,
    pub ids: Vec<i64>,
}

pub struct FrontEnd {
    g2p: EnglishG2p,
    ids: HashMap<String, i64>,
}

impl FrontEnd {
    pub fn load(folder: &Path) -> Result<Self> {
        let symbols = read_text(&folder.join("symbols.txt"))?;
        let gru = Gru::parse(&crate::read_file(&folder.join("en_g2p.bin"))?)?;
        let segmenter = Segmenter::parse(
            &read_text(&folder.join("en_unigrams.txt"))?,
            &read_text(&folder.join("en_bigrams.txt"))?,
        );
        let g2p = EnglishG2p::new(
            &read_text(&folder.join("en_dict.txt"))?,
            &read_text(&folder.join("en_names.txt"))?,
            &read_text(&folder.join("en_homographs.txt"))?,
            gru,
            segmenter,
        );
        Self::with_symbols(g2p, &symbols)
    }

    pub fn with_symbols(g2p: EnglishG2p, symbols: &str) -> Result<Self> {
        let ids: HashMap<String, i64> = symbols
            .lines()
            .enumerate()
            .map(|(i, s)| (s.to_string(), i as i64))
            .collect();
        for needed in [",", ".", "-", "AH0", "UNK"] {
            if !ids.contains_key(needed) {
                return Err(Error::Format(format!("symbols.txt has no {needed:?}")));
            }
        }
        Ok(FrontEnd { g2p, ids })
    }

    fn once(&self, text: &str) -> Phones {
        let mut t = text.to_string();
        while t.contains("  ") {
            t = t.replace("  ", " ");
        }
        let norm = normalize::text_normalize(&t);
        // english.g2p's replace_phs: unknown symbols are dropped, "'" becomes "-".
        let mut symbols: Vec<String> = self
            .g2p
            .phonemes(&norm)
            .into_iter()
            .filter_map(|p| {
                if self.ids.contains_key(&p) {
                    Some(p)
                } else if p == "'" {
                    Some("-".into())
                } else {
                    None
                }
            })
            .collect();
        // cleaner.clean_text: a very short line gets a leading comma.
        if symbols.len() < 4 {
            symbols.insert(0, ",".into());
        }
        let ids = symbols.iter().map(|s| self.ids[s]).collect();
        Phones { norm, symbols, ids }
    }

    /// `get_phones_and_bert(text, "en", "v2")`: under six phonemes, the line is read again after a ".".
    pub fn phones(&self, text: &str) -> Phones {
        let p = self.once(text);
        if p.ids.len() < 6 {
            self.once(&format!(".{text}"))
        } else {
            p
        }
    }
}

/// `get_tts_wav`: a line that does not end in a stop gets one.
pub fn with_stop(text: &str) -> String {
    let t = text.trim_matches('\n');
    match t.chars().last() {
        Some(c) if "，。？！,.?!~:：—…".contains(c) => t.to_string(),
        _ => format!("{t}."),
    }
}

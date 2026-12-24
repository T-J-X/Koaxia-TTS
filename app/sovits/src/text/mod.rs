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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Phones {
    pub norm: String,
    pub symbols: Vec<String>,
    pub ids: Vec<i64>,
}

impl Phones {
    /// Whether there is anything to say: a line in another script comes to its punctuation alone.
    pub fn has_sound(&self) -> bool {
        self.symbols
            .iter()
            .any(|s| s.starts_with(|c: char| c.is_ascii_alphabetic()))
    }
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
        if segmenter.is_empty() {
            return Err(Error::Format(
                "en_unigrams.txt has no words: export the model again".into(),
            ));
        }
        let g2p = EnglishG2p::new(
            &read_text(&folder.join("en_dict.txt"))?,
            &read_text(&folder.join("en_names.txt"))?,
            &read_text(&folder.join("en_homographs.txt"))?,
            gru,
            segmenter,
        );
        // A cut-off copy would load, and spell out every word.
        if g2p.is_empty() {
            return Err(Error::Format("en_dict.txt has no words: export the model again".into()));
        }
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

const SPLITS: &str = "，。？！,.?!~:：—…";

/// How a chat line is cut into fragments, each said on its own (upstream's `text_split_method`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Split {
    /// "cut0": the whole line at once.
    None,
    /// "cut3": at "。" only. An English line has none, so it stays whole.
    Ideographic,
    /// "cut4": at "." not between digits: one fragment a sentence, so each can be heard as it is made.
    Periods,
}

impl std::str::FromStr for Split {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, String> {
        match s {
            "cut0" | "none" => Ok(Split::None),
            "cut3" => Ok(Split::Ideographic),
            "cut4" | "periods" => Ok(Split::Periods),
            other => Err(format!("unknown split {other:?} (cut0, cut3, cut4)")),
        }
    }
}

/// The most characters in one fragment (`split_big_text`): a longer one is cut at its punctuation.
const LONGEST: usize = 510;

/// `split_big_text`: segments between punctuation, packed into pieces of up to [`LONGEST`] characters. A segment
/// longer than that stays whole, as upstream leaves it.
fn split_big(text: String) -> Vec<String> {
    if text.chars().count() <= LONGEST {
        return vec![text];
    }
    let (mut out, mut piece, mut length) = (Vec::new(), String::new(), 0);
    for segment in text.split_inclusive(|c| SPLITS.contains(c)) {
        let n = segment.chars().count();
        if length + n > LONGEST && !piece.is_empty() {
            out.push(std::mem::take(&mut piece));
            length = 0;
        }
        piece.push_str(segment);
        length += n;
    }
    out.push(piece);
    out
}

/// `TextPreprocessor.preprocess`'s text half for English: collapse repeated punctuation, cut, merge pieces
/// under five characters into the one before, end each fragment with a stop, and cut the very long ones.
pub fn fragments(text: &str, split: Split) -> Vec<String> {
    // replace_consecutive_punctuation over ! ? … , . -
    let punct = |c: char| "!?…,.-".contains(c);
    let mut collapsed = String::with_capacity(text.len());
    let mut prev_punct = false;
    for c in text.chars() {
        let p = punct(c);
        if !(p && prev_punct) {
            collapsed.push(c);
        }
        prev_punct = p;
    }
    let mut t = collapsed.trim_matches('\n').to_string();
    if t.is_empty() {
        return Vec::new();
    }
    // pre_seg_text: a line whose first clause is under four characters gets a "." in front.
    let first: String = t.split(|c| SPLITS.contains(c)).next().unwrap_or("").trim().to_string();
    if !t.starts_with(|c| SPLITS.contains(c)) && first.chars().count() < 4 {
        t = format!(".{t}");
    }
    // text_segmentation_method.punctuation (with the space): pieces made only of these are dropped.
    let only_punct = |s: &str| s.chars().all(|c| "!?…,.- ".contains(c));
    let pieces: Vec<String> = match split {
        Split::None => vec![t.clone()],
        Split::Ideographic => t
            .trim_matches('。')
            .split('。')
            .map(str::to_string)
            .filter(|s| !only_punct(s))
            .collect(),
        Split::Periods => {
            let s = t.trim_matches('.');
            let chars: Vec<char> = s.chars().collect();
            let mut out = Vec::new();
            let mut cur = String::new();
            for (i, &c) in chars.iter().enumerate() {
                let digit = |j: Option<usize>| j.and_then(|j| chars.get(j)).is_some_and(|d| d.is_ascii_digit());
                if c == '.' && !digit(i.checked_sub(1)) && !digit(Some(i + 1)) {
                    out.push(std::mem::take(&mut cur));
                } else {
                    cur.push(c);
                }
            }
            out.push(cur);
            out.into_iter().filter(|s| !only_punct(s)).collect()
        }
    };
    let pieces: Vec<String> = pieces
        .into_iter()
        .flat_map(|p| p.split('\n').map(str::to_string).collect::<Vec<_>>())
        .filter(|p| !p.is_empty() && p != " ")
        .collect();
    // merge_short_text_in_array(texts, 5)
    let merged = if pieces.len() < 2 {
        pieces
    } else {
        let mut out: Vec<String> = Vec::new();
        let mut cur = String::new();
        for p in pieces {
            cur.push_str(&p);
            if cur.chars().count() >= 5 {
                out.push(std::mem::take(&mut cur));
            }
        }
        if !cur.is_empty() {
            match out.last_mut() {
                Some(last) => last.push_str(&cur),
                None => out.push(cur),
            }
        }
        out
    };
    merged
        .into_iter()
        .filter(|p| !p.trim().is_empty() && p.chars().any(|c| c.is_alphanumeric() || c == '_'))
        .map(|p| {
            if p.ends_with(|c| SPLITS.contains(c)) {
                p
            } else {
                format!("{p}.")
            }
        })
        .flat_map(split_big)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragments_as_upstream() {
        let line = "Hello there, Trailblazer. Shall we take a little walk?";
        assert_eq!(fragments(line, Split::Ideographic), vec![line]);
        assert_eq!(
            fragments(line, Split::Periods),
            vec!["Hello there, Trailblazer.", " Shall we take a little walk?"]
        );
        assert_eq!(fragments("Hi. Yes", Split::None), vec![".Hi. Yes."]);
        // A short last piece joins the one before, losing the stop between them (merge_short_text_in_array).
        assert_eq!(
            fragments("It costs 2.5 gold. Ok", Split::Periods),
            vec!["It costs 2.5 gold Ok."]
        );
        assert_eq!(
            fragments("It costs 2.5 gold. Buy it", Split::Periods),
            vec!["It costs 2.5 gold.", " Buy it."]
        );
        assert_eq!(fragments("Wait!!! Now...", Split::None), vec!["Wait! Now."]);
        assert!(fragments("...", Split::Periods).is_empty());
    }

    #[test]
    fn a_very_long_line_comes_apart_at_its_punctuation() {
        let line = "we need wood, ".repeat(80); // 1,120 characters without a full stop
        let made = fragments(&line, Split::Periods);
        assert_eq!(made.len(), 3, "{made:?}");
        assert!(made.iter().all(|p| p.chars().count() <= LONGEST));
        assert_eq!(made.concat().trim_end_matches('.').trim_end(), line.trim_end());
        // Nothing to cut at: one piece, as upstream leaves it.
        assert_eq!(fragments(&"a".repeat(600), Split::Periods).len(), 1);
    }

    #[test]
    fn a_line_of_another_script_has_no_sound() {
        let has_sound = |symbols: &[&str]| {
            Phones {
                norm: String::new(),
                symbols: symbols.iter().map(|s| s.to_string()).collect(),
                ids: Vec::new(),
            }
            .has_sound()
        };
        assert!(has_sound(&[".", "HH", "AY1", "."]) && has_sound(&["UNK"]));
        assert!(!has_sound(&[".", "-", "?"]) && !has_sound(&[]));
    }
}

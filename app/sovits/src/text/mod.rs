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
    /// For listening comparisons only. Keep cut4's period when two short pieces become one.
    KeepStops,
}

impl std::str::FromStr for Split {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, String> {
        match s {
            "cut0" | "none" => Ok(Split::None),
            "cut3" => Ok(Split::Ideographic),
            "cut4" | "periods" => Ok(Split::Periods),
            "keep-stops" => Ok(Split::KeepStops),
            other => Err(format!("unknown split {other:?} (cut0, cut3, cut4, keep-stops)")),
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

/// The flag records an actual period at the end of the piece. Neither side of a
/// digit is a cut point in cut4, including a full stop immediately after a number.
fn periods(t: &str) -> Vec<(&str, bool)> {
    let text = t.trim_matches('.');
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    for (i, _) in text.match_indices('.') {
        if i > 0 && bytes[i - 1].is_ascii_digit() || bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
            continue;
        }
        out.push((&text[start..i], true));
        start = i + 1;
    }
    out.push((&text[start..], false));
    out
}

/// Apply the upstream five-character rule before restoring any marks. A short
/// final piece belongs to the previous group. A newline is never a period.
fn merge_short(parts: &[(&str, bool)], keep: bool) -> Vec<String> {
    let mut groups = Vec::new();
    let mut n = 0;
    for (i, (words, _)) in parts.iter().enumerate() {
        n += words.chars().count();
        if n >= 5 {
            groups.push(i + 1);
            n = 0;
        }
    }
    if let Some(last) = groups.last_mut() {
        *last = parts.len();
    } else if !parts.is_empty() {
        groups.push(parts.len());
    }
    let mut start = 0;
    groups
        .into_iter()
        .map(|end| {
            let mut joined = String::new();
            let mut stop = false;
            for &(words, period) in &parts[start..end] {
                if keep && stop {
                    // The normaliser can drop a tab or a space before a dot. Give the
                    // tokenizer a single ordinary space, so it never sees a domain here.
                    joined.truncate(joined.trim_end().len());
                    joined.push_str(". ");
                    joined.push_str(words.trim_start());
                } else {
                    joined.push_str(words);
                }
                stop = period;
            }
            // Inserting a stop must not make split_big cut a different phrase, especially
            // in a decimal. Reserve the final stop that fragments may still add.
            if keep && joined.len() >= LONGEST {
                let needs_stop = !joined.ends_with(|c| SPLITS.contains(c));
                if joined.chars().count() + usize::from(needs_stop) > LONGEST {
                    joined.clear();
                    for &(words, _) in &parts[start..end] {
                        joined.push_str(words);
                    }
                }
            }
            start = end;
            joined
        })
        .collect()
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
    let pieces = match split {
        Split::None => vec![(t.as_str(), false)],
        Split::Ideographic => t.trim_matches('。').split('。').map(|p| (p, false)).collect(),
        Split::Periods | Split::KeepStops => periods(&t),
    };
    let mut parts = Vec::new();
    for (piece, period) in pieces {
        if split != Split::None && only_punct(piece) {
            continue;
        }
        for line in piece.split_inclusive('\n') {
            let words = line.strip_suffix('\n').unwrap_or(line);
            if !words.is_empty() && words != " " {
                parts.push((words, period && !line.ends_with('\n')));
            }
        }
    }
    let merged = merge_short(&parts, split == Split::KeepStops);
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
    fn a_short_join_can_keep_the_period_without_adding_a_decoder_call() {
        let trial: Split = "keep-stops".parse().unwrap();
        assert_eq!("cut4".parse::<Split>().unwrap(), Split::Periods);
        for (line, expected) in [
            ("Wait... the door is open.", "Wait. the door is open."),
            ("Go. I can hold them.", "Go. I can hold them."),
            ("Go.Now", "Go. Now."),
            ("It costs 2.5 gold. Ok", "It costs 2.5 gold. Ok."),
            ("A.B.C.", "A. B. C."),
            ("Go\nNext", "GoNext."),
        ] {
            assert_eq!(fragments(line, trial), [expected]);
            assert_eq!(fragments(line, Split::Periods).len(), 1);
        }
        // Count the four letters before the stop. Counting the trial's mark would move this cut.
        assert_eq!(
            fragments("Wait. One more. We ride.", trial),
            ["Wait. One more.", " We ride."]
        );
        assert_eq!(fragments("First one. No. Go.", trial), ["First one.", " No. Go."]);
    }

    #[test]
    fn a_listening_trial_leaves_ordinary_cuts_decimals_and_newlines_alone() {
        for line in [
            "",
            "...",
            "One.",
            "Wait!",
            "I have 2.5 seconds.",
            "Patch 11.0.5 is live.",
            "Take 2. Then 3.",
            "5.1.2",
            "Buy it. Take it.",
            "éë.1 gold.",
            "Hi\nNext",
            "Wait\n\nHere.",
        ] {
            assert_eq!(
                fragments(line, Split::KeepStops),
                fragments(line, Split::Periods),
                "{line:?}"
            );
        }
    }

    #[test]
    fn a_restored_stop_reaches_the_tokenizer_as_punctuation() {
        for line in ["Go.now", "Go.\tnow", "Go.\u{a0}now", "Go.\r\nnow", "Go . now"] {
            let pieces = fragments(line, Split::KeepStops);
            assert_eq!(pieces, ["Go. now."], "{line:?}");
            let norm = normalize::text_normalize(&pieces[0]);
            assert_eq!(g2p::tokenize(&norm), ["Go", ".", "now", "."], "{line:?}");
        }
    }

    #[test]
    fn preserving_a_stop_never_adds_a_long_line_cut_inside_a_number() {
        for text in [
            format!("Go. {}we 2.5 gold.", "sell ".repeat(99)),
            format!("{}up. Ok.", "listen ".repeat(72)),
            format!("{}up. Ok?", "listen ".repeat(73)),
        ] {
            let ordinary = fragments(&text, Split::Periods);
            let trial = fragments(&text, Split::KeepStops);
            assert_eq!(trial, ordinary);
        }
        let fits = format!("Go. {}a 2.5 gold.", "sell ".repeat(99));
        assert_eq!(fits.chars().count(), LONGEST);
        assert_eq!(fragments(&fits, Split::KeepStops), [fits]);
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

//! Upstream GPT-SoVITS's English grapheme-to-phoneme step (`text/english.py: en_G2p`), with no GPL code:
//! CMUdict (BSD-2-Clause) with upstream's additions, a names dictionary, `g2p_en`'s homographs and its small
//! GRU for unknown words (Apache-2.0), and `wordsegment` to split compounds first.
//!
//! One difference from upstream: it picks a homograph's reading by NLTK's part-of-speech tagger, whose model
//! is not shipped here; [`homograph_reading`] reads the words around it instead (about 370 words, nearly all
//! verb-or-noun pairs such as "record", "use", "close"). `tests/packages.rs` scores both on 151 lines.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use super::segment::Segmenter;
use crate::{Error, Result};

/// `g2p_en`'s GRU encoder-decoder (checkpoint20): 29 graphemes in, 74 phoneme classes out, 256 units.
pub struct Gru {
    enc_emb: Vec<f32>,
    enc: Cell,
    dec_emb: Vec<f32>,
    dec: Cell,
    fc_w: Vec<f32>,
    fc_b: Vec<f32>,
}

struct Cell {
    w_ih: Vec<f32>,
    w_hh: Vec<f32>,
    b_ih: Vec<f32>,
    b_hh: Vec<f32>,
}

const EMB: usize = 256;
const HID: usize = 256;
const GRAPHEMES: usize = 29;
const PHONEME_CLASSES: usize = 74;
/// `g2p_en`'s phoneme classes after "<pad>", "<unk>", "<s>", "</s>".
const PHONEMES: [&str; 70] = [
    "AA0", "AA1", "AA2", "AE0", "AE1", "AE2", "AH0", "AH1", "AH2", "AO0", "AO1", "AO2", "AW0", "AW1", "AW2", "AY0",
    "AY1", "AY2", "B", "CH", "D", "DH", "EH0", "EH1", "EH2", "ER0", "ER1", "ER2", "EY0", "EY1", "EY2", "F", "G", "HH",
    "IH0", "IH1", "IH2", "IY0", "IY1", "IY2", "JH", "K", "L", "M", "N", "NG", "OW0", "OW1", "OW2", "OY0", "OY1", "OY2",
    "P", "R", "S", "SH", "T", "TH", "UH0", "UH1", "UH2", "UW", "UW0", "UW1", "UW2", "V", "W", "Y", "Z", "ZH",
];

/// All three matrices have 256 columns, checked when loading the GRU. Work on eight independent
/// rows at once, keeping each dot product in input order so rounding cannot change the next phoneme.
fn matvec(w: &[f32], x: &[f32], bias: &[f32], out: &mut [f32]) {
    const _: () = assert!(EMB == HID);
    let (groups, last_rows) = w.as_chunks::<HID>().0.as_chunks::<8>();
    let (outputs, tail) = out.as_chunks_mut::<8>();
    for ([a, b, c, d, e, f, g, h], result) in groups.iter().zip(outputs) {
        let mut sums = [-0.0; 8];
        for (i, &v) in x.iter().enumerate() {
            sums[0] += a[i] * v;
            sums[1] += b[i] * v;
            sums[2] += c[i] * v;
            sums[3] += d[i] * v;
            sums[4] += e[i] * v;
            sums[5] += f[i] * v;
            sums[6] += g[i] * v;
            sums[7] += h[i] * v;
        }
        *result = sums;
    }
    // The 74 phoneme classes leave two rows.
    for (row, result) in last_rows.iter().zip(tail) {
        *result = row.iter().zip(x).map(|(a, b)| a * b).sum();
    }
    for (o, &b) in out.iter_mut().zip(bias) {
        *o += b;
    }
}

impl Cell {
    /// PyTorch's GRU cell, as `g2p_en.grucell`.
    fn step(&self, x: &[f32], h: &mut [f32]) {
        let mut ih = [0f32; 3 * HID];
        let mut hh = [0f32; 3 * HID];
        matvec(&self.w_ih, x, &self.b_ih, &mut ih);
        matvec(&self.w_hh, h, &self.b_hh, &mut hh);
        for i in 0..HID {
            let r = 1.0 / (1.0 + (-(ih[i] + hh[i])).exp());
            let z = 1.0 / (1.0 + (-(ih[HID + i] + hh[HID + i])).exp());
            let n = (ih[2 * HID + i] + r * hh[2 * HID + i]).tanh();
            h[i] = (1.0 - z) * n + z * h[i];
        }
    }
}

impl Gru {
    /// From the export tool's `en_g2p.bin`: the twelve arrays of checkpoint20.npz in a fixed order, each as
    /// a u32 element count and that many little-endian f32.
    pub fn parse(data: &[u8]) -> Result<Self> {
        let sizes = [
            GRAPHEMES * EMB,
            3 * HID * EMB,
            3 * HID * HID,
            3 * HID,
            3 * HID,
            PHONEME_CLASSES * EMB,
            3 * HID * EMB,
            3 * HID * HID,
            3 * HID,
            3 * HID,
            PHONEME_CLASSES * HID,
            PHONEME_CLASSES,
        ];
        let mut arrays = Vec::with_capacity(12);
        let mut at = 0usize;
        let bad = || Error::Format("en_g2p.bin is not the g2p_en GRU".into());
        for want in sizes {
            let n = data.get(at..at + 4).ok_or_else(bad)?;
            let n = u32::from_le_bytes(n.try_into().map_err(|_| bad())?) as usize;
            if n != want {
                return Err(bad());
            }
            at += 4;
            let bytes = data.get(at..at + 4 * n).ok_or_else(bad)?;
            arrays.push(
                bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| f32::from_le_bytes(*c))
                    .collect::<Vec<_>>(),
            );
            at += 4 * n;
        }
        let mut it = arrays.into_iter();
        let mut next = || it.next().unwrap_or_default();
        Ok(Gru {
            enc_emb: next(),
            enc: Cell {
                w_ih: next(),
                w_hh: next(),
                b_ih: next(),
                b_hh: next(),
            },
            dec_emb: next(),
            dec: Cell {
                w_ih: next(),
                w_hh: next(),
                b_ih: next(),
                b_hh: next(),
            },
            fc_w: next(),
            fc_b: next(),
        })
    }

    /// `G2p.predict`: greedy decoding, at most 20 phonemes.
    pub fn predict(&self, word: &str) -> Vec<String> {
        let mut h = vec![0f32; HID];
        let ids = word
            .chars()
            .map(|c| {
                if c.is_ascii_lowercase() {
                    3 + (c as usize - 'a' as usize)
                } else {
                    1
                }
            })
            .chain(std::iter::once(2));
        for g in ids {
            self.enc.step(&self.enc_emb[g * EMB..(g + 1) * EMB], &mut h);
        }
        let mut prev = 2usize; // <s>
        let mut out = Vec::new();
        let mut logits = [0f32; PHONEME_CLASSES];
        for _ in 0..20 {
            self.dec.step(&self.dec_emb[prev * EMB..(prev + 1) * EMB], &mut h);
            matvec(&self.fc_w, &h, &self.fc_b, &mut logits);
            let mut best = 0;
            for (i, &v) in logits.iter().enumerate() {
                if v > logits[best] {
                    best = i;
                }
            }
            if best == 3 {
                break;
            }
            out.push(match best {
                0 => "<pad>".to_string(),
                1 => "<unk>".to_string(),
                2 => "<s>".to_string(),
                i => PHONEMES[i - 4].to_string(),
            });
            prev = best;
        }
        out
    }
}

pub struct Homograph {
    pron1: Vec<String>,
    pron2: Vec<String>,
    pos1: String,
}

/// Everything the English G2P reads from the model folder.
pub struct EnglishG2p {
    cmu: HashMap<String, Vec<String>>,
    names: HashMap<String, Vec<String>>,
    homographs: HashMap<String, Homograph>,
    gru: Gru,
    segmenter: Segmenter,
}

fn parse_dict(text: &str) -> HashMap<String, Vec<String>> {
    text.lines()
        .filter_map(|l| {
            let (w, p) = l.split_once('\t')?;
            Some((
                w.to_string(),
                p.split(' ').filter(|s| !s.is_empty()).map(str::to_string).collect(),
            ))
        })
        .collect()
}

fn parse_homographs(text: &str) -> HashMap<String, Homograph> {
    let split = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let mut f = l.trim().split('|');
            let (w, a, b, p) = (f.next()?, f.next()?, f.next()?, f.next()?);
            Some((
                w.to_lowercase(),
                Homograph {
                    pron1: split(a),
                    pron2: split(b),
                    pos1: p.to_string(),
                },
            ))
        })
        .collect()
}

/// The tokens of nltk's `TweetTokenizer` for a normalised line (letters, spaces and `'.,?!-` only): words
/// with inner apostrophes or hyphens, runs of word characters, "..." with optional spaces, single others; and what
/// looks like a web address, whole. That is not only "wowhead.com": the normaliser makes patch "11.0.5" into "eleven
/// point zero.five", and a stop between two words is a pause unless the pair is one token.
pub fn tokenize(text: &str) -> Vec<String> {
    // HANG_RE: a non-alphanumeric character repeated four or more times becomes three.
    let chars: Vec<char> = {
        let src: Vec<char> = text.chars().collect();
        let mut out = Vec::with_capacity(src.len());
        let mut i = 0;
        while i < src.len() {
            let c = src[i];
            let mut j = i;
            while j < src.len() && src[j] == c {
                j += 1;
            }
            let run = j - i;
            let keep = if !c.is_ascii_alphanumeric() && run >= 4 { 3 } else { run };
            out.extend(std::iter::repeat_n(c, keep));
            i = j;
        }
        out
    };
    /// nltk's naked domain, from the start of a token.
    static DOMAIN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?i)[a-z0-9]+(?:[.\-][a-z0-9]+)*\.[a-z]{2,13}\b").expect("a fixed pattern"));
    let is_letter = |c: char| c.is_alphabetic();
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_alphanumeric() {
            let in_domain = |c: &&char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
            let run: String = chars[i..].iter().take_while(in_domain).collect();
            if let Some(m) = DOMAIN.find(&run) {
                tokens.push(m.as_str().to_string());
                i += m.len();
                continue;
            }
        }
        if is_letter(c) {
            let mut j = i + 1;
            while j < chars.len() && (is_letter(chars[j]) || matches!(chars[j], '\'' | '-' | '_')) {
                j += 1;
            }
            let last = (i..j).rev().find(|&k| is_letter(chars[k])).unwrap_or(i);
            if last > i {
                tokens.push(chars[i..=last].iter().collect());
                i = last + 1;
                continue;
            }
        }
        if is_word(c) {
            let mut j = i + 1;
            while j < chars.len() && is_word(chars[j]) {
                j += 1;
            }
            tokens.push(chars[i..j].iter().collect());
            i = j;
            continue;
        }
        if c == '.' {
            // \.(?:\s*\.){1,}
            let mut j = i + 1;
            let mut end = i + 1;
            loop {
                let mut k = j;
                while k < chars.len() && chars[k].is_whitespace() {
                    k += 1;
                }
                if k < chars.len() && chars[k] == '.' {
                    end = k + 1;
                    j = k + 1;
                } else {
                    break;
                }
            }
            tokens.push(chars[i..end].iter().collect());
            i = end;
            continue;
        }
        tokens.push(c.to_string());
        i += 1;
    }
    tokens
}

/// Words a verb follows.
#[rustfmt::skip]
const VERB_CUES: &[&str] = &[
    "to", "will", "would", "shall", "should", "can", "could", "may", "might", "must", "do", "does", "did", "dont",
    "don't", "doesn't", "didn't", "won't", "wouldn't", "can't", "cannot", "couldn't", "shouldn't", "i", "you", "we",
    "they", "he", "she", "who", "please", "let's", "lets", "not", "never", "always", "often", "also", "just", "i'll", "you'll", "we'll",
    "they'll", "i'd", "you'd", "we'd", "they'd",
];
/// Words a noun follows.
#[rustfmt::skip]
const NOUN_CUES: &[&str] = &[
    "the", "a", "an", "my", "your", "his", "her", "our", "their", "its", "this", "that", "these", "those", "some",
    "any", "no", "every", "each", "of", "in", "on", "at", "for", "with", "from", "by", "very", "so", "too", "more",
    "most", "quite",
];
/// Forms of "be", and what else a participle or an adjective follows.
#[rustfmt::skip]
const STATE_CUES: &[&str] = &[
    "am", "is", "are", "was", "were", "be", "been", "being", "i'm", "you're", "he's", "she's", "it's", "we're",
    "they're", "that's", "get", "gets", "got", "feel", "feels", "seem", "seems", "look", "looks",
];
#[rustfmt::skip]
const HAVE: &[&str] = &["have", "has", "had", "haven't", "hasn't", "hadn't", "having", "i've", "you've", "we've", "they've"];
/// The verbs that come before their subject in a question, and "let".
#[rustfmt::skip]
const ASKING: &[&str] = &["do", "does", "did", "don't", "doesn't", "didn't", "can", "could", "will", "would", "should", "let"];
const SUBJECTS: &[&str] = &["he", "she", "it", "this", "that", "me", "us", "him", "her", "them"];
/// What a command at the start of a line does something to.
#[rustfmt::skip]
const OBJECTS: &[&str] = &[
    "the", "a", "an", "my", "your", "his", "her", "our", "their", "its", "this", "that", "these", "those", "all", "it",
    "me", "us", "him", "them", "yourself", "to",
];
/// Of those, the ones that also follow a verb inside a line ("Everyone use your potions"). The others follow nouns and
/// adjectives as easily: "close to the wall", "a project that failed".
#[rustfmt::skip]
const PLAIN_OBJECTS: &[&str] = &[
    "the", "a", "an", "my", "your", "his", "her", "our", "their", "its", "this", "these", "those", "it", "me", "you",
    "us", "him", "them", "yourself",
];
/// The homographs that start a line as a command whatever comes next ("Invite Thrall").
const COMMANDS: &[&str] = &[
    "use", "read", "invite", "excuse", "refuse", "permit", "increase", "decrease", "escort",
];

/// Which reading of the homograph `words[at]` (lower case): `true` for the first of its entry, whose part of
/// speech is `pos1`. GPT-SoVITS gives the first when nltk's tag of the word starts with `pos1`; this looks at
/// the two words before it and the one after instead.
pub fn homograph_reading(pos1: &str, words: &[impl AsRef<str>], at: usize) -> bool {
    let word = |i: Option<usize>| i.and_then(|i| words.get(i)).map_or("", AsRef::as_ref);
    let (this, next) = (word(Some(at)), word(Some(at + 1)));
    let (prev, before) = (word(at.checked_sub(1)), word(at.checked_sub(2)));
    let at_start = matches!(prev, "" | "." | "?" | "!" | "," | ";" | ":" | "then" | "now");
    let at_end = !next.chars().any(char::is_alphabetic);
    let is = |cues: &[&str], w: &str| cues.contains(&w);
    let verb = if at_start {
        is(OBJECTS, next) || is(COMMANDS, this)
    } else {
        // "It's not perfect", "Is she close": what follows "be not" or a question's subject is no verb.
        let described = is(STATE_CUES, before) && matches!(prev, "not" | "i" | "you" | "we" | "they" | "he" | "she");
        let has_object = is(PLAIN_OBJECTS, next) && !is(NOUN_CUES, prev) && !is(STATE_CUES, prev);
        is(VERB_CUES, prev) && !described || is(ASKING, before) && is(SUBJECTS, prev) || has_object
    };
    let noun = is(NOUN_CUES, prev);
    match (this, pos1) {
        // "Have you read", "I've never read": the participle, "red". So is "she read", which would be "reads" today.
        ("read", _) => {
            let past = matches!(prev, "he" | "she" | "who") && !is(ASKING, before);
            verb && !past && !is(HAVE, prev) && !is(HAVE, before)
        }
        // The adjective sounds like the verb: only "an upset" is the other.
        ("upset", _) => !matches!(prev, "a" | "an" | "the" | "big" | "major"),
        // Nearly always the comparative of "close"; "a good closer" is the other.
        ("closer", _) => noun && at_end,
        // The noun, unless someone is content.
        ("content", _) => !(is(STATE_CUES, prev) || is(STATE_CUES, before) && !noun),
        // "I used it", but "I used to" and "I'm used to".
        ("used", _) => next != "to",
        // Its entry has the readings the wrong way round for the verb: "learn-ed" is only the adjective.
        ("learned", _) => false,
        // "complex": nltk's tags for adjectives start with "JJ", which is what GPT-SoVITS's own entry asks for.
        (_, "JJ") => !(noun && (at_end || is(STATE_CUES, next))),
        (_, p) => p.starts_with('V') && verb,
    }
}

impl EnglishG2p {
    pub fn new(dict: &str, names: &str, homographs: &str, gru: Gru, segmenter: Segmenter) -> Self {
        let mut cmu = parse_dict(dict);
        // en_G2p.__init__: these read better spelt out.
        for w in ["ae", "ai", "ar", "ios", "hud", "os"] {
            cmu.remove(w);
        }
        let mut homographs = parse_homographs(homographs);
        let p = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
        homographs.insert(
            "read".into(),
            Homograph {
                pron1: p("R IY1 D"),
                pron2: p("R EH1 D"),
                pos1: "VBP".into(),
            },
        );
        homographs.insert(
            "complex".into(),
            Homograph {
                pron1: p("K AH0 M P L EH1 K S"),
                pron2: p("K AA1 M P L EH0 K S"),
                pos1: "JJ".into(),
            },
        );
        EnglishG2p {
            cmu,
            names: parse_dict(names),
            homographs,
            gru,
            segmenter,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.cmu.is_empty()
    }

    fn letter(&self, w: &str) -> Vec<String> {
        self.cmu.get(w).cloned().unwrap_or_else(|| self.gru.predict(w))
    }

    /// `en_G2p.qryword`.
    fn qryword(&self, o_word: &str) -> Vec<String> {
        let word = o_word.to_lowercase();
        if word.chars().count() > 1
            && let Some(p) = self.cmu.get(&word)
        {
            return p.clone();
        }
        let is_title = {
            let mut cased = false;
            let mut ok = true;
            let mut prev_cased = false;
            for c in o_word.chars() {
                if c.is_uppercase() {
                    ok &= !prev_cased;
                    prev_cased = true;
                    cased = true;
                } else if c.is_lowercase() {
                    ok &= prev_cased;
                    prev_cased = true;
                    cased = true;
                } else {
                    prev_cased = false;
                }
            }
            cased && ok
        };
        if is_title && let Some(p) = self.names.get(&word) {
            return p.clone();
        }
        if word.chars().count() <= 3 {
            let mut phones = Vec::new();
            for c in word.chars() {
                if c == 'a' {
                    phones.push("EY1".to_string());
                } else if !c.is_alphabetic() {
                    phones.push(c.to_string());
                } else {
                    phones.extend(self.letter(&c.to_string()));
                }
            }
            return phones;
        }
        if let Some(stem) = word.strip_suffix("'s")
            && !stem.is_empty()
            && stem.chars().all(|c| c.is_ascii_lowercase())
        {
            let mut phones = self.qryword(stem);
            match phones.last().map(String::as_str) {
                Some("P" | "T" | "K" | "F" | "TH" | "HH") => phones.push("S".into()),
                Some("S" | "Z" | "SH" | "ZH" | "CH" | "JH") => phones.extend(["AH0".into(), "Z".into()]),
                _ => phones.push("Z".into()),
            }
            return phones;
        }
        let comps = self.segmenter.segment(&word);
        if comps.len() <= 1 {
            return self.gru.predict(&word);
        }
        comps.iter().flat_map(|c| self.qryword(c)).collect()
    }

    /// `english.g2p` on a normalised line: ARPAbet phonemes and punctuation, before the symbol filter.
    pub fn phonemes(&self, text: &str) -> Vec<String> {
        let tokens = tokenize(text);
        let lower: Vec<String> = tokens.iter().map(|t| t.to_lowercase()).collect();
        let mut prons: Vec<String> = Vec::new();
        for (i, o_word) in tokens.iter().enumerate() {
            let word = &lower[i];
            let pron = if !word.chars().any(|c| c.is_ascii_lowercase()) {
                vec![word.clone()]
            } else if word.chars().count() == 1 {
                if o_word == "A" {
                    vec!["EY1".to_string()]
                } else {
                    self.letter(word)
                }
            } else if let Some(h) = self.homographs.get(word) {
                if homograph_reading(&h.pos1, &lower, i) {
                    h.pron1.clone()
                } else {
                    h.pron2.clone()
                }
            } else {
                self.qryword(o_word)
            };
            prons.extend(pron);
            prons.push(" ".into());
        }
        prons.pop();
        prons
            .into_iter()
            .filter(|p| !matches!(p.as_str(), " " | "<pad>" | "UW" | "</s>" | "<s>"))
            .map(|p| if p == "<unk>" { "UNK".to_string() } else { p })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_and_output_scores_match_scalar_products_bit_for_bit() {
        let values = |n: usize| {
            (0..n)
                .map(|i| ((i * 37 % 101) as f32 - 50.0) / 53.0)
                .collect::<Vec<_>>()
        };
        let x = values(HID);
        for rows in [3 * HID, PHONEME_CLASSES] {
            let weights = values(rows * HID);
            let bias = values(rows);
            let mut actual = vec![f32::NAN; rows];
            matvec(&weights, &x, &bias, &mut actual);
            for (i, &value) in actual.iter().enumerate() {
                let row = &weights[i * HID..(i + 1) * HID];
                let expected = row.iter().zip(&x).map(|(a, b)| a * b).sum::<f32>() + bias[i];
                assert_eq!(value.to_bits(), expected.to_bits(), "row {i} of {rows}");
            }
        }
    }

    #[test]
    fn tokens_as_tweet_tokenizer() {
        assert_eq!(
            tokenize("Hello there, Trailblazer."),
            vec!["Hello", "there", ",", "Trailblazer", "."]
        );
        assert_eq!(tokenize("don't stop-gap a-"), vec!["don't", "stop-gap", "a", "-"]);
        assert_eq!(tokenize("wait . . . now"), vec!["wait", ". . .", "now"]);
        assert_eq!(tokenize("no!!!!!"), vec!["no", "!", "!", "!"]);
        assert_eq!(tokenize("'tis"), vec!["'", "tis"]);
        assert_eq!(
            tokenize("point zero.five today."),
            vec!["point", "zero.five", "today", "."]
        );
        assert_eq!(
            tokenize("see wowhead.com, a.b"),
            vec!["see", "wowhead.com", ",", "a", ".", "b"]
        );
    }

    #[test]
    fn homographs_read_their_neighbours() {
        let first = |pos1, line: &str, word| {
            let words: Vec<String> = tokenize(line).iter().map(|t| t.to_lowercase()).collect();
            homograph_reading(pos1, &words, words.iter().position(|w| w == word).unwrap())
        };
        assert!(first("V", "I want to record the raid.", "record"));
        assert!(!first("V", "The record is ours.", "record"));
        assert!(first("V", "Does it increase crit?", "increase"));
        assert!(first("VBP", "I read books.", "read"));
        assert!(!first("VBP", "Have you read it?", "read"));
        assert!(first("VBN", "It was used for that.", "used"));
        assert!(!first("VBN", "I used to raid.", "used"));
        assert!(first("V", "Close the portal.", "close"));
        assert!(!first("V", "Close call.", "close"));
        // Commands and statements after a name, a comma or "then".
        for (line, word) in [
            ("Mages, use your cooldowns.", "use"),
            ("Everyone use your potions.", "use"),
            ("Then use the portal.", "use"),
            ("He uses his bow.", "uses"),
            ("The one who uses frost.", "uses"),
            ("Now close the door.", "close"),
            ("Kill the boss and collect the loot.", "collect"),
            ("This trinket increases your damage.", "increases"),
            ("Thrall permits you to enter.", "permits"),
            ("Thrall, invite Jaina.", "invite"),
        ] {
            assert!(first("V", line, word), "{line}");
        }
        for (line, word) in [
            ("It is no use to me.", "use"),
            ("They stand close to the wall.", "close"),
            ("Is she close?", "close"),
            ("He is close.", "close"),
            ("A small increase to crit.", "increase"),
            ("Look at his new record.", "record"),
        ] {
            assert!(!first("V", line, word), "{line}");
        }
        assert!(!first("V", "It's not perfect.", "perfect"));
        assert!(first("JJ", "A complex system.", "complex"));
        assert!(!first("JJ", "Enter the complex.", "complex"));
        assert!(first("N", "New content!", "content"));
        assert!(!first("N", "I am content.", "content"));
    }
}

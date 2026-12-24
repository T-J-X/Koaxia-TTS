//! Turns a WoW chat line into text a voice can say: a port of `normalize` and the lexicon in
//! `server/kafkatts/textnorm.py`. The supervisor cleans each line with it once and gives the same text to
//! whichever voice says it (the model worker, marked clean so it does not clean it again, or Piper), so every
//! model hears the same words. `server/tests/textnorm_vectors.json` holds both ports to the same output.
//!
//! WoW hands chat to text to speech with its markup still in it: colour codes, item and spell links, texture
//! icons, raid target markers. This strips or rewrites those, applies the pronunciation lexicon (`lexicon.txt`:
//! names and chat shorthand) and tidies the punctuation the voice stumbles on. The patterns are
//! textnorm.py's, character for character.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

use fancy_regex::{Captures, Regex};

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a textnorm pattern compiles")
}

const RAID_MARKERS: [(&str, &str); 8] = [
    ("1", "star"),
    ("2", "circle"),
    ("3", "diamond"),
    ("4", "triangle"),
    ("5", "moon"),
    ("6", "square"),
    ("7", "cross"),
    ("8", "skull"),
];
const MARKER_NAMES: [&str; 10] = [
    "star", "circle", "coin", "diamond", "triangle", "moon", "square", "cross", "x", "skull",
];

static LINK: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)\|H[^|]*\|h\[?(.*?)\]?\|h"));
static COLOR: LazyLock<Regex> = LazyLock::new(|| re(r"\|c(?:[0-9a-fA-F]{8}|n[A-Za-z0-9_]+:)"));
static COLOR_END: LazyLock<Regex> = LazyLock::new(|| re(r"\|r"));
static TEXTURE: LazyLock<Regex> = LazyLock::new(|| re(r"\|[TA][^|]*\|[ta]"));
static OTHER_ESCAPE: LazyLock<Regex> = LazyLock::new(|| re(r"\|[Kk][^|]*\|[Kk]|\|n"));
static BRACED: LazyLock<Regex> = LazyLock::new(|| re(r"\{([A-Za-z]+)(\d*)\}"));
static URL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(?:https?://|www\.)\S+"));
static EMOTICON: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?<![\w:;=])(?:[:;=][-o']?[)(DPpOo3/\\|*\]\[]+|xD+|XD+|<3|\^\^|\^_\^|-_-|o_O|O_o|T_T)(?!\w)")
});
static REPEAT_LETTER: LazyLock<Regex> = LazyLock::new(|| re(r"([a-z])\1{2,}|([A-Z])\2{3,}"));
static REPEAT_PUNCT: LazyLock<Regex> = LazyLock::new(|| re(r"([!?.])\1+"));
static MIXED_PUNCT: LazyLock<Regex> = LazyLock::new(|| re(r"[!?]{2,}"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| re(r"\s+"));
static SPEAKER_CODE: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*\{sp:\d+\}\s*"));
static SAYABLE: LazyLock<Regex> = LazyLock::new(|| re(r"[A-Za-z0-9\x{C0}-\x{FFFF}]"));

/// `re.sub`, or None when the pattern runs out of backtracking (fancy-regex's limit; its own `replace_all`
/// would panic, which ends the process).
pub(crate) fn try_sub(re: &Regex, text: &str, with: impl Fn(&Captures) -> String) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for caps in re.captures_iter(text) {
        let caps = caps.ok()?;
        let m = caps.get(0)?;
        out.push_str(&text[last..m.start()]);
        out.push_str(&with(&caps));
        last = m.end();
    }
    out.push_str(&text[last..]);
    Some(out)
}

/// `re.sub`: a pattern that runs out of backtracking leaves the text as it was.
fn sub(re: &Regex, text: &str, with: impl Fn(&Captures) -> String) -> String {
    try_sub(re, text, with).unwrap_or_else(|| text.to_string())
}

/// A fixed replacement, as [`sub`].
fn sub_str(re: &Regex, text: &str, with: &str) -> String {
    sub(re, text, |_| with.to_string())
}

fn group<'t>(c: &Captures<'t>, i: usize) -> &'t str {
    c.get(i).map_or("", |m| m.as_str())
}

fn collapse_spaces(text: &str) -> String {
    sub_str(&SPACES, text, " ")
}

/// Python's `str.strip()`.
fn py_strip(s: &str) -> &str {
    super::guard::py_strip(s)
}

pub fn strip_wow_markup(text: &str) -> String {
    // Anchored at the start: one match at most
    let text = sub_str(&SPEAKER_CODE, text, "");
    let text = sub(&LINK, &text, |c| group(c, 1).to_string());
    let text = sub_str(&TEXTURE, &text, " ");
    let text = sub_str(&COLOR, &text, "");
    let text = sub_str(&COLOR_END, &text, "");
    let text = sub_str(&OTHER_ESCAPE, &text, " ");
    let text = text.replace("||", "|");
    sub(&BRACED, &text, |c| {
        let word = group(c, 1).to_lowercase();
        let number = group(c, 2);
        if (word == "rt" || word == "icon")
            && let Some((_, name)) = RAID_MARKERS.iter().find(|(n, _)| *n == number)
        {
            return format!(" {name} ");
        }
        if MARKER_NAMES.contains(&word.as_str()) && number.is_empty() {
            return format!(" {} ", if word == "x" { "cross" } else { &word });
        }
        " ".to_string()
    })
}

pub fn tidy(text: &str) -> String {
    let text = sub_str(&URL, text, " a link ");
    let text = sub_str(&EMOTICON, &text, " ");
    let text = sub(&REPEAT_LETTER, &text, |c| {
        let letter = c.get(1).or_else(|| c.get(2)).map_or("", |m| m.as_str());
        letter.repeat(2)
    });
    let text = sub(&MIXED_PUNCT, &text, |c| {
        if group(c, 0).contains('?') { "?" } else { "!" }.to_string()
    });
    let text = sub(&REPEAT_PUNCT, &text, |c| {
        let p = group(c, 1);
        if p == "." { "...".to_string() } else { p.to_string() }
    });
    let text = text.replace(['_', '|'], " ");
    py_strip(&collapse_spaces(&text)).to_string()
}

/// Whole-word replacements, case-insensitive, longest phrase first. One rule per line: `<YourName> = how to say it`
/// (`#` starts a comment); the left side may be several words, the right side may be empty to drop the word.
#[derive(Default)]
pub struct Lexicon {
    lookup: Vec<(String, String)>,
    pattern: Option<Regex>,
}

impl Lexicon {
    pub fn parse(text: &str) -> Lexicon {
        let mut rules = Vec::new();
        for raw in py_splitlines(text) {
            let line = py_strip(raw.split('#').next().unwrap_or(""));
            let Some((left, right)) = line.split_once('=') else {
                continue;
            };
            let (left, right) = (py_strip(left), py_strip(right));
            if !left.is_empty() {
                rules.push((left.to_string(), right.to_string()));
            }
        }
        Lexicon::from_rules(rules)
    }

    fn from_rules(rules: Vec<(String, String)>) -> Lexicon {
        // A dict: a later rule for the same words replaces the earlier one, in the earlier one's place.
        let mut lookup: Vec<(String, String)> = Vec::new();
        for (left, right) in rules {
            let key = collapse_spaces(&left.to_lowercase());
            match lookup.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = right,
                None => lookup.push((key, right)),
            }
        }
        if lookup.is_empty() {
            return Lexicon::default();
        }
        let mut keys: Vec<&str> = lookup.iter().map(|(k, _)| k.as_str()).collect();
        keys.sort_by_key(|k| std::cmp::Reverse(k.chars().count()));
        let alternatives: Vec<String> = keys
            .iter()
            .map(|k| k.split(' ').map(fancy_regex::escape).collect::<Vec<_>>().join(r"\s+"))
            .collect();
        let pattern = Regex::new(&format!(r"(?i)(?<![\w'])(?:{})(?![\w])", alternatives.join("|"))).ok();
        Lexicon { lookup, pattern }
    }

    pub fn apply(&self, text: &str) -> String {
        let Some(pattern) = &self.pattern else {
            return text.to_string();
        };
        sub(pattern, text, |c| {
            let found = group(c, 0);
            let key = collapse_spaces(&found.to_lowercase());
            self.lookup
                .iter()
                .find(|(k, _)| *k == key)
                .map_or_else(|| found.to_string(), |(_, v)| v.clone())
        })
    }
}

/// Python's `str.splitlines()` line breaks.
fn py_splitlines(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| {
        matches!(
            c,
            '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
    })
}

/// A lexicon read from a file and read again whenever the file changes.
pub struct LexiconFile {
    path: Option<PathBuf>,
    cache: Mutex<(Option<SystemTime>, Arc<Lexicon>)>,
    /// Told when the file is not UTF-8 (the Python one logs a warning).
    on_ansi: Box<dyn Fn(&Path) + Send + Sync>,
}

impl LexiconFile {
    pub fn new(path: Option<PathBuf>, on_ansi: Box<dyn Fn(&Path) + Send + Sync>) -> LexiconFile {
        LexiconFile {
            path,
            cache: Mutex::new((None, Arc::new(Lexicon::default()))),
            on_ansi,
        }
    }

    pub fn get(&self) -> Arc<Lexicon> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let Some(path) = &self.path else {
            return cache.1.clone();
        };
        let Ok(mtime) = std::fs::metadata(path).and_then(|m| m.modified()) else {
            return cache.1.clone();
        };
        if cache.0 != Some(mtime) {
            // Locked while an editor saves it: read it on the next line.
            let Ok(raw) = std::fs::read(path) else {
                return cache.1.clone();
            };
            let text = decode_lexicon(&raw).unwrap_or_else(|| {
                (self.on_ansi)(path);
                decode_cp1252(&raw)
            });
            *cache = (Some(mtime), Arc::new(Lexicon::parse(&text)));
        }
        cache.1.clone()
    }
}

/// UTF-16 with a byte-order mark (Notepad's "Unicode"), else UTF-8 (a BOM dropped); None when neither.
fn decode_lexicon(raw: &[u8]) -> Option<String> {
    let utf16 = |bytes: &[u8], be: bool| -> Option<String> {
        if !bytes.len().is_multiple_of(2) {
            return None;
        }
        let (pairs, _) = bytes.as_chunks::<2>();
        let units = pairs.iter().map(|&p| {
            if be {
                u16::from_be_bytes(p)
            } else {
                u16::from_le_bytes(p)
            }
        });
        char::decode_utf16(units).collect::<Result<String, _>>().ok()
    };
    match raw {
        [0xff, 0xfe, rest @ ..] => utf16(rest, false),
        [0xfe, 0xff, rest @ ..] => utf16(rest, true),
        _ => {
            let body = raw.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(raw);
            String::from_utf8(body.to_vec()).ok()
        }
    }
}

/// Windows-1252 (Notepad's "ANSI"), with Python's `errors="replace"` for the five bytes it leaves undefined.
fn decode_cp1252(raw: &[u8]) -> String {
    const HIGH: [u32; 32] = [
        0x20ac, 0xfffd, 0x201a, 0x0192, 0x201e, 0x2026, 0x2020, 0x2021, 0x02c6, 0x2030, 0x0160, 0x2039, 0x0152, 0xfffd,
        0x017d, 0xfffd, 0xfffd, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014, 0x02dc, 0x2122, 0x0161, 0x203a,
        0x0153, 0xfffd, 0x017e, 0x0178,
    ];
    raw.iter()
        .map(|&b| match b {
            0x80..=0x9f => char::from_u32(HIGH[(b - 0x80) as usize]).unwrap_or('\u{fffd}'),
            _ => b as char,
        })
        .collect()
}

/// `normalize(text, lexicon)` with textnorm.py's 600 characters at most.
pub fn normalize(text: &str, lexicon: Option<&Lexicon>) -> String {
    normalize_max(text, lexicon, 600)
}

pub fn normalize_max(text: &str, lexicon: Option<&Lexicon>, max_chars: usize) -> String {
    let mut text = tidy(&strip_wow_markup(text));
    if let Some(lexicon) = lexicon {
        text = py_strip(&collapse_spaces(&lexicon.apply(&text))).to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > max_chars {
        // text.rfind(" ", 0, max_chars), in characters
        let cut = chars[..max_chars].iter().rposition(|&c| c == ' ');
        let end = match cut {
            Some(c) if c > max_chars / 2 => c,
            _ => max_chars,
        };
        text = chars[..end].iter().collect();
    }
    // Nothing sayable left (only punctuation): stay silent rather than make a noise.
    if SAYABLE.is_match(&text).unwrap_or(false) {
        text
    } else {
        String::new()
    }
}

// ---- the rules a voice of its own reads best with (`text_rules` in engine.json) ------------------------------------

static INITIALS: LazyLock<Regex> = LazyLock::new(|| re(r"(?<![\w'])([A-Z]{2,6})(?![\w'])"));
static ROMAN: LazyLock<Regex> = LazyLock::new(|| re(r"^M{0,3}(?:CM|CD|D?C{0,3})(?:XC|XL|L?X{0,3})(?:IX|IV|V?I{0,3})$"));
static ELLIPSIS: LazyLock<Regex> = LazyLock::new(|| re(r"\.{2,}|\x{2026}"));
static SHOUTED: LazyLock<Regex> = LazyLock::new(|| re(r"[!?]+"));
static TO_COMMA: LazyLock<Regex> = LazyLock::new(|| re(r"(?<!\d)[:;](?!\d)|;|\s*[\x{2013}\x{2014}]\s*|\s+-{1,2}\s+"));
static DROPPED: LazyLock<Regex> = LazyLock::new(|| re(r#"["\x{201c}\x{201d}()\[\]{}*]"#));
static STACKED: LazyLock<Regex> = LazyLock::new(|| re(r"\s*([,.])(?:\s*[,.])+"));
static SPACE_BEFORE: LazyLock<Regex> = LazyLock::new(|| re(r"\s+([,.])"));
static NO_SPACE_AFTER: LazyLock<Regex> = LazyLock::new(|| re(r"([,.])(?=[^\s\d,.])"));
static SENTENCE_END: LazyLock<Regex> = LazyLock::new(|| re(r"(?<=[.!?])\s+(?=\S)"));

/// "LGD" becomes "L G D,": a word of 2 to 6 capitals is spelled, with a comma after it unless a mark follows. Not a
/// Roman numeral, and not before an apostrophe (`spell_initials`).
pub fn spell_initials(text: &str) -> String {
    sub(&INITIALS, text, |c| {
        let word = group(c, 1);
        if ROMAN.is_match(word).unwrap_or(false) {
            return word.to_string();
        }
        let after = c.get(1).and_then(|m| text[m.end()..].chars().next());
        let spelled: Vec<String> = word.chars().map(String::from).collect();
        let comma = if after.is_some_and(|a| ",.!?;:".contains(a)) {
            ""
        } else {
            ","
        };
        spelled.join(" ") + comma
    })
}

/// Commas and periods only: `!`, `?` and dots end a sentence with a period; colons, semicolons and dashes become commas,
/// but not inside a number ("3:30"); quotes and brackets go (`plain_punctuation`).
pub fn plain_punctuation(text: &str) -> String {
    let text = sub_str(&ELLIPSIS, text, ".");
    let text = sub_str(&SHOUTED, &text, ".");
    let text = sub_str(&TO_COMMA, &text, ", ");
    let text = sub_str(&DROPPED, &text, "");
    // Of several marks in a row a period wins.
    let text = sub(&STACKED, &text, |c| {
        if group(c, 0).contains('.') { "." } else { "," }.to_string()
    });
    let text = sub(&SPACE_BEFORE, &text, |c| group(c, 1).to_string());
    let text = sub(&NO_SPACE_AFTER, &text, |c| format!("{} ", group(c, 1)));
    collapse_spaces(&text).trim_matches([' ', ',']).to_string()
}

/// Every sentence by itself, and one of more than 180 characters in pieces, cut at a comma or a space
/// (`split_sentences` with `min_chars=0`, "split_at_periods").
pub fn sentences(text: &str) -> Vec<String> {
    const MOST: usize = 180;
    let mut out = Vec::new();
    let mut rest = text;
    let mut pieces = Vec::new();
    while let Ok(Some(gap)) = SENTENCE_END.find(rest) {
        pieces.push(&rest[..gap.start()]);
        rest = &rest[gap.end()..];
    }
    pieces.push(rest);
    for piece in pieces {
        let mut piece: Vec<char> = py_strip(piece).chars().collect();
        while piece.len() > MOST {
            let start = &piece[..MOST];
            let cut = start
                .windows(2)
                .rposition(|w| matches!(w, [',' | ';', ' ']))
                .filter(|&at| at >= MOST / 3)
                .or_else(|| start.iter().rposition(|&c| c == ' '))
                .filter(|&at| at > 0)
                .unwrap_or(MOST);
            let after = piece.split_off((cut + 1).min(piece.len()));
            out.push(py_strip(&String::from_iter(piece)).to_string());
            piece = py_strip(&String::from_iter(after)).chars().collect();
        }
        if !piece.is_empty() {
            out.push(piece.into_iter().collect());
        }
    }
    out
}

/// A cleaned line as the voice gets it, sentence by sentence: its own word list first, then the rules above, for this
/// voice only (`Service.speak` in httpd.py).
pub fn for_own_voice(line: &str, words: &Lexicon) -> Vec<String> {
    let line = collapse_spaces(&words.apply(line));
    sentences(&plain_punctuation(&spell_initials(py_strip(&line))))
}

#[cfg(test)]
mod tests {
    use super::*;

    // server/tests/test_textnorm.py, the parts the supervisor uses.
    fn lex() -> Lexicon {
        Lexicon::parse(
            "\n# comment\nYourname = Your Name\nbrb = be right back\non my way = omw test     # several words on the left\nlol =\n",
        )
    }

    fn n(text: &str) -> String {
        normalize(text, None)
    }

    #[test]
    fn a_name_is_replaced_whole_word_any_case() {
        let l = lex();
        assert_eq!(
            normalize("Hi Yourname, how are you?", Some(&l)),
            "Hi Your Name, how are you?"
        );
        assert_eq!(normalize("YOURNAME!", Some(&l)), "Your Name!");
        assert_eq!(normalize("Yourname's sword", Some(&l)), "Your Name's sword");
        assert_eq!(normalize("Yournameland is far", Some(&l)), "Yournameland is far");
    }

    #[test]
    fn lexicon_multiword_and_empty_replacement() {
        let l = lex();
        assert_eq!(normalize("brb, on  my way", Some(&l)), "be right back, omw test");
        assert_eq!(normalize("that was funny lol", Some(&l)), "that was funny");
    }

    #[test]
    fn item_links_colours_and_textures() {
        let line = "|cffa335ee|Hitem:19019::::::::60:::::|h[Thunderfury, Blessed Blade of the Windseeker]|h|r anyone?";
        assert_eq!(n(line), "Thunderfury, Blessed Blade of the Windseeker anyone?");
        assert_eq!(n("need |TInterface\\Icons\\INV_Misc_Coin_01:0|t gold"), "need gold");
        assert_eq!(n("|cnPURE_GREEN_COLOR:green|r text"), "green text");
    }

    #[test]
    fn raid_markers_are_named() {
        assert_eq!(n("kill {rt8} then {star}"), "kill skull then star");
        assert_eq!(n("{x} first"), "cross first");
        assert_eq!(n("{unknown} ok"), "ok");
        assert_eq!(strip_wow_markup("{sp:3} hello").trim(), "hello");
    }

    #[test]
    fn tidy_repeats_urls_emoticons() {
        assert_eq!(n("noooooo way!!!!"), "noo way!");
        assert_eq!(n("what?!?!"), "what?");
        assert_eq!(n("wait....."), "wait...");
        assert_eq!(n("see https://example.com/x?y=1 now"), "see a link now");
        assert_eq!(n("nice :) <3 :D"), "nice");
    }

    #[test]
    fn words_and_numbers_that_look_like_emoticons_stay() {
        assert_eq!(n("I need XP to level"), "I need XP to level");
        assert_eq!(n("hit level 83 today, x3 stacks"), "hit level 83 today, x3 stacks");
        assert_eq!(n("pick option 8) then go"), "pick option 8) then go");
        assert_eq!(
            n("Diablo III and Civilization VIII, AAA games"),
            "Diablo III and Civilization VIII, AAA games"
        );
        assert_eq!(n("NOOOOO way lol xD"), "NOO way lol");
        assert_eq!(n("ok :P fine ;-) =D"), "ok fine");
    }

    #[test]
    fn nothing_sayable_is_silent() {
        assert_eq!(n("!!! ???"), "");
        assert_eq!(n("   "), "");
        assert_eq!(n(":)"), "");
    }

    #[test]
    fn long_text_is_capped() {
        assert!(normalize_max(&"word ".repeat(400), None, 100).chars().count() <= 100);
        let accented = "\u{e9}t\u{e9} ".repeat(300);
        let out = normalize(&accented, None);
        assert!(out.chars().count() <= 600 && out.chars().count() > 590);
    }

    #[test]
    fn lexicon_file_reloads_and_reads_ansi_and_unicode() {
        let dir = std::env::temp_dir().join(format!("kafka-lex-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lexicon.txt");
        std::fs::write(&path, "Yourname = Your Name\n").unwrap();
        let file = LexiconFile::new(Some(path.clone()), Box::new(|_| {}));
        assert_eq!(file.get().apply("Yourname"), "Your Name");
        std::fs::write(&path, "Yourname = Player\n").unwrap();
        let later = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_900_000_000);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert_eq!(file.get().apply("Yourname"), "Player");
        let missing = LexiconFile::new(Some(dir.join("missing.txt")), Box::new(|_| {}));
        assert_eq!(missing.get().apply("Yourname"), "Yourname");

        let zoe = "Caf\u{e9} = Caffay\nYourname = Your Name\n";
        let ansi: Vec<u8> = zoe.chars().map(|c| c as u32 as u8).collect();
        let mut utf16 = vec![0xff, 0xfe];
        utf16.extend(zoe.encode_utf16().flat_map(u16::to_le_bytes));
        for (i, bytes) in [ansi, utf16].into_iter().enumerate() {
            let p = dir.join(format!("lex{i}.txt"));
            std::fs::write(&p, bytes).unwrap();
            let lex = LexiconFile::new(Some(p), Box::new(|_| {})).get();
            assert_eq!(lex.apply("Caf\u{e9} and Yourname"), "Caffay and Your Name");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `server/tests/textnorm_vectors.json`, which test_textnorm.py checks against textnorm.py: every voice gets
    /// the line as the supervisor cleaned it, so both supervisors must clean it the same way.
    #[test]
    fn the_shared_lines_are_cleaned_as_textnorm_py_cleans_them() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../server/tests/textnorm_vectors.json");
        let data: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let lexicon = Lexicon::parse(data["lexicon"].as_str().unwrap());
        let cases = data["cases"].as_array().unwrap();
        assert!(cases.len() >= 20);
        for case in cases {
            let (text, said) = (case[0].as_str().unwrap(), case[1].as_str().unwrap());
            assert_eq!(normalize(text, Some(&lexicon)), said, "{text:?}");
        }
    }

    /// What textnorm.py makes of the same lines (test_textnorm.py checks the file against it).
    #[test]
    fn a_voice_of_its_own_gets_the_sentences_that_python_makes() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../server/tests/voice_vectors.json");
        let data: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let words = Lexicon::parse(data["words"].as_str().unwrap());
        let cases = data["sentences"].as_array().unwrap();
        assert!(cases.len() >= 20);
        for case in cases {
            let line = case[0].as_str().unwrap();
            assert_eq!(serde_json::json!(for_own_voice(line, &words)), case[1], "{line:?}");
        }
    }

    #[test]
    fn shipped_lexicon_parses() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../server/lexicon.txt");
        let lexicon = LexiconFile::new(Some(path), Box::new(|_| {})).get();
        assert_eq!(lexicon.apply("Yourname said brb"), "Yourname said be right back");
        assert_eq!(
            lexicon.apply("GG everyone, see you tomorrow."),
            "good game everyone, see you tomorrow."
        );
    }
}

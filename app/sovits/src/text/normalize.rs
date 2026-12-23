//! Upstream GPT-SoVITS's English text normaliser (`text/english.py: text_normalize` and
//! `text/en_normalization/expend.py: normalize`), step for step, quirks included, so a line gets the same
//! phonemes in Rust as in the Python engine:
//!
//! - its punctuation map is matched as escaped literals, so only "。", "！" and "？" are mapped; ";", ":",
//!   '"' and "’" fall to the final filter and vanish ("don’t" becomes "dont");
//! - " - " between two operands, a letter counting as one, is read as arithmetic ("Thrall - the" becomes
//!   "Thrall minus the");
//! - 1001 to 2999 are read as years ("1,234" becomes "twelve thirty-four");
//! - a negative number swallows the space before it;
//! - a capital letter not after a space starts a new word ("WoW" -> "Wo W", "DPS" -> "D P S").

use std::sync::LazyLock;

use regex::{Captures, Regex};

use super::numbers::{cardinal, expand_number, ordinal_from_digits, ordinal_suffix, ordinal_words};

fn re(p: &str) -> Regex {
    Regex::new(p).expect("a fixed pattern")
}

static ORDINAL_NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"\b([0-9]+)\. "));
const SUP: &str = "[⁰¹²³⁴⁵⁶⁷⁸⁹ˣʸⁿ]*";
static ASMD: LazyLock<Regex> = LazyLock::new(|| {
    let operand = format!(r"((-?)((\d+)(\.\d+)?{SUP})|(\.\d+{SUP})|([A-Za-z]{SUP}))");
    re(&format!(r"{operand}\s+([+\-×÷=])\s+{operand}"))
});
static NEGATIVE: LazyLock<Regex> = LazyLock::new(|| re(r"(?:^|\s+)(-)(\d+)"));
static COMMA_NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"([0-9][0-9,]+[0-9])"));
static TIME: LazyLock<Regex> = LazyLock::new(|| re(r"\b([01]?[0-9]|2[0-3]):([0-5][0-9])\b"));
static MEASUREMENT: LazyLock<Regex> =
    LazyLock::new(|| re(r"\b([0-9]+(\.[0-9]+)?(m|km|km/h|ft|L|tbsp|tsp|h|min|s|°C|°F))\b"));
static POUNDS_START: LazyLock<Regex> = LazyLock::new(|| re(r"£([0-9.,]*[0-9]+)"));
static POUNDS_END: LazyLock<Regex> = LazyLock::new(|| re(r"(\.?[0-9](?:[0-9.,]*[0-9])?)£"));
static DOLLARS_START: LazyLock<Regex> = LazyLock::new(|| re(r"\$([0-9.,]*[0-9]+)"));
// Upstream's own pattern also takes a "(" or a "," before the amount, which its `int()` then fails on.
static DOLLARS_END: LazyLock<Regex> = LazyLock::new(|| re(r"(\.?[0-9](?:[0-9.,]*[0-9])?)\$"));
static DECIMAL: LazyLock<Regex> = LazyLock::new(|| re(r"([0-9]+\.\s*[0-9]+)"));
static FRACTION: LazyLock<Regex> = LazyLock::new(|| re(r"([0-9]+/[0-9]+)"));
static ORDINAL: LazyLock<Regex> = LazyLock::new(|| re(r"[0-9]+(st|nd|rd|th)"));
static NUMBER: LazyLock<Regex> = LazyLock::new(|| re(r"[0-9]+"));
static NOT_KEPT: LazyLock<Regex> = LazyLock::new(|| re(r"[^ A-Za-z'.,?!\-]"));
static IE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)i\.e\."));
static EG: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)e\.g\."));
static CONSECUTIVE_PUNCT: LazyLock<Regex> = LazyLock::new(|| re(r"([!?…,.\-\s])([!?…,.\-])+"));

fn measurement_words(sign: &str) -> Option<[&'static str; 2]> {
    Some(match sign {
        "m" => ["meter", "meters"],
        "km" => ["kilometer", "kilometers"],
        "km/h" => ["kilometer per hour", "kilometers per hour"],
        "ft" => ["feet", "feet"],
        "L" => ["liter", "liters"],
        "tbsp" => ["tablespoon", "tablespoons"],
        "tsp" => ["teaspoon", "teaspoons"],
        "h" => ["hour", "hours"],
        "min" => ["minute", "minutes"],
        "s" => ["second", "seconds"],
        "°C" => ["degree celsius", "degrees celsius"],
        "°F" => ["degree fahrenheit", "degrees fahrenheit"],
        _ => return None,
    })
}

/// Python's `int()`: `None` where that raises an error, or past 128 bits.
fn int(s: &str) -> Option<u128> {
    s.parse().ok()
}

/// An amount with its sign, in words. One that is not a number stays as it was written.
fn money(c: &Captures, unit: [&str; 2], sub: [&str; 2], zero: &str) -> String {
    let m = &c[1];
    let parts: Vec<&str> = m.split('.').collect();
    if parts.len() > 2 {
        return format!("{m} {}", unit[1]);
    }
    let whole = if parts[0].is_empty() { Some(0) } else { int(parts[0]) };
    let frac = match parts.get(1) {
        Some(p) if !p.is_empty() => int(&format!("{p:0<2}")),
        _ => Some(0),
    };
    let (Some(whole), Some(frac)) = (whole, frac) else {
        return c[0].to_string();
    };
    fn u(n: u128, w: [&str; 2]) -> &str {
        if n == 1 { w[0] } else { w[1] }
    }
    match (whole, frac) {
        (0, 0) => zero.into(),
        (w, 0) => format!("{w} {}", u(w, unit)),
        (0, f) => format!("{f} {}", u(f, sub)),
        (w, f) => format!("{w} {} and {f} {}", u(w, unit), u(f, sub)),
    }
}

fn expand_time(c: &Captures) -> String {
    let mut hours: u32 = c[1].parse().unwrap_or(0);
    let minutes: u32 = c[2].parse().unwrap_or(0);
    let period = if hours < 12 { "a.m." } else { "p.m." };
    if hours > 12 {
        hours -= 12;
    }
    let h = cardinal(&hours.to_string(), "and");
    if minutes == 0 {
        format!("{h} o'clock {period}")
    } else {
        format!("{h} {} {period}", cardinal(&minutes.to_string(), "and"))
    }
}

fn expand_measurement(c: &Captures) -> String {
    let whole = &c[1];
    let sign = &c[3];
    let Some(words) = measurement_words(sign) else {
        return whole.to_string();
    };
    let num = int(&whole.replace(sign, "").replace('.', ""));
    let singular = c.get(2).is_none() && num == Some(1);
    whole.replace(sign, &format!(" {}", words[if singular { 0 } else { 1 }]))
}

fn expand_decimal(c: &Captures) -> String {
    let m = &c[1];
    let mut parts = m.split('.');
    let whole = parts.next().unwrap_or("");
    let frac = parts.next().unwrap_or("");
    let words: Vec<String> = frac
        .chars()
        .map(|ch| if ch == '.' { "point".into() } else { ch.to_string() })
        .collect();
    format!("{whole} point {}", words.join(" "))
}

fn expand_fraction(c: &Captures) -> String {
    let m = &c[0];
    let (a, b) = m.split_once('/').unwrap_or((m, "1"));
    let (num, den) = (int(a), int(b));
    let numerator = cardinal(a, "and");
    let denominator = match den {
        Some(1) => return numerator,
        Some(2) if num == Some(1) => "half".to_string(),
        Some(2) => "halves".to_string(),
        _ => {
            let mut d = ordinal_words(&cardinal(b, "and"));
            if num.is_none_or(|n| n > 1) {
                d.push('s');
            }
            d
        }
    };
    format!("{numerator} {denominator}")
}

/// Every letter that Unicode's canonical decomposition takes to an ASCII letter and marks, by that letter
/// (`tools/sovits_text_cases.py` checks it against Python's `unicodedata`).
#[rustfmt::skip]
const ACCENTED: &[(char, &str)] = &[
    ('A', "ÀÁÂÃÄÅĀĂĄǍǞǠǺȀȂȦḀẠẢẤẦẨẪẬẮẰẲẴẶÅ"),
    ('B', "ḂḄḆ"),
    ('C', "ÇĆĈĊČḈ"),
    ('D', "ĎḊḌḎḐḒ"),
    ('E', "ÈÉÊËĒĔĖĘĚȄȆȨḔḖḘḚḜẸẺẼẾỀỂỄỆ"),
    ('F', "Ḟ"),
    ('G', "ĜĞĠĢǦǴḠ"),
    ('H', "ĤȞḢḤḦḨḪ"),
    ('I', "ÌÍÎÏĨĪĬĮİǏȈȊḬḮỈỊ"),
    ('J', "Ĵ"),
    ('K', "ĶǨḰḲḴK"),
    ('L', "ĹĻĽḶḸḺḼ"),
    ('M', "ḾṀṂ"),
    ('N', "ÑŃŅŇǸṄṆṈṊ"),
    ('O', "ÒÓÔÕÖŌŎŐƠǑǪǬȌȎȪȬȮȰṌṎṐṒỌỎỐỒỔỖỘỚỜỞỠỢ"),
    ('P', "ṔṖ"),
    ('R', "ŔŖŘȐȒṘṚṜṞ"),
    ('S', "ŚŜŞŠȘṠṢṤṦṨ"),
    ('T', "ŢŤȚṪṬṮṰ"),
    ('U', "ÙÚÛÜŨŪŬŮŰŲƯǓǕǗǙǛȔȖṲṴṶṸṺỤỦỨỪỬỮỰ"),
    ('V', "ṼṾ"),
    ('W', "ŴẀẂẄẆẈ"),
    ('X', "ẊẌ"),
    ('Y', "ÝŶŸȲẎỲỴỶỸ"),
    ('Z', "ŹŻŽẐẒẔ"),
    ('a', "àáâãäåāăąǎǟǡǻȁȃȧḁạảấầẩẫậắằẳẵặ"),
    ('b', "ḃḅḇ"),
    ('c', "çćĉċčḉ"),
    ('d', "ďḋḍḏḑḓ"),
    ('e', "èéêëēĕėęěȅȇȩḕḗḙḛḝẹẻẽếềểễệ"),
    ('f', "ḟ"),
    ('g', "ĝğġģǧǵḡ"),
    ('h', "ĥȟḣḥḧḩḫẖ"),
    ('i', "ìíîïĩīĭįǐȉȋḭḯỉị"),
    ('j', "ĵǰ"),
    ('k', "ķǩḱḳḵ"),
    ('l', "ĺļľḷḹḻḽ"),
    ('m', "ḿṁṃ"),
    ('n', "ñńņňǹṅṇṉṋ"),
    ('o', "òóôõöōŏőơǒǫǭȍȏȫȭȯȱṍṏṑṓọỏốồổỗộớờởỡợ"),
    ('p', "ṕṗ"),
    ('r', "ŕŗřȑȓṙṛṝṟ"),
    ('s', "śŝşšșṡṣṥṧṩ"),
    ('t', "ţťțṫṭṯṱẗ"),
    ('u', "ùúûüũūŭůűųưǔǖǘǚǜȕȗṳṵṷṹṻụủứừửữự"),
    ('v', "ṽṿ"),
    ('w', "ŵẁẃẅẇẉẘ"),
    ('x', "ẋẍ"),
    ('y', "ýÿŷȳẏẙỳỵỷỹ"),
    ('z', "źżžẑẓẕ"),
];

/// NFD, then the combining marks dropped, for text that ends in the final filter: what decomposes to anything
/// but an ASCII letter is dropped there, as upstream's filter drops it.
fn strip_accents(text: &str) -> String {
    text.chars()
        .filter(|ch| !('\u{300}'..='\u{36f}').contains(ch))
        .map(|ch| {
            if ch.is_ascii() {
                return ch;
            }
            ACCENTED
                .iter()
                .find(|(_, from)| from.contains(ch))
                .map_or(ch, |(to, _)| *to)
        })
        .collect()
}

/// `expend.normalize`.
pub fn expand(text: &str) -> String {
    let mut t = ORDINAL_NUMBER
        .replace_all(text, |c: &Captures| format!("{}, ", ordinal_suffix(&c[1])))
        .into_owned();
    while ASMD.is_match(&t) {
        t = ASMD
            .replace_all(&t, |c: &Captures| {
                let op = match &c[8] {
                    "+" => " plus ",
                    "-" => " minus ",
                    "×" => " times ",
                    "÷" => " divided by ",
                    _ => " Equals ",
                };
                format!("{}{op}{}", &c[1], &c[9])
            })
            .into_owned();
    }
    t = NEGATIVE
        .replace_all(&t, |c: &Captures| format!("negative {}", &c[2]))
        .into_owned();
    t = COMMA_NUMBER
        .replace_all(&t, |c: &Captures| c[1].replace(',', ""))
        .into_owned();
    t = TIME.replace_all(&t, expand_time).into_owned();
    t = MEASUREMENT.replace_all(&t, expand_measurement).into_owned();
    let pounds = |c: &Captures| money(c, ["pound", "pounds"], ["penny", "pence"], "zero pounds");
    t = POUNDS_START.replace_all(&t, pounds).into_owned();
    t = POUNDS_END.replace_all(&t, pounds).into_owned();
    let dollars = |c: &Captures| money(c, ["dollar", "dollars"], ["cent", "cents"], "zero dollars");
    t = DOLLARS_START.replace_all(&t, dollars).into_owned();
    t = DOLLARS_END.replace_all(&t, dollars).into_owned();
    t = DECIMAL.replace_all(&t, expand_decimal).into_owned();
    t = FRACTION.replace_all(&t, expand_fraction).into_owned();
    t = ORDINAL
        .replace_all(&t, |c: &Captures| {
            ordinal_from_digits(c[0].trim_end_matches(char::is_alphabetic))
        })
        .into_owned();
    t = NUMBER.replace_all(&t, |c: &Captures| expand_number(&c[0])).into_owned();
    t = strip_accents(&t);
    t = t.replace('%', " percent");
    t = NOT_KEPT.replace_all(&t, "").into_owned();
    t = IE.replace_all(&t, "that is").into_owned();
    t = EG.replace_all(&t, "for example").into_owned();
    // (?<!^)(?<![\s])([A-Z]) -> " \1"
    let mut out = String::with_capacity(t.len() + 8);
    let mut prev: Option<char> = None;
    for ch in t.chars() {
        if ch.is_ascii_uppercase() && prev.is_some_and(|p| !p.is_whitespace()) {
            out.push(' ');
        }
        out.push(ch);
        prev = Some(ch);
    }
    out
}

/// `english.text_normalize`.
pub fn text_normalize(text: &str) -> String {
    let mut t = text.to_string();
    // The map's keys are matched as escaped literals upstream: only the single-character ones ever match.
    for (from, to) in [
        ("[;:：，；]", ","),
        ("[\"’]", "'"),
        ("。", "."),
        ("！", "!"),
        ("？", "?"),
    ] {
        t = t.replace(from, to);
    }
    let t = expand(&t);
    CONSECUTIVE_PUNCT.replace_all(&t, "$1").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_money_and_time() {
        assert_eq!(expand("I read 25 books"), "I read twenty-five books");
        assert_eq!(expand("$3.50 each"), "three dollars and fifty cents each");
        assert_eq!(expand("at 13:30"), "at one thirty p.m.");
        assert_eq!(expand("in 1984"), "in nineteen eighty-four");
        assert_eq!(expand("the 2nd boss"), "the second boss");
        assert_eq!(expand("3/4 of it"), "three fourths of it");
        assert_eq!(expand("1/2"), "one half");
        assert_eq!(expand("50% off"), "fifty percent off");
        assert_eq!(expand("1,234 gold"), "twelve thirty-four gold");
        assert_eq!(
            expand("31,234 gold"),
            "thirty-one thousand, two hundred thirty-four gold"
        );
        assert_eq!(expand("2.5km"), "two point five kilometers");
    }

    #[test]
    fn a_price_is_its_number_whatever_stands_before_it() {
        assert_eq!(expand("cost (100$) or less"), "cost one hundred dollars or less");
        assert_eq!(expand("(1,000$)"), "one thousand dollars");
        assert_eq!(expand("mount,500$ firm"), "mount,five hundred dollars firm");
        assert_eq!(expand("5$ or .50$"), "five dollars or fifty cents");
        assert_eq!(expand("£3 (4£)"), "three pounds four pounds");
        // No amount this can hold: the digits are read instead of a wrong price.
        assert!(!expand("$999999999999999999999999999999999999999999").contains("zero"));
    }

    #[test]
    fn accented_letters_keep_their_letter() {
        assert_eq!(expand("Mulțumesc, Ștefan"), "Multumesc, Stefan");
        assert_eq!(expand("Cảm ơn bạn"), "Cam on ban");
        assert_eq!(expand("e\u{301}te\u{301}"), "ete");
    }

    #[test]
    fn upstream_quirks_are_kept() {
        assert_eq!(expand("WoW and DPS"), "Wo W and D P S");
        assert_eq!(expand("Thrall - the warchief"), "Thrall minus the warchief");
        assert_eq!(expand("is -5"), "isnegative five");
        assert_eq!(text_normalize("don’t; stop!!"), "dont stop!");
        assert_eq!(text_normalize("café"), "cafe");
        assert_eq!(text_normalize("Wait... what?!"), "Wait. what?");
    }
}

//! Numbers in words, as the `inflect` package writes them for upstream GPT-SoVITS's English normaliser
//! (`number_to_words` with and without `andword`, `group=2` for years, ordinals). Only what the normaliser
//! asks for; checked against `inflect` in the tests.

const UNITS: [&str; 10] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
];
const TEENS: [&str; 10] = [
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];
const MILLS: [&str; 12] = [
    "",
    "thousand",
    "million",
    "billion",
    "trillion",
    "quadrillion",
    "quintillion",
    "sextillion",
    "septillion",
    "octillion",
    "nonillion",
    "decillion",
];

/// 1..=99 (0 gives "").
fn tens_units(n: u32) -> String {
    match n {
        0 => String::new(),
        1..=9 => UNITS[n as usize].to_string(),
        10..=19 => TEENS[(n - 10) as usize].to_string(),
        _ if n.is_multiple_of(10) => TENS[(n / 10) as usize].to_string(),
        _ => format!("{}-{}", TENS[(n / 10) as usize], UNITS[(n % 10) as usize]),
    }
}

/// 1..=999, with `and` between the hundreds and the rest ("one hundred and one"; "" gives "one hundred one").
fn hundreds(n: u32, and: &str) -> String {
    let (h, rest) = (n / 100, n % 100);
    match (h, rest) {
        (0, _) => tens_units(rest),
        (_, 0) => format!("{} hundred", UNITS[h as usize]),
        _ if and.is_empty() => format!("{} hundred {}", UNITS[h as usize], tens_units(rest)),
        _ => format!("{} hundred {and} {}", UNITS[h as usize], tens_units(rest)),
    }
}

/// The thousands groups of a decimal digit string, most significant first, each 0..=999.
fn triplets(digits: &str) -> Vec<u32> {
    let d: Vec<u32> = digits.bytes().map(|b| (b - b'0') as u32).collect();
    let mut out = Vec::new();
    let mut end = d.len();
    while end > 0 {
        let start = end.saturating_sub(3);
        out.push(d[start..end].iter().fold(0, |a, &x| a * 10 + x));
        end = start;
    }
    out.reverse();
    out
}

/// `inflect.number_to_words(digits, andword=and)` for a string of ASCII digits: thousands groups joined by
/// ", ", except a last group under one hundred, which joins with " and " (or a space when `and` is "").
pub fn cardinal(digits: &str, and: &str) -> String {
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return "zero".into();
    }
    let groups = triplets(digits);
    if groups.len() > MILLS.len() {
        // Beyond decillions inflect goes on with its own names; a chat line never gets here. Digit by digit.
        return digits
            .bytes()
            .map(|b| UNITS[(b - b'0') as usize])
            .collect::<Vec<_>>()
            .join(" ");
    }
    let n = groups.len();
    let mut parts: Vec<String> = Vec::new();
    for (i, &g) in groups.iter().enumerate() {
        if g == 0 {
            continue;
        }
        let mill = MILLS[n - 1 - i];
        let words = hundreds(g, and);
        parts.push(if mill.is_empty() {
            words
        } else {
            format!("{words} {mill}")
        });
    }
    let last = *groups.last().unwrap_or(&0);
    let mut out = String::new();
    let k = parts.len();
    for (i, p) in parts.into_iter().enumerate() {
        if i > 0 {
            let small_tail = i + 1 == k && last != 0 && last < 100;
            if !small_tail {
                out.push_str(", ");
            } else if and.is_empty() {
                out.push(' ');
            } else {
                out.push(' ');
                out.push_str(and);
                out.push(' ');
            }
        }
        out.push_str(&p);
    }
    out
}

/// The last word of `words` made ordinal, as inflect's `_sub_ord` ("twenty-one" -> "twenty-first").
pub fn ordinal_words(words: &str) -> String {
    const SUFF: [(&str, &str); 8] = [
        ("ty", "tieth"),
        ("one", "first"),
        ("two", "second"),
        ("three", "third"),
        ("five", "fifth"),
        ("eight", "eighth"),
        ("nine", "ninth"),
        ("twelve", "twelfth"),
    ];
    for (end, rep) in SUFF {
        if let Some(stem) = words.strip_suffix(end) {
            return format!("{stem}{rep}");
        }
    }
    format!("{words}th")
}

/// `inflect.ordinal(digits)`: "1" -> "1st", "12" -> "12th", "22" -> "22nd".
pub fn ordinal_suffix(digits: &str) -> String {
    let n: u64 = digits
        .bytes()
        .rev()
        .take(2)
        .enumerate()
        .map(|(i, b)| (b - b'0') as u64 * 10u64.pow(i as u32))
        .sum();
    let suff = if (11..=13).contains(&(n % 100)) {
        "th"
    } else {
        match n % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        }
    };
    format!("{digits}{suff}")
}

/// `inflect.number_to_words("21st")`: an ordinal written with digits, in words (default `andword` "and").
pub fn ordinal_from_digits(digits: &str) -> String {
    ordinal_words(&cardinal(digits, "and"))
}

/// `inflect.number_to_words(n, andword="", zero="oh", group=2).replace(", ", " ")` for a four-digit number: two
/// pairs, "nineteen eighty-four", "ten oh one", "eleven oh oh".
pub fn pairs(n: u32) -> String {
    let pair = |p: u32| -> String {
        if p >= 10 {
            tens_units(p)
        } else if p > 0 {
            format!("oh {}", UNITS[p as usize])
        } else {
            "oh oh".into()
        }
    };
    format!("{} {}", pair(n / 100), pair(n % 100))
}

/// Upstream's `_expand_number`: 1001..=2999 read as years, everything else as a cardinal without "and".
pub fn expand_number(digits: &str) -> String {
    let trimmed = digits.trim_start_matches('0');
    let value: Option<u32> = if trimmed.len() <= 4 {
        trimmed.parse().ok().or(Some(0))
    } else {
        None
    };
    match value {
        Some(n) if n > 1000 && n < 3000 => {
            if n == 2000 {
                "two thousand".into()
            } else if n > 2000 && n < 2010 {
                format!("two thousand {}", cardinal(&(n % 100).to_string(), "and"))
            } else if n % 100 == 0 {
                format!("{} hundred", cardinal(&(n / 100).to_string(), "and"))
            } else {
                pairs(n)
            }
        }
        _ => cardinal(digits, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cardinals_match_inflect() {
        for (n, want) in [
            ("0", "zero"),
            ("7", "seven"),
            ("21", "twenty-one"),
            ("101", "one hundred one"),
            ("1001", "one thousand one"),
            ("1100", "one thousand, one hundred"),
            ("1234", "one thousand, two hundred thirty-four"),
            ("10001", "ten thousand one"),
            ("1000001", "one million one"),
            (
                "1234567",
                "one million, two hundred thirty-four thousand, five hundred sixty-seven",
            ),
            (
                "123456789012",
                "one hundred twenty-three billion, four hundred fifty-six million, seven hundred eighty-nine thousand twelve",
            ),
        ] {
            assert_eq!(cardinal(n, ""), want, "{n}");
        }
        assert_eq!(cardinal("101", "and"), "one hundred and one");
        assert_eq!(cardinal("1001", "and"), "one thousand and one");
    }

    #[test]
    fn ordinals_and_years_match_inflect() {
        assert_eq!(ordinal_from_digits("101"), "one hundred and first");
        assert_eq!(ordinal_from_digits("12"), "twelfth");
        assert_eq!(ordinal_from_digits("20"), "twentieth");
        assert_eq!(ordinal_from_digits("0"), "zeroth");
        assert_eq!(ordinal_suffix("22"), "22nd");
        assert_eq!(ordinal_suffix("113"), "113th");
        assert_eq!(expand_number("1984"), "nineteen eighty-four");
        assert_eq!(expand_number("1009"), "ten oh nine");
        assert_eq!(expand_number("1900"), "nineteen hundred");
        assert_eq!(expand_number("2005"), "two thousand five");
        assert_eq!(expand_number("2000"), "two thousand");
        assert_eq!(expand_number("3000"), "three thousand");
        assert_eq!(expand_number("312"), "three hundred twelve");
    }
}

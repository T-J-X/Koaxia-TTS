//! Where a sentence may be split into clauses for clause streaming: the rules of
//! `server/kafkatts/clauses.py`, tested on the same cases (`server/tests/data/clause_splits.json`).
//!
//! A split goes after a clause mark that a reader pauses at: a comma, semicolon or colon followed by a space,
//! or a dash between words (" - ", " -- ", an en or em dash, spaced or not). Not inside a number ("1,000",
//! "3:30"), not after an abbreviation's full stop ("e.g.,"), and only where both sides have at least
//! [`MIN_CHARS`] letters or digits.

/// Letters or digits on each side of a split.
pub const MIN_CHARS: usize = 8;

fn wordy(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The end (a byte offset) of every clause mark in `text`, with where the mark itself starts.
fn marks(text: &str) -> Vec<(usize, usize)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let at = |i: usize| chars.get(i).map(|&(_, c)| c);
    let end_of = |i: usize| chars.get(i + 1).map_or(text.len(), |&(b, _)| b);
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let (start, c) = chars[i];
        match c {
            ',' | ';' | ':' if at(i + 1).is_some_and(char::is_whitespace) => {
                out.push((start, end_of(i)));
            }
            c if c.is_whitespace() => {
                // A spaced dash: " -", " --", " \u{2013}" or " \u{2014}", then a space.
                let dash_end = match (at(i + 1), at(i + 2)) {
                    (Some('-'), Some('-')) => Some(i + 2),
                    (Some('-' | '\u{2013}' | '\u{2014}'), _) => Some(i + 1),
                    _ => None,
                };
                if let Some(d) = dash_end
                    && at(d + 1).is_some_and(char::is_whitespace)
                {
                    out.push((start, end_of(d)));
                    i = d + 1;
                    continue;
                }
            }
            '\u{2013}' | '\u{2014}' if i > 0 && at(i - 1).is_some_and(is_word) && at(i + 1).is_some_and(is_word) => {
                out.push((start, end_of(i)));
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// Byte offsets where `text` may be split, in order: the head is `text[..i]` (ending with its mark), the rest
/// `text[i..]` (trim it).
pub fn clause_splits(text: &str, min_chars: usize) -> Vec<usize> {
    let mut out = Vec::new();
    for (start, end) in marks(text) {
        let mark = text[start..end].trim();
        if matches!(mark, "," | ";" | ":") {
            let prev = text[..start].chars().next_back();
            let next = text[end..].trim_start().chars().next();
            if prev.is_some_and(|c| c.is_ascii_digit()) && next.is_some_and(|c| c.is_ascii_digit()) {
                continue; // "1, 000" written loosely, or "3: 30": keep numbers whole
            }
            if prev == Some('.') {
                continue; // "e.g.,", "etc.;": the mark belongs to an abbreviation
            }
        }
        if wordy(&text[..start]) < min_chars || wordy(&text[end..]) < min_chars {
            continue;
        }
        out.push(end);
    }
    out
}

/// The head (with its mark) and the rest, each trimmed.
pub fn split_at(text: &str, i: usize) -> (&str, &str) {
    (text[..i].trim(), text[i..].trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_cases() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../server/tests/data/clause_splits.json"
        );
        let json: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let cases = json["cases"].as_array().unwrap();
        assert!(cases.len() >= 10);
        for case in cases {
            let text = case[0].as_str().unwrap();
            let want: Vec<&str> = case[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|h| h.as_str().unwrap())
                .collect();
            let got: Vec<&str> = clause_splits(text, MIN_CHARS)
                .into_iter()
                .map(|i| split_at(text, i).0)
                .collect();
            assert_eq!(got, want, "{text:?}");
        }
    }

    #[test]
    fn split_at_trims_both_sides() {
        let text = "Before you leave,   take this map.";
        let i = clause_splits(text, MIN_CHARS)[0];
        assert_eq!(split_at(text, i), ("Before you leave,", "take this map."));
    }
}

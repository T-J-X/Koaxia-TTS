//! A rescued line has little time left to reach the bridge. Say the first part on its own if
//! eSpeak would make a long first sentence. These are the rules in supervisor.py and clauses.py.

use std::sync::LazyLock;

use fancy_regex::Regex;

const MOST: usize = 90;

static END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?:[!?]|(?<!\.)\.(?=["')\]]*\s+["'(\[]*[A-Z0-9À-ÖØ-Þ]))["')\]]*\s"#).unwrap());
static MARK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[,;:](?=\s)|\s(?:--?|–|—)(?=\s)|(?<=\w)[–—](?=\w)").unwrap());
static JOINER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s(?=(?:and|but|or|so|then|because|while|when|if|until|before|after|which|who|that)\s)").unwrap()
});

/// The last pause that fits, leaving at least eight letters or digits on each side.
fn pause(text: &str, stop: usize) -> Option<usize> {
    let enough = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).nth(7).is_some();
    MARK.find_iter(text)
        .flatten()
        .take_while(|m| m.end() <= stop)
        .filter(|m| {
            let left = &text[..m.start()];
            let right = &text[m.end()..];
            if m.as_str().starts_with([',', ';', ':']) {
                let prev = left.as_bytes().last();
                if prev == Some(&b'.')
                    || (prev.is_some_and(u8::is_ascii_digit)
                        && right.trim_start().as_bytes().first().is_some_and(u8::is_ascii_digit))
                {
                    return false; // e.g., or a number like 1, 000
                }
            }
            enough(left) && enough(right)
        })
        .map(|m| m.end())
        .last()
}

pub(super) fn split(text: &str) -> (&str, Option<&str>) {
    let whole = (text, None);
    // Offsets in Rust are bytes. The 90-character limit counts Unicode scalars.
    let index = |n| text.char_indices().nth(n).map_or(text.len(), |(at, _)| at);
    let stop = index(MOST);
    if text.len() == stop && text.chars().count() < MOST
        || END.find(text).ok().flatten().is_some_and(|end| end.start() < stop)
    {
        return whole;
    }
    let cut = pause(text, stop)
        .or_else(|| {
            let start = index(MOST / 3);
            JOINER
                .find_iter(&text[start..stop])
                .flatten()
                .last()
                .map(|m| start + m.start())
        })
        .or_else(|| text[..stop].rfind(' '));
    let Some(cut) = cut.filter(|&i| i > 0) else {
        return whole;
    };
    let (head, tail) = text.split_at(cut);
    if tail.chars().any(|c| c.is_alphanumeric() || c == '_') {
        (head.trim(), Some(tail.trim()))
    } else {
        whole // a mark on its own is read out by name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PULL: &str =
        "so we pull the first pack to the left behind the pillar and wait for the patrol to walk past us";
    const REST: &str = "then the hunter drops a trap on the healer because it will chain pull the room";

    #[test]
    fn the_first_short_sentence_stays_whole() {
        for head in ["Wait! ", "Go? ", "Wait. ", "Say \"Go!\" ", "Wait. ("] {
            let line = format!("{head}The gate is open {PULL} {REST}");
            assert_eq!(split(&line), (line.as_str(), None));
        }
        for head in ["Wait... ", "Wait. and ", "e.g., "] {
            assert!(split(&format!("{head}{PULL} {REST}")).1.is_some());
        }
    }

    #[test]
    fn prefer_a_clause_then_a_joiner_then_the_last_space() {
        let line = format!("Pull left, behind the pillar, {REST} {PULL}");
        assert_eq!(split(&line).0, "Pull left, behind the pillar,");
        assert_eq!(split(&format!("{PULL} {REST}")).0, &PULL[..55]);
        let text = "the big blue dragon hit our tank very hard last night near its own lair ".repeat(3);
        let (head, tail) = split(text.trim());
        assert!(head.ends_with("the big blue") && head.len() <= MOST);
        assert_eq!(format!("{head} {}", tail.unwrap()), text.trim());
        for head in ["Pull first: ", "Hold the line — ", "Attack at dawn—"] {
            assert_eq!(split(&format!("{head}{REST} {PULL}")).0, head.trim());
        }
    }

    #[test]
    fn numbers_abbreviations_and_marks_are_not_parts() {
        for text in [
            "Raid starts at 3: 30 when everybody is ready",
            "Pick a healer e.g., somebody from the raid",
        ] {
            assert_eq!(pause(text, text.len()), None);
        }
        let lone = "does anybody from the old guild go to the big raid tonight with us in the frozen north ok !";
        assert_eq!(split(lone), (lone, None));
        let unicode = "雪".repeat(89);
        assert_eq!(split(&format!("{unicode} go now")).0, unicode);
        assert_eq!(split(&"雪".repeat(120)).1, None);
    }
}

//! `tokens.txt` (one `symbol<TAB>id` per line) and phonemes to token ids, as `LuxTTSBackend._text_to_ids`.

use std::collections::HashMap;
use std::path::Path;

use crate::{Error, Result};

/// The model's symbol table.
#[derive(Debug, Clone)]
pub struct TokenTable {
    ids: HashMap<char, i64>,
    space: i64,
}

impl TokenTable {
    pub fn load(path: &Path) -> Result<Self> {
        let text = String::from_utf8(crate::read_file(path)?)
            .map_err(|_| Error::Format(format!("{} is not UTF-8", path.display())))?;
        Self::parse(&text).map_err(|m| Error::Format(format!("{}: {m}", path.display())))
    }

    pub fn parse(text: &str) -> std::result::Result<Self, String> {
        let mut ids = HashMap::new();
        for line in text.lines() {
            let line = line.trim_end_matches('\r');
            // Split at the last tab: the symbol itself may be a space.
            let Some((sym, id)) = line.rsplit_once('\t') else {
                continue;
            };
            let id: i64 = id
                .trim()
                .parse()
                .map_err(|_| format!("bad id in {line:?}"))?;
            // Multi-character symbols (LuxTTS's table carries pinyin such as "ai2") can never match: the
            // phonemes are looked up one code point at a time.
            let mut chars = sym.chars();
            let (Some(ch), None) = (chars.next(), chars.next()) else {
                continue;
            };
            ids.insert(ch, id);
        }
        if ids.is_empty() {
            return Err("no symbols".into());
        }
        let space = ids.get(&' ').copied().unwrap_or(3);
        Ok(TokenTable { ids, space })
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Every phoneme the table knows, in order; unknown ones are dropped. Never empty: a line with no known
    /// phoneme is one space, as in Python.
    pub fn ids(&self, phonemes: &str) -> Vec<i64> {
        let mut out: Vec<i64> = phonemes
            .chars()
            .filter_map(|c| self.ids.get(&c).copied())
            .collect();
        if out.is_empty() {
            out.push(self.space);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str =
        "_\t0\n^\t1\n$\t2\n \t3\n!\t4\n,\t8\n.\t10\nh\t20\nə\t59\nl\t24\nˈ\t120\no\t27\nʊ\t100\n";

    #[test]
    fn maps_phonemes_and_drops_unknown_ones() {
        let t = TokenTable::parse(TABLE).unwrap();
        assert_eq!(t.len(), 13);
        assert_eq!(t.ids("həlˈoʊ"), vec![20, 59, 24, 120, 27, 100]);
        assert_eq!(t.ids("h\u{2014}ə, l."), vec![20, 59, 8, 3, 24, 10]);
    }

    #[test]
    fn empty_line_is_one_space() {
        let t = TokenTable::parse(TABLE).unwrap();
        assert_eq!(t.ids(""), vec![3]);
        assert_eq!(t.ids("\u{2014}"), vec![3]);
    }

    #[test]
    fn crlf_and_bad_lines() {
        assert!(TokenTable::parse("_\t0\r\n \t3\r\n").unwrap().ids(" ") == vec![3]);
        let t = TokenTable::parse("ab\t1\na\t2\n").unwrap();
        assert_eq!((t.len(), t.ids("ab")), (1, vec![2]));
        assert!(TokenTable::parse("a\tx\n").is_err());
        assert!(TokenTable::parse("").is_err());
    }
}

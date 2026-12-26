//! Bounded ASCII front end. The pronunciation table is built once, without
//! sentence context. A vocabulary miss spells out the letters of the word.

use std::io;

use crate::invalid;

const PHONES: usize = 41;
pub const INPUTS: usize = PHONES * 3 + 8;
const MAX_SEGMENTS: usize = 512;

#[derive(Clone, Copy, Default, Debug)]
pub struct Phone {
    pub id: usize,
    pub stress: bool,
    pub first: bool,
    pub last: bool,
    pub pause: u8,
    position: [f32; 3],
}

impl Phone {
    pub fn context(left: Self, center: Self, right: Self) -> [f32; INPUTS] {
        let mut x = [0.; INPUTS];
        x[left.id] = 1.;
        x[PHONES + center.id] = 2.;
        x[2 * PHONES + right.id] = 1.;
        for (out, flag) in
            x[3 * PHONES..]
                .iter_mut()
                .zip([left.stress, center.stress, right.stress, center.first, center.last])
        {
            *out = f32::from(flag);
        }
        x[INPUTS - 3..].copy_from_slice(&center.position);
        x
    }
}

// Eight bytes per entry on this machine, instead of two 16-byte slice references.
// The checked offsets and lengths address one immutable byte slice.
struct Entry {
    start: u32,
    key: u8,
    codes: u8,
}

pub struct Dictionary<'a> {
    data: &'a [u8],
    entries: Vec<Entry>,
}

impl<'a> Dictionary<'a> {
    /// Entries are sorted by word. Each is word, NUL, phone codes, 0xff.
    pub fn parse(data: &'a [u8]) -> io::Result<Self> {
        let rows = data
            .strip_suffix(&[0xff])
            .ok_or_else(|| invalid("truncated dictionary"))?;
        let mut entries = Vec::new();
        let mut start: usize = 0;
        let mut previous: &[u8] = &[];
        for row in rows.split(|&b| b == 0xff) {
            let split = row
                .iter()
                .position(|&b| b == 0)
                .ok_or_else(|| invalid("missing phones"))?;
            let key = &row[..split];
            let codes = &row[split + 1..];
            if key <= previous
                || key.len() > 32
                || !key.iter().all(|&b| b.is_ascii_lowercase() || b == b'\'')
                || !(1..=64).contains(&codes.len())
                || !codes.iter().all(|code| (1..PHONES).contains(&usize::from(code & 127)))
                || entries.len() >= 160_000
            {
                return Err(invalid("invalid dictionary entry or order"));
            }
            entries.push(Entry {
                start: u32::try_from(start).map_err(|_| invalid("dictionary too large"))?,
                key: key.len() as u8,
                codes: codes.len() as u8,
            });
            start += row.len() + 1;
            previous = key;
        }
        Ok(Self { data, entries })
    }

    fn lookup(&self, word: &[u8]) -> Option<&[u8]> {
        let i = self
            .entries
            .binary_search_by(|entry| {
                let start = entry.start as usize;
                self.data[start..start + usize::from(entry.key)].cmp(word)
            })
            .ok()?;
        let entry = &self.entries[i];
        let start = entry.start as usize + usize::from(entry.key) + 1;
        Some(&self.data[start..start + usize::from(entry.codes)])
    }

    fn word(&self, word: &[u8], out: &mut Vec<Phone>) -> io::Result<()> {
        if let Some(codes) = self.lookup(word) {
            append(out, codes)
        } else {
            for ch in word.iter().filter(|ch| ch.is_ascii_lowercase()) {
                let codes = self
                    .lookup(std::slice::from_ref(ch))
                    .ok_or_else(|| invalid("missing letter"))?;
                append(out, codes)?;
            }
            Ok(())
        }
    }

    pub fn plan(&self, line: &[u8]) -> io::Result<Vec<Phone>> {
        if !line.is_ascii() {
            return Err(invalid("this experiment supports ASCII English only"));
        }
        let mut phones = vec![Phone::default()];
        let lower = line.to_ascii_lowercase();
        let mut rest = lower.as_slice();
        const DIGITS: [&[u8]; 10] = [
            b"zero", b"one", b"two", b"three", b"four", b"five", b"six", b"seven", b"eight", b"nine",
        ];
        while let Some((&first, tail)) = rest.split_first() {
            let token = rest;
            rest = tail;
            match first {
                b'a'..=b'z' => {
                    let len = tail
                        .iter()
                        .take_while(|&&ch| ch.is_ascii_lowercase() || ch == b'\'')
                        .count();
                    let word = &token[..=len];
                    self.word(word.strip_suffix(b"'").unwrap_or(word), &mut phones)?;
                    rest = &tail[len..];
                }
                b'0'..=b'9' => self.word(DIGITS[usize::from(first - b'0')], &mut phones)?,
                b',' | b'.' | b'!' | b'?' | b';' | b':' if phones.last().is_some_and(|p| p.id != 0) => {
                    phones.push(Phone {
                        pause: first,
                        ..Phone::default()
                    });
                }
                _ => {}
            }
        }
        if phones.last().is_some_and(|p| p.id != 0) {
            phones.push(Phone::default());
        }
        // Phrase-leading and -trailing effects decay over eight phones.
        // Match the training front end's positions between the two pauses.
        for phrase in phones.split_mut(|p| p.id == 0) {
            let span = (phrase.len() + 1) as f32;
            for (i, p) in phrase.iter_mut().enumerate() {
                let pos = (i + 1) as f32;
                p.position = [(1. - pos / 8.).max(0.), (1. - (span - pos) / 8.).max(0.), pos / span];
            }
        }
        Ok(phones)
    }
}

fn append(out: &mut Vec<Phone>, codes: &[u8]) -> io::Result<()> {
    if out.len() + codes.len() > MAX_SEGMENTS {
        return Err(invalid("line exceeds the phone limit"));
    }
    for (i, &code) in codes.iter().enumerate() {
        out.push(Phone {
            id: usize::from(code & 127),
            stress: code & 128 != 0,
            first: i == 0,
            last: i + 1 == codes.len(),
            ..Phone::default()
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering_bounds_and_truncation_are_checked() {
        for bad in [
            &b""[..],
            b"cat\0\x00\xff",
            b"cat\0\x80\xff",
            b"a\0\x29\xff",
            b"abc\0\x01",
            b"b\0\x01\xffa\0\x01\xff",
            b"a\0\x01\xffa\0\x02\xff",
        ] {
            assert!(Dictionary::parse(bad).is_err());
        }
    }

    #[test]
    fn stress_pauses_digits_and_spelling() {
        let dict = Dictionary::parse(b"a\0\x81\xffab\0\x02\x83\xffb\0\x04\xffone\0\x05\xff").unwrap();
        let p = dict.plan(b" AB? 1 ba").unwrap();
        assert_eq!(p.iter().map(|p| p.id).collect::<Vec<_>>(), [0, 2, 3, 0, 5, 4, 1, 0]);
        assert!(p[1].first && !p[1].last && !p[1].stress);
        assert!(!p[2].first && p[2].last && p[2].stress);
        assert_eq!(p[3].pause, b'?');
        assert_eq!(p[1].position, [0.875, 0.75, 1. / 3.]);
        assert_eq!(p[6].position, [0.625, 0.875, 0.75]);
        assert_eq!(dict.plan(b"!!!").unwrap().len(), 1);
        assert!(dict.plan(b"z").is_err());
        assert!(dict.plan(&[b'b'; MAX_SEGMENTS]).is_err());
        assert!(dict.plan("à".as_bytes()).is_err());
    }
}

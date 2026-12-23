//! Splitting a run of letters into words by unigram and bigram counts: the `wordsegment` package
//! (Apache-2.0; its counts come from the Google Web Trillion Word Corpus, via Peter Norvig's "Natural Language
//! Corpus Data"), which upstream's English G2P asks before guessing an unknown word ("stormwind" -> "storm
//! wind").

use std::collections::HashMap;

const TOTAL: f64 = 1_024_908_267_229.0;
const LIMIT: usize = 24;

pub struct Segmenter {
    unigrams: HashMap<String, f64>,
    bigrams: HashMap<String, f64>,
}

impl Segmenter {
    /// From `wordsegment`'s `unigrams.txt` and `bigrams.txt` ("word\tcount", "first second\tcount").
    pub fn parse(unigrams: &str, bigrams: &str) -> Self {
        let read = |text: &str| -> HashMap<String, f64> {
            text.lines()
                .filter_map(|l| {
                    let (w, c) = l.split_once('\t')?;
                    Some((w.to_string(), c.trim().parse().ok()?))
                })
                .collect()
        };
        Segmenter {
            unigrams: read(unigrams),
            bigrams: read(bigrams),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.unigrams.is_empty()
    }

    fn score(&self, word: &str, previous: Option<&str>) -> f64 {
        if let Some(prev) = previous
            && let Some(&b) = self.bigrams.get(&format!("{prev} {word}"))
            && self.unigrams.contains_key(prev)
        {
            return b / TOTAL / self.score(prev, None);
        }
        match self.unigrams.get(word) {
            Some(&u) => u / TOTAL,
            None => 10.0 / (TOTAL * 10f64.powi(word.len() as i32)),
        }
    }

    /// `wordsegment.segment`: lower case, letters and digits only, then the most likely split.
    pub fn segment(&self, text: &str) -> Vec<String> {
        let clean: String = text
            .to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        if clean.is_empty() {
            return Vec::new();
        }
        // isegment: chunks of 250 characters, each searched after the last five words of the one before.
        let mut out = Vec::new();
        let mut prefix = String::new();
        let bytes = clean.as_bytes();
        for start in (0..bytes.len()).step_by(250) {
            let chunk = &clean[start..(start + 250).min(bytes.len())];
            let mut words = self.search_all(&format!("{prefix}{chunk}"));
            let keep = words.len().saturating_sub(5);
            prefix = words[keep..].concat();
            words.truncate(keep);
            out.extend(words);
        }
        out.extend(self.search_all(&prefix));
        out
    }

    fn search_all(&self, text: &str) -> Vec<String> {
        let mut memo = HashMap::new();
        self.search(text, 0, 0, &mut memo).1
    }

    /// The best split of `text[start..]` after the word `text[start - prev_len..start]` (none: "<s>").
    fn search(
        &self,
        text: &str,
        start: usize,
        prev_len: usize,
        memo: &mut HashMap<(usize, usize), (f64, Vec<String>)>,
    ) -> (f64, Vec<String>) {
        if start == text.len() {
            return (0.0, Vec::new());
        }
        let previous = if prev_len == 0 {
            "<s>"
        } else {
            &text[start - prev_len..start]
        };
        let mut best: Option<(f64, Vec<String>)> = None;
        for len in 1..=LIMIT.min(text.len() - start) {
            let prefix = &text[start..start + len];
            let prefix_score = self.score(prefix, Some(previous)).log10();
            let key = (start + len, len);
            if !memo.contains_key(&key) {
                let r = self.search(text, start + len, len, memo);
                memo.insert(key, r);
            }
            let (suffix_score, suffix_words) = &memo[&key];
            let mut words = Vec::with_capacity(suffix_words.len() + 1);
            words.push(prefix.to_string());
            words.extend(suffix_words.iter().cloned());
            let cand = (prefix_score + suffix_score, words);
            // Python's max over (score, words): a tie goes to the larger list.
            let better = match &best {
                None => true,
                Some(b) => cand.0 > b.0 || (cand.0 == b.0 && cand.1 > b.1),
            };
            if better {
                best = Some(cand);
            }
        }
        best.unwrap_or((0.0, Vec::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_by_counts() {
        let s = Segmenter::parse("storm\t1000000\nwind\t900000\nstormwind\t10\n", "storm wind\t5000\n");
        assert_eq!(s.segment("Stormwind"), vec!["storm", "wind"]);
        assert_eq!(s.segment("wind"), vec!["wind"]);
        assert!(s.segment("--").is_empty());
    }
}

//! The supervisor removes markup and applies the shared word list. The voice's
//! word list can span fragments too. Resolve both lists once before streaming.
//! Here only committed phrases see the worker's spelling and punctuation rules.

use kafka_app_core::server::textnorm;

use super::{Error, Lexicon, MAX_TEXT_BYTES};

/// An experimental segmenter for **clean** English. Feed exactly one line,
/// then call [Phrases::finish]. A cut requires whitespace and the beginning
/// of another word. A partial decimal, quote or UTF-8 character cannot trigger
/// synthesis at the end of a network packet.
#[derive(Debug, Default)]
pub struct Phrases {
    pending: String,
    incomplete: Vec<u8>,
    bytes: usize,
    failed: Option<Error>,
    clause: Option<usize>,
}

impl Phrases {
    /// Also allow a comma or semicolon after at least this many characters.
    /// Keeps a comma for the model and changes the take. Off by default.
    pub fn with_clauses(min_chars: usize) -> Self {
        Self {
            clause: Some(min_chars),
            ..Self::default()
        }
    }

    /// Preprocess a complete chat line before feeding fragments. Running
    /// the global normalizer on separate chunks would break links, speaker
    /// markers, multi-word matches and the supervisor's total length limit.
    pub fn prepare(raw: &str, shared: Option<&Lexicon>, voice: &Lexicon) -> String {
        voice.apply(&textnorm::normalize(raw, shared))
    }

    pub fn push(&mut self, clean: &str) -> Result<Vec<String>, Error> {
        self.push_bytes(clean.as_bytes())
    }

    /// Accept any byte boundary. Reject malformed text rather than speaking
    /// a lossy replacement. On error discard the entire line, including audio
    /// still queued for earlier phrases.
    pub fn push_bytes(&mut self, chunk: &[u8]) -> Result<Vec<String>, Error> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        if chunk.len() > MAX_TEXT_BYTES - self.bytes {
            self.failed = Some(Error::TooLong);
            return Err(Error::TooLong);
        }
        self.bytes += chunk.len();
        let mut joined = std::mem::take(&mut self.incomplete);
        let bytes = if joined.is_empty() {
            chunk
        } else {
            joined.extend_from_slice(chunk);
            &joined
        };
        let clean = match std::str::from_utf8(bytes) {
            Ok(text) => text,
            Err(e) if e.error_len().is_none() => {
                let (prefix, tail) = bytes.split_at(e.valid_up_to());
                self.incomplete.extend_from_slice(tail);
                std::str::from_utf8(prefix).map_err(|_| Error::InvalidUtf8)?
            }
            Err(_) => {
                self.failed = Some(Error::InvalidUtf8);
                return Err(Error::InvalidUtf8);
            }
        };
        let mut ready = Vec::new();
        for c in clean.chars() {
            if c.is_whitespace() {
                if !self.pending.is_empty() && !self.pending.ends_with(' ') {
                    self.pending.push(' ');
                }
                continue;
            }
            if self.pending.ends_with(' ') && (c.is_alphanumeric() || matches!(c, '"' | '“' | '(' | '[' | '\'')) {
                let before = self.pending.trim_end_matches([' ', '"', '”', ')', ']', '\'']);
                if before.ends_with(['.', '?', '!', '…']) {
                    if !self.abbreviation(Some(c)) {
                        self.flush(&mut ready, false);
                    }
                } else if before.ends_with([',', ';']) && self.clause.is_some_and(|min| before.chars().count() >= min) {
                    self.flush(&mut ready, true);
                }
            }
            self.pending.push(c);
        }
        Ok(ready)
    }

    /// Commit a final phrase even if there was no trailing punctuation.
    pub fn finish(mut self) -> Result<Vec<String>, Error> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        if !self.incomplete.is_empty() {
            return Err(Error::InvalidUtf8);
        }
        let mut ready = Vec::new();
        self.abbreviation(None);
        self.flush(&mut ready, false);
        Ok(ready)
    }

    fn flush(&mut self, ready: &mut Vec<String>, comma: bool) {
        // Lexicons were already applied by prepare. Reuse the same rules as
        // the worker including its limit on the length of a model call.
        let mut pieces = textnorm::for_own_voice(&self.pending, &Lexicon::default());
        if comma
            && let Some(last) = pieces.last_mut()
            && !last.ends_with(['.', ','])
        {
            last.push(',');
        }
        ready.extend(pieces);
        self.pending.clear();
    }

    /// Protect common English titles and dotted initials from *both* the
    /// worker's period split and the model's. Conservative, English only.
    fn abbreviation(&mut self, next: Option<char>) -> bool {
        let prefix = self.pending.trim_end();
        let Some(last) = prefix.split_whitespace().next_back() else {
            return false;
        };
        let word = last.trim_start_matches(['"', '“', '(', '[', '\'']);
        let Some(body) = word.strip_suffix('.') else {
            return false;
        };
        if next.is_none() && !body.contains('.') {
            return false;
        }
        let spoken = match body.to_ascii_lowercase().as_str() {
            "dr" => "doctor".into(),
            "mr" => "mister".into(),
            "mrs" => "missus".into(),
            "prof" => "professor".into(),
            "e.g" => "for example".into(),
            "i.e" => "that is".into(),
            "vs" => "versus".into(),
            "a.m" => "A M".into(),
            "p.m" => "P M".into(),
            _ if (body.contains('.') || (next.is_some_and(|c| c.is_ascii_uppercase()) && body != "I"))
                && body
                    .split('.')
                    .all(|s| s.len() == 1 && s.starts_with(|c: char| c.is_ascii_uppercase())) =>
            {
                body.replace('.', " ")
            }
            _ => return false,
        };
        // The word is an exact suffix of prefix, even when preceded by a quote.
        self.pending.truncate(prefix.len() - word.len());
        self.pending.push_str(&spoken);
        self.pending.push(if next.is_some() { ' ' } else { '.' });
        true
    }
}

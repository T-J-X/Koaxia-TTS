//! Text to phonemes, out of process. espeak-ng is GPL-3.0: it must never be linked into the exe, so the
//! engine asks a separate process and reads its answer. Today that process is
//! `server/kafkatts/phonemize_stdio.py` on the kit's Python, using piper's bundled espeak-ng exactly as
//! `LuxTTSBackend` does. Any program that speaks the same protocol can replace it.
//!
//! Protocol: one JSON object per line each way. The engine writes `{"id": n, "text": "..."}`; the process
//! answers `{"id": n, "phonemes": "..."}` (espeak's IPA, NFD code points, sentences joined) or
//! `{"id": n, "error": "..."}`. Lines that are not the answer to the request in flight (a library printing
//! to stdout, an answer that came after its timeout) are skipped, so a stray line cannot shift the answers.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::{Error, Result};

/// Something that turns a line of text into the model's phoneme string.
pub trait Phonemizer {
    fn phonemize(&mut self, text: &str) -> Result<String>;
}

/// How long one answer may take before the process counts as stuck (espeak takes milliseconds).
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// A long-lived phonemizer process, started once and asked line by line.
pub struct ProcessPhonemizer {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<std::io::Result<String>>,
    next_id: u64,
    timeout: Duration,
    dead: Option<String>,
}

#[derive(Deserialize)]
struct Answer {
    id: Option<u64>,
    phonemes: Option<String>,
    error: Option<String>,
}

impl ProcessPhonemizer {
    /// Starts `program args...` with piped stdin and stdout (stderr goes to ours, for its log lines).
    pub fn spawn(program: &Path, args: &[String]) -> Result<Self> {
        let mut cmd = Command::new(program);
        cmd.args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        Self::from_command(cmd)
            .map_err(|e| Error::Phonemizer(format!("cannot start {}: {e}", program.display())))
    }

    /// Starts a command the caller prepared (the supervisor's own spawner: venv environment, working folder,
    /// Job Object). Its stdin and stdout are replaced by pipes. The helper also ends by itself when the pipe
    /// closes, so it does not outlive a host that crashed.
    pub fn from_command(mut cmd: Command) -> Result<Self> {
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| Error::Phonemizer(e.to_string()))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Phonemizer("no pipes to the process".into()));
        };
        // A reader thread, so a stuck process costs a timeout, not a hung line. It ends at the pipe's end.
        let (tx, lines) = channel();
        std::thread::Builder::new()
            .name("lux-phonemizer".into())
            .spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let stop = line.is_err();
                    if tx.send(line).is_err() || stop {
                        break;
                    }
                }
            })
            .map_err(|e| Error::Phonemizer(format!("no reader thread: {e}")))?;
        Ok(ProcessPhonemizer {
            child,
            stdin,
            lines,
            next_id: 1,
            timeout: DEFAULT_TIMEOUT,
            dead: None,
        })
    }

    /// The kit's helper on a given Python: `python -I <repo or kit>/server/kafkatts/phonemize_stdio.py`.
    pub fn kit_python(python: &Path, script: &Path) -> Result<Self> {
        Self::spawn(python, &["-I".into(), script.display().to_string()])
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn fail(&mut self, why: String) -> Error {
        // After a timeout or a broken pipe the process cannot be trusted to answer in step: end it.
        let _ = self.child.kill();
        self.dead = Some(why.clone());
        Error::Phonemizer(why)
    }
}

impl Phonemizer for ProcessPhonemizer {
    fn phonemize(&mut self, text: &str) -> Result<String> {
        if let Some(why) = &self.dead {
            return Err(Error::Phonemizer(format!("the process is gone ({why})")));
        }
        let id = self.next_id;
        self.next_id += 1;
        let mut request = serde_json::json!({ "id": id, "text": text }).to_string();
        request.push('\n');
        if let Err(e) = self
            .stdin
            .write_all(request.as_bytes())
            .and_then(|()| self.stdin.flush())
        {
            return Err(self.fail(format!("cannot write to it: {e}")));
        }
        let deadline = Instant::now() + self.timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = match self.lines.recv_timeout(left) {
                Ok(Ok(line)) => line,
                Ok(Err(e)) => return Err(self.fail(format!("cannot read from it: {e}"))),
                Err(RecvTimeoutError::Timeout) => {
                    return Err(self.fail(format!("no answer in {:?}", self.timeout)));
                }
                Err(RecvTimeoutError::Disconnected) => return Err(self.fail("it ended".into())),
            };
            let Ok(answer) = serde_json::from_str::<Answer>(line.trim_end()) else {
                continue; // not ours: a stray line on its stdout
            };
            if answer.id != Some(id) {
                continue; // an answer to an earlier request that timed out
            }
            return match (answer.phonemes, answer.error) {
                (Some(p), None) => Ok(p),
                (_, Some(e)) => Err(Error::Phonemizer(e)),
                (None, None) => Err(Error::Phonemizer("empty answer".into())),
            };
        }
    }
}

impl Drop for ProcessPhonemizer {
    fn drop(&mut self) {
        // Closing stdin ends the helper's read loop; kill in case it is stuck.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Fixed answers, for tests and for callers that already have phonemes.
pub struct FixedPhonemizer(pub std::collections::HashMap<String, String>);

impl Phonemizer for FixedPhonemizer {
    fn phonemize(&mut self, text: &str) -> Result<String> {
        self.0
            .get(text)
            .cloned()
            .ok_or_else(|| Error::Phonemizer(format!("no phonemes for {text:?}")))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str) -> Result<ProcessPhonemizer> {
        ProcessPhonemizer::spawn(Path::new("/bin/sh"), &["-c".into(), script.into()])
    }

    /// A stand-in helper: answers every request with fixed phonemes and the request's id.
    const ECHO: &str = r#"while read -r line; do id=$(echo "$line" | sed 's/.*"id":\([0-9]*\).*/\1/'); echo "{\"id\": $id, \"phonemes\": \"həlˈoʊ\"}"; done"#;

    #[test]
    fn speaks_the_line_protocol() {
        let mut p = sh(ECHO).unwrap();
        assert_eq!(p.phonemize("hello").unwrap(), "həlˈoʊ");
        assert_eq!(p.phonemize("again").unwrap(), "həlˈoʊ");
    }

    #[test]
    fn stray_lines_and_stale_answers_are_skipped() {
        let script = format!(
            r#"echo 'a library printed this'; echo '{{"id": 999, "phonemes": "stale"}}'; {ECHO}"#
        );
        let mut p = sh(&script).unwrap();
        assert_eq!(p.phonemize("hello").unwrap(), "həlˈoʊ");
    }

    #[test]
    fn reports_errors_and_a_dead_process() {
        let mut p = sh(r#"read -r line; echo '{"id": 1, "error": "no voice"}'"#).unwrap();
        assert!(matches!(p.phonemize("x"), Err(Error::Phonemizer(m)) if m == "no voice"));
        assert!(p.phonemize("x").is_err());
        assert!(p.phonemize("x").is_err());
        assert!(ProcessPhonemizer::spawn(Path::new("/nonexistent/phonemizer"), &[]).is_err());
    }

    #[test]
    fn a_stuck_process_times_out() {
        let mut p = sh("sleep 30")
            .unwrap()
            .with_timeout(Duration::from_millis(200));
        let t = Instant::now();
        assert!(p.phonemize("x").is_err());
        assert!(t.elapsed() < Duration::from_secs(5));
        assert!(matches!(p.phonemize("x"), Err(Error::Phonemizer(m)) if m.contains("gone")));
    }
}

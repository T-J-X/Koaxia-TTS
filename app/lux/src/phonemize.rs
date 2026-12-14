//! Text to phonemes, out of process. espeak-ng is GPL-3.0: it must never be linked into the exe, so the
//! engine asks a separate process and reads its answer. Today that process is
//! `server/kafkatts/phonemize_stdio.py` on the kit's Python, using piper's bundled espeak-ng exactly as
//! `LuxTTSBackend` does. Any program that speaks the same protocol can replace it.
//!
//! Protocol: one JSON object per line each way. The engine writes `{"text": "..."}`; the process answers
//! `{"phonemes": "..."}` (espeak's IPA, NFD code points, sentences joined) or `{"error": "..."}`.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde::Deserialize;

use crate::{Error, Result};

/// Something that turns a line of text into the model's phoneme string.
pub trait Phonemizer {
    fn phonemize(&mut self, text: &str) -> Result<String>;
}

/// A long-lived phonemizer process, started once and asked line by line.
pub struct ProcessPhonemizer {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

#[derive(Deserialize)]
struct Answer {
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
        Ok(ProcessPhonemizer {
            child,
            stdin,
            stdout: BufReader::new(stdout),
        })
    }

    /// The kit's helper on a given Python: `python -I <repo or kit>/server/kafkatts/phonemize_stdio.py`.
    pub fn kit_python(python: &Path, script: &Path) -> Result<Self> {
        Self::spawn(python, &["-I".into(), script.display().to_string()])
    }
}

impl Phonemizer for ProcessPhonemizer {
    fn phonemize(&mut self, text: &str) -> Result<String> {
        let request = serde_json::json!({ "text": text }).to_string();
        let gone = |e: std::io::Error| Error::Phonemizer(format!("the process is gone: {e}"));
        self.stdin.write_all(request.as_bytes()).map_err(gone)?;
        self.stdin.write_all(b"\n").map_err(gone)?;
        self.stdin.flush().map_err(gone)?;
        let mut line = String::new();
        let n = self.stdout.read_line(&mut line).map_err(gone)?;
        if n == 0 {
            return Err(Error::Phonemizer("the process ended".into()));
        }
        let answer: Answer = serde_json::from_str(line.trim_end())
            .map_err(|e| Error::Phonemizer(format!("bad answer {:?}: {e}", line.trim_end())))?;
        match (answer.phonemes, answer.error) {
            (Some(p), None) => Ok(p),
            (_, Some(e)) => Err(Error::Phonemizer(e)),
            (None, None) => Err(Error::Phonemizer("empty answer".into())),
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

    #[test]
    fn speaks_the_line_protocol() {
        // A stand-in helper: answers every request with fixed phonemes.
        let mut p = sh(r#"while read -r line; do echo '{"phonemes": "həlˈoʊ"}'; done"#).unwrap();
        assert_eq!(p.phonemize("hello").unwrap(), "həlˈoʊ");
        assert_eq!(p.phonemize("again").unwrap(), "həlˈoʊ");
    }

    #[test]
    fn reports_errors_and_a_dead_process() {
        let mut p = sh(r#"read -r line; echo '{"error": "no voice"}'"#).unwrap();
        assert!(matches!(p.phonemize("x"), Err(Error::Phonemizer(m)) if m == "no voice"));
        assert!(p.phonemize("x").is_err());
        assert!(ProcessPhonemizer::spawn(Path::new("/nonexistent/phonemizer"), &[]).is_err());
    }
}

//! The backup voice process. The supervisor's stdin/stdout contract is the same for both kits
//! (server/kafkatts/piper_proc.py). Only the shell has the model. Phonemization stays in its own
//! process. Neither the HTTP listener nor the bridge needs to know which kit is installed.

mod hurry;

use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak, mpsc};

use serde::Deserialize;
use serde_json::{Value, json};

use super::frames::{END, MAX_FRAME_SAMPLES, SAMPLE_RATE, frames, pcm16};

/// The private --piper argument confirms the installed voice. Always open the
/// path built from the running exe, never a relative path or a caller's alias.
pub fn installed_model(exe: &Path, supplied: &Path) -> Result<PathBuf, String> {
    let root = exe
        .parent()
        .filter(|dir| dir.is_absolute())
        .ok_or("missing app folder")?;
    let folder = root.join("piper");
    let model = folder.join(crate::install::names::PIPER_VOICE);
    if !supplied.is_absolute()
        || !supplied
            .to_str()
            .zip(model.to_str())
            .is_some_and(|(given, installed)| crate::install::rules::same_place(given, installed))
    {
        return Err("expected the backup voice from this install".into());
    }
    // Check the directory first, before walking down into it. Both files
    // are supplied by the kit, including the settings the model reads first.
    let file = |path: &Path| path.symlink_metadata().is_ok_and(|m| m.is_file());
    if !folder.symlink_metadata().is_ok_and(|m| m.is_dir())
        || !file(&model)
        || !file(&model.with_extension("onnx.json"))
    {
        return Err("the installed backup voice or its settings are missing or linked".into());
    }
    Ok(model)
}

/// One worker owns a model and its phoneme helper, and says one line at a time.
pub trait Speaker {
    fn sentences(&mut self, text: &str) -> Result<Vec<String>, String>;
    fn say(&mut self, phones: &str, speed: f64) -> Result<Vec<f32>, String>;
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Request {
    Cancel {
        cancel: u64,
    },
    Speak {
        id: u64,
        text: String,
        #[serde(default)]
        speed: Option<f64>,
        #[serde(default)]
        hurry: bool,
    },
}

struct Line {
    text: String,
    speed: f64,
    hurry: bool,
    cancelled: Arc<AtomicBool>,
}

/// The supervisor sends one line, possibly its cancellation, then waits for a result. Register
/// each id *before* queueing it so a cancellation on the next read cannot race the model thread.
fn receive(mut input: impl BufRead, send: mpsc::SyncSender<Line>) -> io::Result<()> {
    const LIMIT: u64 = 64 * 1024;
    let mut bytes = Vec::new();
    let mut active: Vec<(u64, Weak<AtomicBool>)> = Vec::new();
    loop {
        bytes.clear();
        let size = input.by_ref().take(LIMIT + 1).read_until(b'\n', &mut bytes)?;
        if size == 0 {
            return Ok(());
        }
        if size as u64 > LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "backup voice request too long",
            ));
        }
        let Ok(request) = serde_json::from_slice::<Request>(&bytes) else {
            continue;
        };
        active.retain(|(_, flag)| flag.strong_count() != 0);
        match request {
            Request::Cancel { cancel } => {
                for (id, flag) in &active {
                    if *id == cancel
                        && let Some(cancelled) = flag.upgrade()
                    {
                        cancelled.store(true, Ordering::Release);
                    }
                }
            }
            Request::Speak { id, text, speed, hurry } => {
                let cancelled = Arc::new(AtomicBool::new(false));
                active.push((id, Arc::downgrade(&cancelled)));
                let speed = speed.filter(|&speed| speed != 0.0).unwrap_or(1.0).clamp(0.4, 2.5);
                if send
                    .send(Line {
                        text,
                        speed,
                        hurry,
                        cancelled,
                    })
                    .is_err()
                {
                    return Ok(());
                }
            }
        }
    }
}

fn message(out: &mut impl Write, body: Value) -> io::Result<()> {
    let bytes = body.to_string();
    let length = u32::try_from(bytes.len()).map_err(|_| io::Error::other("backup voice reply too long"))?;
    out.write_all(&length.to_le_bytes())?;
    out.write_all(bytes.as_bytes())?;
    out.flush()
}

enum Failure {
    Cancelled,
    Voice(String),
    Output(io::Error),
}

// Bound even a faulty decoder's silent prefix by the bridge's default six
// seconds of PCM. Each recorded frame accounts for at least one sample.
const MAX_LEADING_SILENCE: u64 = 6 * SAMPLE_RATE as u64;

fn speak(speaker: &mut impl Speaker, line: &Line, out: &mut impl Write) -> Result<u64, Failure> {
    let check = || {
        if line.cancelled.load(Ordering::Acquire) {
            Err(Failure::Cancelled)
        } else {
            Ok(())
        }
    };
    let (head, tail) = if line.hurry {
        hurry::split(&line.text)
    } else {
        (&line.text[..], None)
    };
    let mut send = |pcm: &[i16]| {
        check()?;
        out.write_all(&frames(pcm)).map_err(Failure::Output)?;
        out.flush().map_err(Failure::Output)
    };
    // The bridge commits to this voice on the first sample, even a zero.
    // For words and numbers, keep only the lengths of initial silent frames
    // until real PCM follows. A line without words may intentionally be empty.
    let mut needs_sound = line.text.chars().any(char::is_alphanumeric);
    let mut pauses = Vec::new();
    let mut samples = 0;
    for part in [Some(head), tail].into_iter().flatten() {
        check()?;
        for phones in speaker.sentences(part).map_err(Failure::Voice)? {
            check()?;
            if phones.is_empty() {
                continue;
            }
            let audio = speaker.say(&phones, line.speed).map_err(Failure::Voice)?;
            for piece in audio.chunks(MAX_FRAME_SAMPLES) {
                let pcm = pcm16(piece);
                samples += piece.len() as u64;
                if needs_sound {
                    if pcm.iter().all(|&s| s == 0) {
                        check()?;
                        if samples > MAX_LEADING_SILENCE {
                            return Err(Failure::Voice("the backup voice gave only silence".into()));
                        }
                        pauses.push(pcm.len());
                        continue;
                    }
                    needs_sound = false;
                    for &len in &pauses {
                        send(&vec![0; len])?;
                    }
                }
                send(&pcm)?;
            }
        }
    }
    check()?;
    if needs_sound {
        return Err(Failure::Voice("the backup voice made no sound".into()));
    }
    Ok(samples)
}

fn warm(speaker: &mut impl Speaker) -> Result<(), String> {
    let line = Line {
        text: "Ready.".into(),
        speed: 1.0,
        hurry: false,
        cancelled: Arc::new(AtomicBool::new(false)),
    };
    match speak(speaker, &line, &mut io::sink()) {
        Ok(n) if n > 0 => Ok(()),
        Err(Failure::Voice(why)) => Err(why),
        _ => Err("the backup voice made no sound while loading".into()),
    }
}

/// Say the warm-up line before announcing readiness. A voice error ends one line with a
/// status after its zero-length frame. An output error means that the supervisor has gone.
pub fn serve<S: Speaker>(
    input: impl BufRead + Send + 'static,
    mut out: impl Write,
    load: impl FnOnce() -> Result<S, String>,
) -> io::Result<()> {
    let mut speaker = match load().and_then(|mut s| {
        warm(&mut s)?;
        Ok(s)
    }) {
        Ok(speaker) => speaker,
        Err(why) => {
            message(&mut out, json!({"state": "error", "error": why}))?;
            return Err(io::Error::other(why));
        }
    };
    let (send, lines) = mpsc::sync_channel(1);
    let reader = std::thread::Builder::new()
        .name("backup-stdin".into())
        .spawn(move || receive(input, send))?;
    message(&mut out, json!({"state": "ready"}))?;
    for line in lines {
        let status = match speak(&mut speaker, &line, &mut out) {
            Ok(n) => json!({"ok": true, "samples": n}),
            Err(Failure::Cancelled) => json!({"ok": false, "cancelled": true}),
            Err(Failure::Voice(why)) => json!({"ok": false, "error": why}),
            Err(Failure::Output(e)) => return Err(e),
        };
        out.write_all(&END)?;
        message(&mut out, status)?;
    }
    reader.join().map_err(|_| io::Error::other("backup input stopped"))?
}

#[cfg(test)]
mod tests;

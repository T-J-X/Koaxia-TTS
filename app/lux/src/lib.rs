//! LuxTTS in-process: the distilled 4-step ZipVoice and its 24 kHz Vocos head, run through ONNX Runtime.
//!
//! This is the Rust side of `server/kafkatts/luxtts.py`. The graphs come from `tools/export_luxtts_onnx.py`
//! (text encoder, one flow-matching step, Vocos up to the complex spectrum); this crate runs the 4-step
//! anchored Euler loop, the inverse STFT and the reference clip's mel features itself, with the same numbers
//! as the PyTorch path (`tests/parity.rs`).
//!
//! Phonemes come from outside: espeak-ng is GPL-3.0 and never linked here. [`phonemize::ProcessPhonemizer`]
//! asks a separate process (the kit's piper espeak, `server/kafkatts/phonemize_stdio.py`).
//!
//! The hook for the supervisor: [`LuxEngine::load_with_text`] once (and drop it to unload), then
//! [`LuxEngine::say`] per line, which returns 24 kHz mono `f32` samples; [`onnx_status`] for `GET /models`.

pub mod card;
pub mod clauses;
pub mod config;
pub mod dsp;
pub mod engine;
pub mod noise;
pub mod phonemize;
pub mod solver;
pub mod tokens;

pub use card::Card;
pub use config::{LuxConfig, OnnxStatus, onnx_status};
pub use engine::{Device, EngineOptions, LuxEngine, Provider, Synthesis};
pub use phonemize::{Phonemizer, ProcessPhonemizer};

use std::fmt;

/// What went wrong, in words a log line can carry.
#[derive(Debug)]
pub enum Error {
    /// A file could not be read or written.
    Io(String, std::io::Error),
    /// A model folder, clip or answer was not in the expected form.
    Format(String),
    /// ONNX Runtime refused or failed.
    Runtime(String),
    /// The phonemizer process failed.
    Phonemizer(String),
    /// The line has no word in it that this voice can say.
    NothingToSay,
    /// The line was told to stop before it was done.
    Stopped,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(what, e) => write!(f, "{what}: {e}"),
            Error::Format(m) => write!(f, "{m}"),
            Error::Runtime(m) => write!(f, "ONNX Runtime: {m}"),
            Error::Phonemizer(m) => write!(f, "phonemizer: {m}"),
            Error::NothingToSay => write!(f, "nothing to say in this line"),
            Error::Stopped => write!(f, "stopped"),
        }
    }
}

impl std::error::Error for Error {}

impl From<ort::Error> for Error {
    fn from(e: ort::Error) -> Self {
        Error::Runtime(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn read_file(path: &std::path::Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| Error::Io(format!("cannot read {}", path.display()), e))
}

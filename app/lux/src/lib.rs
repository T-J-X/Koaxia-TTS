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
//! [`backup`] runs the separate CPU backup model through the same runtime loader.
//!
//! The hook for the supervisor: [`LuxEngine::load_with_text`] once (and drop it to unload), then
//! [`LuxEngine::say`] per line, which returns 24 kHz mono `f32` samples; [`onnx_status`] for `GET /models`.

pub mod backup;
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
    /// The graphics card is gone from under the engine: its driver restarted, or the card was reset or taken away.
    /// Nothing loaded on it works again. Loading once more may, after every engine on that card has been dropped:
    /// Windows gives no new device while the lost one is held.
    CardLost(String),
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
            Error::CardLost(m) => write!(f, "the graphics card was lost: {m}"),
            Error::Phonemizer(m) => write!(f, "phonemizer: {m}"),
            Error::NothingToSay => write!(f, "nothing to say in this line"),
            Error::Stopped => write!(f, "stopped"),
        }
    }
}

impl std::error::Error for Error {}

impl From<ort::Error> for Error {
    fn from(e: ort::Error) -> Self {
        failure(&e.to_string())
    }
}

/// DXGI's answers for a removed, hung or reset device and for a driver that failed; then CUDA's for no device left, and
/// for a failure after which its process can do nothing more on the card.
const LOST: [&str; 8] = [
    "887A0005",
    "887A0006",
    "887A0007",
    "887A0020",
    "CUDA failure 46:",
    "CUDA failure 700:",
    "CUDA failure 719:",
    "CUDA failure 999:",
];

/// What ONNX Runtime says of a failed call. It has only the text for it. A CUDA failure carries the PC's own name,
/// which does not belong in a log that a player may send.
fn failure(said: &str) -> Error {
    let mut said = said.to_string();
    if let Some(at) = said.find("hostname=") {
        let end = said[at..].find(" ;").map_or(said.len(), |n| at + n);
        said.replace_range(at..end, "hostname=-");
    }
    if LOST.iter().any(|sign| said.contains(sign)) {
        Error::CardLost(said)
    } else {
        Error::Runtime(said)
    }
}

/// A file as an error may name it: without its folder, which can hold the player's name.
pub(crate) fn file_name(path: &std::path::Path) -> std::borrow::Cow<'_, str> {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()
}

/// [`failure`] for a graph that did not load, by the file's name alone: ONNX Runtime writes the whole path.
fn load_failure(path: &std::path::Path, said: &str) -> Error {
    let name = file_name(path);
    failure(&format!("{name}: {}", said.replace(&*path.to_string_lossy(), &name)))
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn read_file(path: &std::path::Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| Error::Io(format!("cannot read {}", path.display()), e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_card_is_told_from_any_other_failure() {
        let dml = "Non-zero status code returned while running DmlFusedNode: Exception(3) tid(1a2c) 887A0005 The GPU device instance has been suspended.";
        assert!(matches!(failure(dml), Error::CardLost(_)));
        let cuda = "CUDA failure 719: unspecified launch failure ; GPU=0 ; hostname=SOMEONES-PC ; file=x.cc ; line=9";
        let Error::CardLost(said) = failure(cuda) else {
            panic!("a CUDA process that can do nothing more")
        };
        assert!(!said.contains("SOMEONES") && said.contains("; file=x.cc"), "{said}");
        // The card can go while a graph is loading too; then only the file is named.
        let path = std::path::Path::new("/home/someone/voice/t2s.onnx");
        let Error::CardLost(said) = load_failure(path, "Load model from /home/someone/voice/t2s.onnx failed: 887A0005")
        else {
            panic!("a card lost while loading")
        };
        assert_eq!(said, "t2s.onnx: Load model from t2s.onnx failed: 887A0005");
        // Out of memory, and a shape it cannot take: the card is still there.
        for other in [
            "CUDA failure 2: out of memory ; GPU=0 ; hostname=X",
            "8007000E Not enough memory",
            "Got invalid dimensions",
        ] {
            assert!(matches!(failure(other), Error::Runtime(_)), "{other}");
        }
    }
}

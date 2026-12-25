//! GPT-SoVITS v2 Pro in-process: the text-to-semantic GPT, the SoVITS decoder and the reference encoders,
//! run through ONNX Runtime, with upstream's English front end ported to Rust. No Python and no GPL code.
//!
//! The graphs come from `tools/export_sovits_onnx.py`; ONNX Runtime is loaded by `kafka_lux`'s loader (one
//! per process for every in-process engine). See `docs/R6_SOVITS_ONNX.md`.

pub mod config;
pub mod dsp;
pub mod engine;
pub mod gpt;
pub mod pick;
pub mod sampler;
pub mod stop;
pub mod text;
pub mod voice;

pub use config::{SovitsConfig, onnx_status};
pub use engine::{FIRST_CHUNK, Faster, Fragment, Settings, SovitsEngine, Synthesis};
pub use kafka_lux::{Card, Device, EngineOptions, Error, Provider, Result};
pub use pick::{Picked, Refused, Way, pick};
pub use sampler::Sampling;
pub use stop::Stop;
pub use text::Split;
pub use voice::{Timbre, Voice};

/// A file as an error may name it. Its folder stays out: these errors reach the app's window and logs, and the path
/// of a voice holds the player's name.
pub(crate) fn name_of(path: &std::path::Path) -> std::borrow::Cow<'_, str> {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()
}

pub(crate) fn read_file(path: &std::path::Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| Error::Io(format!("cannot read {}", name_of(path)), e))
}

pub(crate) fn read_text(path: &std::path::Path) -> Result<String> {
    String::from_utf8(read_file(path)?).map_err(|_| Error::Format(format!("{} is not UTF-8", name_of(path))))
}

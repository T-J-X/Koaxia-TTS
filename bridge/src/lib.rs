//! Kafka TTS bridge: a Windows SAPI 5 voice engine (an in-process COM server) that speaks with the
//! fine-tuned Qwen3-TTS model running in the local server (server/), so World of Warcraft's text
//! to speech and the Spoken Players addon can use it like any installed voice.
//!
//! The platform-independent parts (the server protocol, SAPI fragment handling, resampling) are
//! tested on any OS; the COM engine itself builds only for Windows.

pub mod client;
pub mod log;
pub mod parts;
pub mod resample;

#[cfg(windows)]
mod engine;
#[cfg(windows)]
mod exports;
#[cfg(windows)]
mod fallback;
#[cfg(windows)]
mod owner;
#[cfg(windows)]
mod pipe;

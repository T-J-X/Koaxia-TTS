//! The supervisor in Rust (`Koaxia TTS.exe --server`): a port of `server/kafkatts/supervisor.py` and what it
//! uses. It owns the port (127.0.0.1:41729), speaks with Kafka's Piper voice (in a process of its own) whenever
//! the model worker cannot, and runs the Python model worker (`kafka_server.py --worker`) in a child process
//! that it starts again when it stops. The HTTP API is the Python supervisor's, byte for byte where it can be.

pub mod backup;
pub mod cli;
pub mod engines;
pub mod frames;
pub mod guard;
pub mod hardware;
pub mod hf_http;
pub(crate) mod hooks;
pub mod http;
pub mod load_tries;
pub mod log;
pub mod models;
pub mod phoneme_client;
pub mod phrase_cache;
pub mod piper;
pub mod proc;
pub mod pyjson;
mod relay;
pub mod run;
pub mod settings;
pub mod shm;
pub mod stretch;
pub mod supervisor;
pub mod textnorm;
pub mod timings;
pub mod tuning;
pub mod voice_worker;
pub mod voices;
pub mod worker;

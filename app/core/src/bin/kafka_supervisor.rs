//! The supervisor alone, without the app: what `Koaxia TTS.exe --server` runs (`kafka_app_core::server`), and with
//! `--voice-worker` the process that speaks for it, with a voice that only hums.
//! Built for the server tests (`server/tests/supervisors.py`), on Linux too, where the app itself is not built.

use kafka_app_core::launch::VOICE_WORKER_ARG;
use kafka_app_core::server::{run, voice_worker};

fn main() {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    std::process::exit(match args.split_first() {
        Some((first, rest)) if first == VOICE_WORKER_ARG => voice_worker::main(rest, Box::new(voice_worker::hum)),
        // No engine here: a folder with the two files of a finished voice will do.
        _ => run::main(args, |folder| folder.join("voice.json").is_file()),
    });
}

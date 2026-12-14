//! The supervisor alone, without the app: what `True Kafka TTS.exe --server` runs (`kafka_app_core::server`).
//! Built for the server tests (`server/tests/supervisors.py`), on Linux too, where the app itself is not built.

fn main() {
    std::process::exit(kafka_app_core::server::run::main(
        std::env::args_os()
            .skip(1)
            .map(|a| a.to_string_lossy().into_owned())
            .collect(),
    ));
}

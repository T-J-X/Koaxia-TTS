//! Which of the player's own voices this build can speak with, for the server's list (`app/core` has no ONNX Runtime).

use std::path::Path;

pub fn whole(folder: &Path) -> bool {
    let status = kafka_sovits::onnx_status(folder);
    status.ready && status.voice_file
}

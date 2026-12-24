//! Which of the player's own voices this build can speak with, for the server's list (`app/core` has no ONNX Runtime).

use std::path::Path;

pub fn whole(folder: &Path) -> bool {
    // A test build's voice that hums instead of speaking (server/tests/test_own_voices.py) holds no model.
    #[cfg(feature = "test-hooks")]
    if folder.join("hums").is_file() {
        return true;
    }
    let status = kafka_sovits::onnx_status(folder);
    status.ready && status.voice_file
}

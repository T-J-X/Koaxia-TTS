// SPDX-License-Identifier: GPL-3.0-or-later
//! server/kafkatts/phonemize_stdio.py plus one IPA string per sentence.

mod data;
mod espeak;

use espeak::English;
use serde_json::{Value, json};
use std::fs::File;
use std::io::{self, BufRead, Read, Write};

const MAX_LINE: usize = 64 * 1024;

fn answer(line: &[u8], engine: &mut Result<English, &'static str>) -> Value {
    let Ok(request) = serde_json::from_slice::<Value>(line) else {
        return json!({"id": null, "error": "Invalid JSON"});
    };
    let Some(id) = request.get("id").and_then(Value::as_u64) else {
        return json!({"id": null, "error": "Expected a numeric id"});
    };
    let Some(text) = request.get("text").and_then(Value::as_str) else {
        return json!({"id": id, "error": "Expected text as a string"});
    };
    match engine.as_mut().map_err(|err| *err).and_then(|e| e.sentences(text)) {
        Ok(sentences) => json!({"id": id, "phonemes": sentences.concat(), "sentences": sentences}),
        Err(reason) => json!({"id": id, "error": reason}),
    }
}

fn serve(mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let mut engine = English::load();
    let mut line = Vec::new();
    loop {
        line.clear();
        if input.by_ref().take(MAX_LINE as u64 + 1).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        let line = line.strip_suffix(b"\n").unwrap_or(&line);
        let reply = if line.len() > MAX_LINE {
            input.skip_until(b'\n')?;
            json!({"id": null, "error": "Request too long"})
        } else if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        } else {
            answer(line, &mut engine)
        };
        serde_json::to_writer(&mut output, &reply)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
}

// Reserve a private copy of the pipe. Even a printf inside C must not put
// diagnostics in a reply. The parent need not provide a stderr handle.
fn replies() -> io::Result<File> {
    #[cfg(unix)]
    let (pipe, sink) = {
        use std::os::fd::AsFd;
        (io::stdout().as_fd().try_clone_to_owned()?, c"/dev/null")
    };
    #[cfg(windows)]
    let (pipe, sink) = {
        use std::os::windows::io::AsHandle;
        (io::stdout().as_handle().try_clone_to_owned()?, c"NUL")
    };

    // SAFETY: the sink name is a static C string. O_WRONLY needs no mode.
    let fd = unsafe { libc::open(sink.as_ptr(), libc::O_WRONLY) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fd is open. Replace only the C runtime's stdout, before any
    // library call or other thread can use it. The reply pipe has its own handle.
    let status = unsafe { libc::dup2(fd, 1) };
    // SAFETY: fd is owned here. dup2 does not consume it.
    unsafe { libc::close(fd) };
    if status < 0 {
        return Err(io::Error::other("Could not isolate standard output"));
    }
    Ok(pipe.into())
}

fn main() -> io::Result<()> {
    let output = replies()?;
    serve(io::stdin().lock(), io::BufWriter::new(output))
}

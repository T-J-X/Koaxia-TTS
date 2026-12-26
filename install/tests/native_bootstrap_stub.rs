//! Stand in for setup in a temporary kit. Record the launcher's arguments and return a cancellation.

use std::{env, fs, io, process::ExitCode};

fn main() -> io::Result<ExitCode> {
    let seen = env::current_exe()?.with_file_name("seen.txt");
    let arguments = env::args().skip(1).collect::<Vec<_>>().join("\n");
    fs::write(seen, arguments)?;
    Ok(ExitCode::from(3))
}

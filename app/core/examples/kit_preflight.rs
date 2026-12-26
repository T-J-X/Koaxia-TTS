//! Run the real installer's read-only checks against the archives the builder
//! produced. No Windows registration, downloads or installation are involved.

use kafka_app_core::install::native::{self, Problem};
use std::path::{Path, PathBuf};

fn check(kit: &Path, previous: Option<&Path>) -> Result<(), String> {
    let checked = native::preflight(kit, previous.unwrap_or(kit), previous.is_some()).map_err(|error| match error {
        Problem::Bad(message) => message,
        Problem::Full(message) => format!("Full kit required. {message}"),
    })?;
    let kind = if checked.small { "small update" } else { "full kit" };
    println!(
        "Installer verified {} files for the {kind}. Allow {} GiB for setup.",
        checked.parts.len(),
        checked.space_gb()
    );
    Ok(())
}

fn main() -> Result<(), String> {
    let paths: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    match paths.as_slice() {
        [full] => check(full, None),
        [full, small] => {
            check(full, None)?;
            // The two reusable directories have identical paths in the full
            // kit and in a real installation. No second copy of the models.
            check(small, Some(full))
        }
        _ => Err("Pass the unpacked full kit folder and optionally the unpacked small update folder.".into()),
    }
}

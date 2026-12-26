//! R3, the installer in the exe: the Windows side of [`crate::install`]. `sys` (registry, files that never
//! follow a link, permissions), `com` (scheduled tasks, shortcuts), `sign` (the voice's signature).

pub mod com;
pub mod console;
pub mod fetch;
pub mod procs;
pub mod python;
pub mod run;
pub mod setup;
pub mod sign;
#[cfg(feature = "test-hooks")]
pub mod step;
pub mod steps;
pub mod sys;
pub mod watched;

/// Static imports and later loads come from `System32` only: the installer may run from a folder the player can
/// write (`%LOCALAPPDATA%\KafkaKit`, the deferred item of PR #57), where a planted DLL must never load into the
/// elevated process. Called first thing in `--install`, `--uninstall`, `--update` and `--install-step`; the release exe is
/// also linked with `/DEPENDENTLOADFLAG:0x800` (`app/shell/build.rs`) for the imports resolved before `main`.
pub fn harden_dll_search() {
    use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories};
    // SAFETY: a process-wide setting with a valid flag.
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
}

/// `--install`, `--uninstall`, `--update` or (test build) `--install-step`: runs it and returns the exit code; `None` when the
/// command line asks for none of them (the app itself runs).
pub fn main(args: &[String]) -> Option<i32> {
    use crate::install::options::{self, Command};
    let first = args.first()?;
    #[cfg(feature = "test-hooks")]
    if first == options::STEP_ARG {
        harden_dll_search();
        return Some(step::run(&args[1..]));
    }
    if ![options::INSTALL_ARG, options::UNINSTALL_ARG, options::UPDATE_ARG].contains(&first.as_str()) {
        return None;
    }
    harden_dll_search();
    let code = match options::parse(args) {
        Ok(Some(Command::Install(o))) => run::install(&o),
        Ok(Some(Command::Uninstall(o))) => run::uninstall(&o),
        Ok(Some(Command::Update(o))) => fetch::main(&o),
        Ok(None) => return None,
        // The updater has no window, and the app waits for it to end
        Err(_) if first == options::UPDATE_ARG => options::EXIT_FAILED,
        // (the window says that it stopped)
        Err(_) if args.iter().any(|a| a == crate::setup::choices::WINDOW_ARG) => options::EXIT_FAILED,
        Err(why) => {
            console::open("Koaxia TTS by TJX");
            console::say(console::Tone::Red, &format!("  {why}"));
            if !args.iter().any(|a| a == "--yes") {
                console::pause("Press Enter to close this window");
            }
            options::EXIT_FAILED
        }
    };
    console::close();
    Some(code)
}

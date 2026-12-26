//! R3: the installer in the exe. `Koaxia TTS.exe --install --kit <dir>` does what `install/install.ps1` does
//! (the clean reinstall, the files, signing, the Python runtime, the tasks, the SAPI voice, the checks, the
//! voice test), `--uninstall` what `install/uninstall.ps1` does, and the app's Download update fetches and
//! checks the kit itself before it starts `--install`: no PowerShell. Only the first install's one-liner,
//! `get-kafka.ps1`, stays PowerShell (the only thing a stock PC can start from a line pasted in).
//!
//! The setting `InstallerEngine` (`HKCU`, then `HKLM` `SOFTWARE\KafkaTTS`; `ps` by default, `rust`) chooses
//! which installer runs, until the owner's live check. Each PowerShell step, the Rust function that does it and
//! its test are listed in `docs/R3_INSTALLER.md`.
//!
//! This module holds what needs no Windows (names, the command line, the rules and decisions, the update's
//! download plan), tested on Linux; [`crate::win::install`] reads the facts and does the work.

pub mod alpha;
pub mod fetch;
pub mod folder;
pub mod names;
pub mod native;
pub mod old_scripts;
pub mod options;
pub mod ours;
pub mod replace;
pub mod rules;

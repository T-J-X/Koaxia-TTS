//! The installer's window (`Koaxia TTS.exe --setup`, docs/REDESIGN.md section 12): what it needs that needs no Windows.
//!
//! Two processes, so that nothing on screen runs as administrator. The window (the kit's own exe, as the player) asks the
//! questions, starts the installer (`--install`, as administrator) and shows how far it is; the installer writes that to
//! one small file in a folder only administrators can change ([`progress`]). The window sends one thing back: cancel.
//!
//! [`probes`] is what it says of this PC, [`choices`] its command line and the player's answers, and [`session`] what it
//! shows from then on. The
//! Windows side is `win::setup`, the window itself `app/shell/src/setup.rs` with `app/ui/installer.html`.

pub mod choices;
pub mod probes;
pub mod progress;
pub mod session;

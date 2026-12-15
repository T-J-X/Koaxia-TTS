//! R3, the installer in the exe: the Windows side of [`crate::install`]. `sys` (registry, files that never
//! follow a link, permissions), `com` (scheduled tasks, shortcuts), `sign` (the voice's signature).

pub mod com;
pub mod sign;
pub mod sys;
pub mod console;
pub mod procs;
pub mod python;
pub mod steps;
pub mod run;

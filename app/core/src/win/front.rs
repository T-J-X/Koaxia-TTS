//! Which window is in front, and giving that place to the app (docs/R3_INSTALLER.md, "One window in front at the end").
//! Windows lets a program take the foreground only when the one that has it says so. At the end of an install that is
//! the installer's window: it says so, starts the app and goes. A game in front keeps its place: nothing here takes it
//! unless the player pressed for it.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use windows_sys::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, GetForegroundWindow, GetWindowThreadProcessId, SW_SHOWMINNOACTIVE, ShowWindow,
};

use super::process;
use crate::wow;

/// How often the foreground is looked at while the app comes up.
const LOOK: Duration = Duration::from_millis(100);
/// The app's argument that starts it by the clock, with no window (the tray task's).
const MINIMIZED_ARG: &str = "--minimized";

/// How the app came up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    /// Its window is in front.
    InFront,
    /// It was started, and its window was not in front within the wait.
    Started,
    /// The game is in front and keeps its place: the app is by the clock.
    ByTheClock,
}

impl Opened {
    /// For the log.
    pub fn says(self) -> &'static str {
        match self {
            Opened::InFront => "Koaxia TTS is in front",
            Opened::Started => "Koaxia TTS was started; its window was not in front in time",
            Opened::ByTheClock => "World of Warcraft is in front: Koaxia TTS is by the clock",
        }
    }
}

/// The process whose window is in front. `None`: no window is (a locked PC, a window that is just closing).
pub fn foreground_pid() -> Option<u32> {
    let mut pid = 0u32;
    // SAFETY: both calls only ask; `pid` outlives the call that writes it, and a window that has gone leaves it 0.
    unsafe {
        let window = GetForegroundWindow();
        if window.is_null() {
            return None;
        }
        GetWindowThreadProcessId(window, &mut pid);
    }
    (pid != 0).then_some(pid)
}

/// The file name of the program whose window is in front, and its process.
fn front_program() -> Option<process::ProcessEntry> {
    let pid = foreground_pid()?;
    process::list().into_iter().find(|p| p.pid == pid)
}

/// World of Warcraft is in front: the player is in the game.
pub fn game_in_front() -> bool {
    if test_game_in_front() {
        return true;
    }
    front_program().is_some_and(|p| wow::is_wow_exe(&p.name))
}

/// Test builds only: `KAFKA_APP_TEST_GAME_IN_FRONT` names a file, and while it is there the game counts as in front (a
/// test has no game, and a CI desktop gives the foreground to nobody on request).
#[cfg(feature = "test-hooks")]
fn test_game_in_front() -> bool {
    std::env::var_os("KAFKA_APP_TEST_GAME_IN_FRONT").is_some_and(|file| Path::new(&file).exists())
}

#[cfg(not(feature = "test-hooks"))]
fn test_game_in_front() -> bool {
    false
}

/// Any program may take the foreground, until the player's next key or click. Windows hears this only from the program
/// that has the foreground: `false` from any other.
pub fn let_others_forward() -> bool {
    // SAFETY: takes this constant or a process id, and changes nothing but who may take the foreground.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) != 0 }
}

/// Shows a window of this process without taking the foreground: minimised, in the taskbar.
pub fn show_behind(hwnd: isize) {
    // SAFETY: the caller's own window; a handle that has gone does nothing.
    unsafe {
        ShowWindow(hwnd as _, SW_SHOWMINNOACTIVE);
    }
}

/// Opens the app `exe` and gives its window the foreground, when this process has it to give. The app that runs
/// already (by the clock) shows its window when it is started again. `asked`: the player pressed for it. Else a game in
/// front keeps its place, and the app is started by the clock, which does nothing to one that runs. Waits at most `wait`
/// for the app's window to be in front: whoever goes away after this leaves it there.
pub fn open_app(exe: &Path, asked: bool, wait: Duration) -> io::Result<Opened> {
    let start = |minimized: bool| {
        let mut app = std::process::Command::new(exe);
        if minimized {
            app.arg(MINIMIZED_ARG);
        }
        app.current_dir(exe.parent().unwrap_or(Path::new(r"C:\")))
            .spawn()
            .map(drop)
    };
    if !asked && game_in_front() {
        start(true)?;
        return Ok(Opened::ByTheClock);
    }
    let _ = let_others_forward();
    start(false)?;
    let me = std::process::id();
    let name = exe.file_name().map(|n| n.to_string_lossy().to_lowercase());
    let until = Instant::now() + wait;
    loop {
        let front = front_program().filter(|p| p.pid != me);
        if front.is_some_and(|p| Some(p.name.to_lowercase()) == name) {
            return Ok(Opened::InFront);
        }
        if Instant::now() >= until {
            return Ok(Opened::Started);
        }
        std::thread::sleep(LOOK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_foreground_is_asked_without_changing_it() {
        // (a CI desktop may have no window in front at all: both answers are right, and neither call may fail)
        let before = foreground_pid();
        let _ = game_in_front();
        assert_eq!(before.is_some(), foreground_pid().is_some());
    }

    #[test]
    fn a_program_that_is_not_there_is_an_error_and_nothing_is_waited_for() {
        let nowhere = std::env::temp_dir().join("kafka-front-test-nothing-here.exe");
        let began = Instant::now();
        assert!(open_app(&nowhere, true, Duration::from_secs(30)).is_err());
        assert!(began.elapsed() < Duration::from_secs(10));
    }
}

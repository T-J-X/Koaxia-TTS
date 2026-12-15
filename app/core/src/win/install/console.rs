//! What the player sees while the exe installs: a console window with the installer's steps (the exe has no
//! console of its own, so one is made), its questions, and the same lines in the installer's log
//! (`%ProgramData%\KafkaTTS\install-live.log`, a folder only administrators may change: the elevated installer
//! writes nothing in folders the player can write).

use std::fs::File;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::Mutex;

use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AllocConsole, AttachConsole, CONSOLE_MODE, ENABLE_PROCESSED_OUTPUT,
    ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle, STD_OUTPUT_HANDLE, SetConsoleMode,
    SetConsoleTitleW,
};
use windows::core::HSTRING;

use crate::install::names::INSTALL_LOG;

static LOG: Mutex<Option<File>> = Mutex::new(None);

/// The installer's log file (made admin-only first).
pub fn log_path() -> PathBuf {
    PathBuf::from(super::sys::program_data())
        .join("KafkaTTS")
        .join(INSTALL_LOG)
}

/// A console for this process: its parent's when it was started from one, else a new window. Colours on.
pub fn open(title: &str) {
    // SAFETY: plain console calls on this process.
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS).is_err() {
            let _ = AllocConsole();
        }
        let _ = SetConsoleTitleW(&HSTRING::from(title));
        if let Ok(out) = GetStdHandle(STD_OUTPUT_HANDLE) {
            let mut mode = CONSOLE_MODE::default();
            if GetConsoleMode(out, &mut mode).is_ok() {
                let _ = SetConsoleMode(out, mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            }
        }
    }
}

/// Starts the installer's log (once this installer holds the install mutex: a second start never wipes the running
/// one's log). Its folder is made admin-only first.
pub fn start_log() {
    let path = log_path();
    if let Some(dir) = path.parent()
        && super::sys::admin_data_folder(dir)
    {
        let _ = std::fs::remove_file(&path);
        if let Ok(f) = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)
            && let Ok(mut log) = LOG.lock()
        {
            *log = Some(f);
        }
    }
}

/// Sets the console window's title.
pub fn title(text: &str) {
    // SAFETY: a plain console call.
    unsafe {
        let _ = SetConsoleTitleW(&HSTRING::from(text));
    }
}

/// Colours, as the PowerShell installer's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Gray,
    Cyan,
    Green,
    Yellow,
    Red,
    Magenta,
}

impl Tone {
    fn ansi(self) -> &'static str {
        match self {
            Tone::Plain => "",
            Tone::Gray => "\x1b[90m",
            Tone::Cyan => "\x1b[96m",
            Tone::Green => "\x1b[92m",
            Tone::Yellow => "\x1b[93m",
            Tone::Red => "\x1b[91m",
            Tone::Magenta => "\x1b[95m",
        }
    }
}

/// One line on the console and in the log. Control characters in it go (text from a server answer or a file must
/// not drive the console).
pub fn say(tone: Tone, text: &str) {
    let clean: String = text.chars().filter(|c| !c.is_control() || *c == '\t').collect();
    let text = clean.as_str();
    let mut out = std::io::stdout();
    let _ = if tone == Tone::Plain {
        writeln!(out, "{text}")
    } else {
        writeln!(out, "{}{text}\x1b[0m", tone.ansi())
    };
    let _ = out.flush();
    if let Ok(mut log) = LOG.lock()
        && let Some(f) = log.as_mut()
    {
        let _ = writeln!(f, "{} {text}", crate::paths::log_stamp());
    }
}

pub fn line(text: &str) {
    say(Tone::Plain, &format!("  {text}"));
}

pub fn warn(text: &str) {
    say(Tone::Yellow, &format!("  WARNING: {text}"));
}

/// A step header (`Write-GlitchStep`).
pub fn step(index: usize, total: usize, title: &str) {
    say(Tone::Magenta, "");
    say(Tone::Magenta, &format!("  [{index}/{total}] {title}"));
    say(Tone::Magenta, &format!("  {}", "-".repeat(72)));
}

/// A boxed block of lines (`Write-GlitchBox`).
pub fn boxed(title: &str, lines: &[String], tone: Tone) {
    say(tone, &format!("  +{}+", "=".repeat(72)));
    say(tone, &format!("  |  :: {:<66}|", title));
    say(tone, &format!("  +{}+", "-".repeat(72)));
    for l in lines {
        let t: String = l.chars().take(68).collect();
        say(tone, &format!("  |  {t:<68}|"));
    }
    say(tone, &format!("  +{}+", "=".repeat(72)));
}

/// Asks a question on the console; the answer upper-cased, or `default` for an empty line (or no console).
pub fn ask(prompt: &str, valid: &[&str], default: &str) -> String {
    loop {
        print!("  {prompt} [{default}]: ");
        let _ = std::io::stdout().flush();
        let mut answer = String::new();
        if std::io::stdin().lock().read_line(&mut answer).unwrap_or(0) == 0 {
            return default.to_string();
        }
        let a = answer.trim().to_uppercase();
        if a.is_empty() {
            return default.to_string();
        }
        if valid.iter().any(|v| v.eq_ignore_ascii_case(&a)) {
            return a;
        }
    }
}

/// Waits for Enter (after a stop, so the red text can be read before the window closes).
pub fn pause(prompt: &str) {
    print!("  {prompt}");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    let _ = std::io::stdin().lock().read_line(&mut s);
}

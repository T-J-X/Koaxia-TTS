//! The window's command line, and the player's answers as the installer gets them.
//!
//! The answers are asked for here and decided there: the installer cleans every value again and looks at the folder with
//! its own rules, so nothing in this file keeps anything safe. It only spares the player a No.

use std::path::Path;

use serde::Serialize;

use super::progress::is_run;
use crate::install::folder::{path_root, trim_dir};
use crate::install::names::INSTALL_DIR_NAME;
use crate::install::native;
use crate::install::options::INSTALL_ARG;
use crate::install::rules::clean_arg;

/// The argument that runs the exe as the installer's window (as the player, never as administrator).
pub const SETUP_ARG: &str = "--setup";
/// The installer's switch that says a window is watching, with the install's name ([`is_run`]).
pub const WINDOW_ARG: &str = "--window";
/// The window's switch that says the installer runs already: the updater, an administrator, has started it.
pub const WATCH_ARG: &str = "--watch";
/// In a kit whose exe has the window: get-kafka.ps1 on `main` and the updater serve kits of every age.
pub const SETUP_MARK: &str = r"install\setup-window.txt";

/// `--setup`'s options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupOptions {
    /// The unpacked kit, whose own exe this is.
    pub kit: String,
    /// It is a fast update.
    pub fast: bool,
    /// An update from the app: the install that runs already. Nothing is asked.
    pub watch: Option<String>,
}

/// The unpacked kit controls the setup window, even on a first install or an upgrade from Alpha.
/// This is for display only. The installer checks the kit independently when it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Alpha { fast: bool },
    Native { need_gb: Option<u64> },
}

impl Layout {
    pub fn is_native(self) -> bool {
        matches!(self, Self::Native { .. })
    }
}

impl SetupOptions {
    /// Read once from the unpacked folder named by `--kit`.
    pub fn layout(&self) -> Layout {
        let kit = Path::new(&self.kit);
        if kit.join(native::PARTS).try_exists().unwrap_or(true) {
            Layout::Native {
                need_gb: native::space_gb(kit, self.fast),
            }
        } else {
            Layout::Alpha { fast: self.fast }
        }
    }
}

/// Reads `--setup ...` (the arguments after the exe's name). `None` when it is something else.
pub fn parse(args: &[String]) -> Option<Result<SetupOptions, String>> {
    let (first, rest) = args.split_first()?;
    (first == SETUP_ARG).then(|| parse_setup(rest))
}

fn parse_setup(rest: &[String]) -> Result<SetupOptions, String> {
    let mut o = SetupOptions {
        kit: String::new(),
        fast: false,
        watch: None,
    };
    let mut args = rest.iter();
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{a} needs a value"));
        match a.as_str() {
            "--kit" => o.kit = clean_arg(value()?),
            "--fast-update" => o.fast = true,
            WATCH_ARG => {
                let run = value()?;
                if !is_run(run) {
                    return Err(format!("{run} is not an install's name"));
                }
                o.watch = Some(run.clone());
            }
            other => return Err(format!("{SETUP_ARG} does not take {other}")),
        }
    }
    if o.kit.is_empty() {
        return Err(format!("{SETUP_ARG} needs --kit <the unpacked kit's folder>"));
    }
    Ok(o)
}

/// What the app starts a kit's window with, for the install called `run` that the updater has started.
pub fn watch_args(kit: &str, fast: bool, run: &str) -> Vec<String> {
    let mut a = vec![SETUP_ARG, "--kit", kit, WATCH_ARG, run];
    if fast {
        a.push("--fast-update");
    }
    a.into_iter().map(str::to_string).collect()
}

/// The three questions of the Setup screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answers {
    pub dir: String,
    pub name: String,
    pub start_with_windows: bool,
}

/// The installer's arguments, as one line for Windows: it asks nothing more, and a window watches the install called
/// `run`. Without answers (an update) the folder, the name and the logon start stay as they are.
pub fn install_params(kit: &str, fast: bool, run: &str, answers: Option<&Answers>) -> String {
    let mut line = format!("{INSTALL_ARG} --kit {} --no-questions {WINDOW_ARG} {run}", quoted(kit));
    if fast {
        line.push_str(" --fast-update");
    }
    if let Some(a) = answers {
        line.push_str(&format!(" --install-dir {}", quoted(&a.dir)));
        let name = crate::health::clean_player_name(&a.name);
        line.push_str(&format!(" --player-name {}", quoted(&name)));
        line.push_str(if a.start_with_windows {
            " --start-with-windows"
        } else {
            " --no-task"
        });
    }
    line
}

/// The installer's arguments without a window: it opens a console and asks there, as when it is started by hand.
pub fn console_params(kit: &str, fast: bool) -> String {
    let fast = if fast { " --fast-update" } else { "" };
    format!("{INSTALL_ARG} --kit {}{fast}", quoted(kit))
}

/// A value in quotes that it cannot get out of: no quote in it, and no `\` at its end, which would keep the closing one
/// from closing. The installer's own [`clean_arg`] leaves the same.
fn quoted(value: &str) -> String {
    let value: String = value.chars().filter(|c| *c != '"' && !c.is_control()).collect();
    format!("\"{}\"", value.trim_end_matches('\\'))
}

/// The folder an install goes into when the player picks `picked`: one of its own inside it, unless that is one already
/// (`a_kits`: Koaxia TTS is in it).
pub fn install_folder_in(picked: &str, a_kits: bool) -> String {
    let picked = picked.trim();
    let dir = trim_dir(picked);
    let name = dir.rsplit('\\').next().unwrap_or("");
    if a_kits || name.eq_ignore_ascii_case(INSTALL_DIR_NAME) {
        return dir;
    }
    format!(r"{}\{INSTALL_DIR_NAME}", dir.trim_end_matches('\\'))
}

/// The install folder as the Setup screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Folder {
    pub path: String,
    /// "200 GB free on C:"; empty when the disk does not say.
    pub free: String,
    /// The install can go there.
    pub ok: bool,
    /// Why it cannot, and what to do.
    pub why: String,
}

/// `problem`: what the folder's rules say against it. `free_gb`: `None` when the disk cannot be read.
pub fn folder(path: &str, problem: Option<&str>, free_gb: Option<u64>, need_gb: u64) -> Folder {
    let root = path_root(path);
    let disk = root.trim_end_matches('\\');
    let why = match (problem, free_gb) {
        (Some(problem), _) => format!("This folder {problem}. Choose another."),
        (None, None) => format!("{disk} can't be read. Choose another drive."),
        (None, Some(gb)) if gb < need_gb => {
            format!("{disk} has {gb} GB free and Koaxia TTS needs about {need_gb} GB. Choose another drive.")
        }
        _ => String::new(),
    };
    Folder {
        path: path.to_string(),
        free: free_gb.map(|gb| format!("{gb} GB free on {disk}")).unwrap_or_default(),
        ok: why.is_empty(),
        why,
    }
}

/// A drive with room for it, offered when the folder's own has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Drive {
    /// "D:"
    pub name: String,
    pub free_gb: u64,
    /// The folder the install would go into.
    pub path: String,
}

/// Of the fixed drives (`D:\` and its free GB), those with the room, the emptiest first; at most three.
pub fn drives_with_room(drives: &[(String, u64)], need_gb: u64) -> Vec<Drive> {
    let mut fit: Vec<Drive> = drives
        .iter()
        .filter(|(_, free)| *free >= need_gb)
        .map(|(root, free)| Drive {
            name: root.trim_end_matches('\\').to_string(),
            free_gb: *free,
            path: install_folder_in(root, false),
        })
        .collect();
    fit.sort_by(|a, b| b.free_gb.cmp(&a.free_gb).then(a.name.cmp(&b.name)));
    fit.truncate(3);
    fit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::options::Command;

    const RUN: &str = "abc12345";

    fn args(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_string).collect()
    }

    /// The arguments in a line, as Windows cuts it: spaces apart, quotes round a value, `\` before a quote keeps it.
    fn cut(line: &str) -> Vec<String> {
        let (mut out, mut now, mut inside, mut some) = (Vec::new(), String::new(), false, false);
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' if chars.peek() == Some(&'"') => {
                    chars.next();
                    now.push('"');
                }
                '"' => (inside, some) = (!inside, true),
                ' ' if !inside => {
                    if some || !now.is_empty() {
                        out.push(std::mem::take(&mut now));
                    }
                    some = false;
                }
                c => now.push(c),
            }
        }
        if some || !now.is_empty() {
            out.push(now);
        }
        out
    }

    #[test]
    fn the_unpacking_folder_decides_the_window_even_before_setup_or_on_watch() {
        let kit = std::env::temp_dir().join(format!("koaxia-setup-layout-{}", std::process::id()));
        std::fs::create_dir(&kit).unwrap();
        let path = kit.to_str().unwrap();
        let first = parse(&[SETUP_ARG.into(), "--kit".into(), path.into()])
            .unwrap()
            .unwrap();
        let watch = parse(&watch_args(path, true, RUN)).unwrap().unwrap();
        assert_eq!(first.layout(), Layout::Alpha { fast: false });
        assert_eq!(watch.layout(), Layout::Alpha { fast: true });
        // An unreadable inventory gets no space estimate. It must not show the Alpha instructions.
        std::fs::write(kit.join(native::PARTS), "incomplete").unwrap();
        assert_eq!(first.layout(), Layout::Native { need_gb: None });
        assert_eq!(watch.layout(), first.layout());
        std::fs::remove_file(kit.join(native::PARTS)).unwrap();
        std::fs::remove_dir(kit).unwrap();
    }

    #[test]
    fn the_windows_command_line() {
        assert_eq!(parse(&args("--minimized")), None);
        assert_eq!(parse(&[]), None);
        let first = parse(&args(r"--setup --kit D:\Kafka\kit --fast-update"))
            .unwrap()
            .unwrap();
        assert_eq!(
            (first.kit.as_str(), first.fast, first.watch),
            (r"D:\Kafka\kit", true, None)
        );
        for bad in [
            "--setup",
            "--setup --kit",
            "--setup --kit k --watch",
            r"--setup --kit k --watch ..\x12345",
            "--setup --kit k --install-dir x",
        ] {
            assert!(parse(&args(bad)).unwrap().is_err(), "{bad}");
        }
        for fast in [true, false] {
            let kit = r"C:\ProgramData\KafkaTTS\update\kit\kit-v0.14.0-1";
            let o = parse(&watch_args(kit, fast, RUN)).unwrap().unwrap();
            assert_eq!((o.kit.as_str(), o.fast, o.watch.as_deref()), (kit, fast, Some(RUN)));
        }
    }

    #[test]
    fn the_answers_reach_the_installer_whole() {
        let line = |dir: &str, name: &str, start| {
            let a = Answers {
                dir: dir.into(),
                name: name.into(),
                start_with_windows: start,
            };
            cut(&install_params(r"C:\Kits & co\kit [1]\", false, RUN, Some(&a)))
        };
        assert_eq!(
            line(r"D:\Games\Koaxia TTS", "Thrall", true),
            [
                "--install",
                "--kit",
                r"C:\Kits & co\kit [1]",
                "--no-questions",
                "--window",
                RUN,
                "--install-dir",
                r"D:\Games\Koaxia TTS",
                "--player-name",
                "Thrall",
                "--start-with-windows"
            ]
        );
        // An empty name is an answer too: none
        let none = line(r"D:\x", "", false);
        assert_eq!(none[8..], ["--player-name", "", "--no-task"]);
        // Nothing typed becomes a switch of its own
        for bad in [r#"D:\x" --yes ""#, "D:\\x\\\" --yes \\", "D:\\x\n--yes"] {
            let l = line(bad, r#"a" --port 1 ""#, true);
            assert_eq!(l.len(), 11, "{l:?}");
            assert!(l[7].starts_with(r"D:\x"));
        }
    }

    #[test]
    fn without_a_window_the_console_installer_runs() {
        let l = cut(&console_params(r"C:\Kits & co\kit\", true));
        let Ok(Some(Command::Install(o))) = crate::install::options::parse(&l) else {
            panic!("{l:?}")
        };
        assert!(o.kit == r"C:\Kits & co\kit" && o.skip_python && !o.unattended, "{o:?}");
        assert_eq!(cut(&console_params("k", false)), ["--install", "--kit", "k"]);
    }

    #[test]
    fn an_update_asks_and_changes_nothing() {
        let l = cut(&install_params(r"C:\k", true, RUN, None));
        assert_eq!(
            l,
            [
                "--install",
                "--kit",
                r"C:\k",
                "--no-questions",
                "--window",
                RUN,
                "--fast-update"
            ]
        );
    }

    #[test]
    fn a_picked_folder_gets_one_of_its_own() {
        assert_eq!(install_folder_in(r"D:\", false), r"D:\Koaxia TTS");
        assert_eq!(install_folder_in(r"D:", false), r"D:\Koaxia TTS");
        assert_eq!(install_folder_in(r"D:\Games\", false), r"D:\Games\Koaxia TTS");
        assert_eq!(install_folder_in(r"D:\Games\koaxia tts", false), r"D:\Games\koaxia tts");
        assert_eq!(install_folder_in(r"D:\MyVoice", true), r"D:\MyVoice");
    }

    #[test]
    fn the_folder_line_says_why_not() {
        let dir = r"C:\Program Files\Koaxia TTS";
        let ok = folder(dir, None, Some(200), 13);
        assert!(ok.ok && ok.why.is_empty());
        assert_eq!(ok.free, "200 GB free on C:");
        let full = folder(dir, None, Some(6), 13);
        assert!(!full.ok);
        assert_eq!(
            full.why,
            "C: has 6 GB free and Koaxia TTS needs about 13 GB. Choose another drive."
        );
        assert!(folder(dir, None, Some(13), 13).ok);
        assert!(!folder(r"X:\y", None, None, 13).ok);
        let bad = folder(r"D:\", Some("is a drive's root"), Some(900), 13);
        assert_eq!(bad.why, "This folder is a drive's root. Choose another.");
    }

    #[test]
    fn drives_with_the_room_are_offered() {
        let drives =
            [("C:\\", 6), ("D:\\", 340), ("E:\\", 900), ("F:\\", 13), ("G:\\", 20)].map(|(r, g)| (r.to_string(), g));
        let offered = drives_with_room(&drives, 13);
        let names: Vec<_> = offered.iter().map(|d| (d.name.as_str(), d.free_gb)).collect();
        assert_eq!(names, [("E:", 900), ("D:", 340), ("G:", 20)]);
        assert_eq!(offered[0].path, r"E:\Koaxia TTS");
        assert!(drives_with_room(&drives, 1000).is_empty());
    }
}

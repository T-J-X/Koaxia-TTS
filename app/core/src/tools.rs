//! The kit's own tools the app starts: Kafka Doctor, the Voice console, the logs folder and Simulate WoW
//! (the Health tab), and Notepad on the lexicon (the WoW tab). Each starts what the WPF buttons start
//! (`install/helper-ui.ps1`, the `Tool*Btn` and `LexiconBtn` handlers), from the install folder. This module
//! says what to run; the shell runs it.

pub mod diagnostics;

use std::path::{Path, PathBuf};

use crate::install::folder::same_dir;
use crate::paths;

/// A tool of the Health tab, by the name the page uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Doctor,
    Console,
    Logs,
    Simulate,
}

impl Tool {
    pub fn parse(name: &str) -> Option<Tool> {
        Some(match name {
            "doctor" => Tool::Doctor,
            "console" => Tool::Console,
            "logs" => Tool::Logs,
            "simulate" => Tool::Simulate,
            _ => return None,
        })
    }

    /// A native kit uses its own executable. Explorer still opens the logs folder.
    pub fn native_arg(self) -> Option<&'static str> {
        match self {
            Tool::Doctor => Some("--doctor"),
            Tool::Console => Some("--test-voice"),
            Tool::Simulate => Some("--simulate-wow"),
            Tool::Logs => None,
        }
    }

    pub fn native_launch(self, exe: &Path) -> Option<Launch> {
        Some(Launch {
            program: exe.to_path_buf(),
            args: vec![self.native_arg()?.to_string()],
            dir: exe.parent().map(Path::to_path_buf),
            console: false,
            quote_args: false,
        })
    }

    /// The kit file it runs (none for the logs folder).
    pub fn file(self) -> Option<&'static str> {
        match self {
            Tool::Doctor => Some("Kafka Doctor.cmd"),
            Tool::Console => Some("Test Kafka Voice.cmd"),
            Tool::Simulate => Some("simulate-wow.ps1"),
            Tool::Logs => None,
        }
    }

    /// The tool's name in a sentence ("Kafka Doctor started").
    pub fn title(self) -> &'static str {
        match self {
            Tool::Doctor => "Kafka Doctor",
            Tool::Console => "The voice console",
            Tool::Logs => "The logs folder",
            Tool::Simulate => "Simulate WoW",
        }
    }
}

/// What to start: a program, its arguments, the folder it starts in, whether it gets a console window of
/// its own (the console tools; Notepad and Explorer have their own windows), and whether each argument is
/// passed in double quotes as it is (a path for Explorer or Notepad, which split an unquoted one at a comma;
/// Windows paths hold no double quote).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub dir: Option<PathBuf>,
    pub console: bool,
    pub quote_args: bool,
}

/// The folder the kit's files are in, for an app in `exe_dir`: that folder (the install folder); or, for an app
/// run in place from an unpacked kit (`<kit>\app\Koaxia TTS.exe`, alone in `app\`), the kit's folder above it.
/// Never the folder above an install: only administrators may change an install folder, but anyone may often add
/// files beside it (a custom folder on `D:\`), and what is found here is run. A folder that has the server or
/// `kit-version.txt` in it, or that cannot be read, is an install, whatever its name.
pub fn kit_root(exe_dir: &Path) -> &Path {
    let there = |name: &str| exe_dir.join(name).try_exists().unwrap_or(true);
    let in_a_kit = exe_dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("app"))
        && !there("server")
        && !there("kit-version.txt");
    exe_dir.parent().filter(|_| in_a_kit).unwrap_or(exe_dir)
}

/// Where a kit file may be: the kit's folder ([`kit_root`]), then `install\` in it (an unpacked kit).
pub fn kit_file_candidates(exe_dir: &Path, name: &str) -> Vec<PathBuf> {
    let root = kit_root(exe_dir);
    vec![root.join(name), root.join("install").join(name)]
}

/// Where the lexicon may be: `server\lexicon.txt` in the kit's folder ([`kit_root`]).
pub fn lexicon_candidates(exe_dir: &Path) -> Vec<PathBuf> {
    vec![kit_root(exe_dir).join("server").join(paths::LEXICON)]
}

/// Windows' own programs, by full path under `%SystemRoot%` (never a `PATH` lookup).
fn system_program(system_root: &Path, rel: &[&str]) -> PathBuf {
    rel.iter().fold(system_root.to_path_buf(), |p, part| p.join(part))
}

/// What a tool starts. `found` is the first of a file's candidates that exists (the shell checks the disk);
/// `voice` is the Kafka voice's name, for Simulate WoW.
pub fn tool_launch(
    tool: Tool,
    found: Option<PathBuf>,
    data_dir: &Path,
    voice: &str,
    system_root: &Path,
) -> Result<Launch, String> {
    if tool == Tool::Logs {
        return Ok(Launch {
            program: system_program(system_root, &["explorer.exe"]),
            args: vec![data_dir.to_string_lossy().into_owned()],
            dir: None,
            console: false,
            quote_args: true,
        });
    }
    let name = tool.file().unwrap_or_default();
    let file = found.ok_or_else(|| format!("{name} is missing: install Koaxia TTS again"))?;
    let dir = file.parent().map(Path::to_path_buf);
    Ok(match tool {
        // A .cmd runs through cmd.exe (the standard library quotes its path for it), in its own folder.
        Tool::Doctor | Tool::Console => Launch {
            program: file,
            args: vec![],
            dir,
            console: true,
            quote_args: false,
        },
        _ => Launch {
            program: system_program(
                system_root,
                &["System32", "WindowsPowerShell", "v1.0", "powershell.exe"],
            ),
            args: [
                "-NoExit",
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &file.to_string_lossy(),
                "-Voice",
                voice,
            ]
            .map(String::from)
            .to_vec(),
            dir,
            console: true,
            quote_args: false,
        },
    })
}

/// Notepad on the lexicon (`found`: the first of [`lexicon_candidates`] that exists).
pub fn lexicon_launch(found: Option<PathBuf>, system_root: &Path) -> Result<Launch, String> {
    let file = found.ok_or("lexicon.txt is missing: install Koaxia TTS again")?;
    Ok(Launch {
        program: system_program(system_root, &["System32", "notepad.exe"]),
        args: vec![file.to_string_lossy().into_owned()],
        dir: None,
        console: false,
        quote_args: true,
    })
}

/// Whether Edit lexicon needs Notepad as administrator: `file` is the `server\lexicon.txt` of the installed kit, and
/// the player's account may not write it. The installer lets only administrators change the install folder, so an
/// ordinary Notepad opened the file and then could not save it. `installed` is the folder the installer registered,
/// where only administrators can write: a copy of the app in any other folder never asks for more rights.
pub fn lexicon_needs_admin(installed: Option<&Path>, file: &Path) -> bool {
    let is_file = |dir: &Path| {
        let own = dir.join("server").join(paths::LEXICON);
        same_dir(&own.to_string_lossy(), &file.to_string_lossy())
    };
    installed.is_some_and(is_file) && write_refused(file)
}

/// Whether Windows refuses this account the right to write `file` (which is opened, never changed). A file that is
/// gone, or that another program holds, is no matter of rights.
fn write_refused(file: &Path) -> bool {
    let opened = std::fs::OpenOptions::new().write(true).open(file);
    matches!(opened, Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied)
}

/// `%SystemRoot%`, or `C:\Windows` when it is not set.
pub fn system_root() -> PathBuf {
    std::env::var_os("SystemRoot")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        PathBuf::from("Windows")
    }

    #[test]
    fn tools_by_name() {
        for (name, tool) in [
            ("doctor", Tool::Doctor),
            ("console", Tool::Console),
            ("logs", Tool::Logs),
            ("simulate", Tool::Simulate),
        ] {
            assert_eq!(Tool::parse(name), Some(tool));
        }
        assert_eq!(Tool::parse("Doctor"), None);
        assert_eq!(Tool::parse("cmd"), None);
        assert_eq!(Tool::Doctor.file(), Some("Kafka Doctor.cmd"));
        assert_eq!(Tool::Console.file(), Some("Test Kafka Voice.cmd"));
        assert_eq!(Tool::Simulate.file(), Some("simulate-wow.ps1"));
        assert_eq!(Tool::Logs.file(), None);
    }

    /// A planted file beside the install folder is never a candidate.
    #[test]
    fn an_installed_apps_kit_files_are_only_in_its_own_folder() {
        for name in ["KafkaTTS", "Koaxia TTS", "release"] {
            let dir = Path::new("D").join(name);
            assert_eq!(kit_root(&dir), dir);
            assert_eq!(
                kit_file_candidates(&dir, "Kafka Doctor.cmd"),
                [
                    dir.join("Kafka Doctor.cmd"),
                    dir.join("install").join("Kafka Doctor.cmd")
                ]
            );
            assert_eq!(lexicon_candidates(&dir), [dir.join("server").join("lexicon.txt")]);
        }
    }

    #[test]
    fn an_app_run_in_place_from_a_kit_finds_the_kits_files() {
        let kit = Path::new("KafkaTTS_update");
        for name in ["app", "App"] {
            let dir = kit.join(name);
            assert_eq!(kit_root(&dir), kit);
            assert_eq!(
                kit_file_candidates(&dir, "tutorial.html"),
                [kit.join("tutorial.html"), kit.join("install").join("tutorial.html")]
            );
            assert_eq!(lexicon_candidates(&dir), [kit.join("server").join("lexicon.txt")]);
        }
    }

    /// An install in a folder the player named `app` is an install.
    #[test]
    fn an_install_folder_named_app_never_looks_beside_it() {
        let root = std::env::temp_dir().join(format!("kafka-tools-{}", std::process::id()));
        for (i, mark) in ["server", "kit-version.txt"].into_iter().enumerate() {
            let dir = root.join(i.to_string()).join("app");
            std::fs::create_dir_all(dir.join(mark)).unwrap();
            assert_eq!(kit_root(&dir), dir, "{mark}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_cmd_tools_run_in_their_own_folder_with_a_console() {
        let file = Path::new("kit").join("Kafka Doctor.cmd");
        let launch = tool_launch(Tool::Doctor, Some(file.clone()), Path::new("data"), "V", &root()).unwrap();
        assert_eq!(
            launch,
            Launch {
                program: file,
                args: vec![],
                dir: Some(PathBuf::from("kit")),
                console: true,
                quote_args: false,
            }
        );
        let missing = tool_launch(Tool::Console, None, Path::new("data"), "V", &root()).unwrap_err();
        assert_eq!(missing, "Test Kafka Voice.cmd is missing: install Koaxia TTS again");
    }

    #[test]
    fn simulate_wow_names_the_voice() {
        let file = Path::new("kit").join("simulate-wow.ps1");
        let launch = tool_launch(
            Tool::Simulate,
            Some(file.clone()),
            Path::new("data"),
            "Spoken Players Kafka",
            &root(),
        )
        .unwrap();
        assert_eq!(
            launch.program,
            root()
                .join("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe")
        );
        assert_eq!(
            launch.args,
            [
                "-NoExit",
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &file.to_string_lossy(),
                "-Voice",
                "Spoken Players Kafka"
            ]
        );
        assert!(launch.console);
        assert_eq!(launch.dir, Some(PathBuf::from("kit")));
    }

    #[test]
    fn the_logs_open_in_explorer() {
        let data = Path::new("Local").join("KafkaTTS");
        let launch = tool_launch(Tool::Logs, None, &data, "V", &root()).unwrap();
        assert_eq!(launch.program, root().join("explorer.exe"));
        assert_eq!(launch.args, [data.to_string_lossy()]);
        assert!(!launch.console);
        assert!(launch.quote_args);
    }

    #[test]
    fn the_lexicon_opens_in_notepad() {
        let lex = Path::new("kit").join("server").join("lexicon.txt");
        let launch = lexicon_launch(Some(lex.clone()), &root()).unwrap();
        assert_eq!(launch.program, root().join("System32").join("notepad.exe"));
        assert_eq!(launch.args, [lex.to_string_lossy()]);
        assert_eq!(
            lexicon_launch(None, &root()).unwrap_err(),
            "lexicon.txt is missing: install Koaxia TTS again"
        );
    }

    #[test]
    fn notepad_is_administrator_only_for_the_installed_lexicon_the_player_may_not_write() {
        let dir = std::env::temp_dir().join(format!("kafka-lexicon-{}", std::process::id()));
        let (kit, copy) = (dir.join("kit"), dir.join("copy"));
        let [own, elsewhere] = [&kit, &copy].map(|d| lexicon_candidates(d)[0].clone());
        assert!(!lexicon_needs_admin(Some(&kit), &own), "no such file");
        for file in [&own, &elsewhere] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "brb = be right back\n").unwrap();
        }
        assert!(!lexicon_needs_admin(Some(&kit), &own), "the player may write it");
        assert_eq!(
            std::fs::read_to_string(&own).unwrap(),
            "brb = be right back\n",
            "only looked at"
        );

        // Read-only stands in for a folder only administrators may change: the same refusal, here for every account
        // on Windows, and on Linux for all but root.
        read_only(&own, true);
        read_only(&elsewhere, true);
        let refused = std::fs::OpenOptions::new().write(true).open(&own).is_err();
        assert!(refused || cfg!(unix), "Windows refuses to write a read-only file");
        assert_eq!(lexicon_needs_admin(Some(&kit), &own), refused);
        let again = PathBuf::from(format!("{}{}", kit.display(), std::path::MAIN_SEPARATOR));
        assert_eq!(
            lexicon_needs_admin(Some(&again), &own),
            refused,
            "the same folder, written another way"
        );
        assert!(
            !lexicon_needs_admin(Some(&kit), &elsewhere),
            "a copy of the app elsewhere"
        );
        assert!(!lexicon_needs_admin(None, &own), "nothing is installed");
        read_only(&own, false);
        read_only(&elsewhere, false);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn read_only(file: &Path, on: bool) {
        let mut rights = std::fs::metadata(file).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)] // a file of this test's own, removed next
        rights.set_readonly(on);
        std::fs::set_permissions(file, rights).unwrap();
    }
}

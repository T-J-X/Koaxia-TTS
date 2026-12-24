//! The installer's command line: `Koaxia TTS.exe --install --kit <dir> [options]`, `Koaxia TTS.exe
//! --uninstall [--keep-files]` and `Koaxia TTS.exe --update [--channel <c>] [--owner <pid>]`, and the setting that
//! chooses which installer runs (`InstallerEngine`). `--install`'s options are install.ps1's parameters; every value
//! that comes from outside is cleaned as `New-InstallerStartInfo` cleans it (no quote, no switch-like start).

use super::names::DEFAULT_VOICE_NAME;
use super::rules::clean_arg;
use crate::setup::choices::WINDOW_ARG;
use crate::update::Channel;

/// The argument that runs the exe as the installer (elevated).
pub const INSTALL_ARG: &str = "--install";
/// The argument that runs the exe as the uninstaller (elevated).
pub const UNINSTALL_ARG: &str = "--uninstall";
/// The argument that runs the exe as the updater (elevated): it downloads and checks the newest kit in a folder only
/// administrators can change, then starts that kit's installer.
pub const UPDATE_ARG: &str = "--update";
/// A test build's single step (`--install-step <step> ...`, the `test-hooks` feature only).
pub const STEP_ARG: &str = "--install-step";
/// Exit codes: done, failed, the player cancelled before anything changed.
pub const EXIT_OK: i32 = 0;
pub const EXIT_FAILED: i32 = 1;
pub const EXIT_CANCELLED: i32 = 3;
/// The updater: another one is downloading on this PC. The installer with a window: another one is installing.
pub const EXIT_BUSY: i32 = 4;
/// A fast update cannot keep this PC's Python environment: nothing was changed, and the full kit installs.
pub const EXIT_FULL_KIT: i32 = 5;
/// The updater, and the installer with a window: its folder cannot be made one that only administrators can change (then
/// it has nowhere to say so).
pub const EXIT_NO_FOLDER: i32 = 6;
/// The voice test spoke with the Piper backup (the real voice was not ready in time): installed, with a note.
pub const EXIT_PIPER_ONLY: i32 = 0;

/// Which installer runs updates and installs (`InstallerEngine`, HKCU then HKLM `SOFTWARE\KafkaTTS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    /// `install.ps1` (the default until the owner's live check).
    PowerShell,
    /// This exe's `--install`.
    Rust,
}

impl Engine {
    /// `rust` (trimmed, any case) is Rust; anything else, or nothing, is PowerShell.
    pub fn parse(text: Option<&str>) -> Engine {
        match text {
            Some(t) if t.trim().eq_ignore_ascii_case("rust") => Engine::Rust,
            _ => Engine::PowerShell,
        }
    }

    /// The first of the player's and the PC's values that is set decides (as `ServerEngine` is read).
    pub fn from_values(user: Option<&str>, machine: Option<&str>) -> Engine {
        let set = |v: &Option<&str>| v.is_some_and(|t| !t.trim().is_empty());
        Engine::parse(if set(&user) { user } else { machine })
    }
}

/// `--install`'s options (install.ps1's parameters).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOptions {
    /// The unpacked kit (its `kit-manifest.txt`, `install\`, `app\`, `server\`...). Required.
    pub kit: String,
    pub install_dir: Option<String>,
    pub voice_name: String,
    /// `None`: keep the saved name.
    pub player_name: Option<String>,
    pub user: Option<String>,
    pub checkpoint: Option<String>,
    pub ref_audio: Option<String>,
    pub ref_text: Option<String>,
    pub speaker: String,
    pub port: u16,
    pub python: Option<String>,
    /// Keep the venv as it is (a fast update).
    pub skip_python: bool,
    pub standard: bool,
    /// The app does not start with Windows (no logon task).
    pub no_task: bool,
    /// It does. With neither, it stays as it was (a new install starts it).
    pub start_with_windows: bool,
    /// No questions (the update, CI).
    pub yes: bool,
    /// Nobody watches (`--yes` itself, not the update's `--fast-update` or `--no-questions`): a stop does not wait for
    /// Enter.
    pub unattended: bool,
    /// Only the checks that come before anything is changed, without a window: whether the install can go ahead.
    pub check: bool,
    /// Do not start the server and speak the test line at the end.
    pub no_voice_test: bool,
    /// Do not open the app at the end (tests).
    pub no_launch: bool,
    /// The install's name when a window watches it (`setup/progress.rs`): there is no console then, and no question.
    pub window: Option<String>,
}

impl Default for InstallOptions {
    fn default() -> InstallOptions {
        InstallOptions {
            kit: String::new(),
            install_dir: None,
            voice_name: DEFAULT_VOICE_NAME.into(),
            player_name: None,
            user: None,
            checkpoint: None,
            ref_audio: None,
            ref_text: None,
            speaker: "kafka".into(),
            port: 41729,
            python: None,
            skip_python: false,
            standard: false,
            no_task: false,
            start_with_windows: false,
            yes: false,
            unattended: false,
            check: false,
            no_voice_test: false,
            no_launch: false,
            window: None,
        }
    }
}

/// `--uninstall`'s options.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UninstallOptions {
    /// Keep the voice's files (the models), as `uninstall.ps1 -KeepFiles`; the program goes anyway.
    pub keep_files: bool,
    pub yes: bool,
}

/// `--update`'s options. It runs as administrator and any program can start it, so there is nothing here that says
/// what to download or where it comes from: only the channel, and the app it stops with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateOptions {
    pub channel: Channel,
    /// The app that asked: when it closes before the installer starts, the download stops (what came down is kept).
    pub owner: Option<u32>,
}

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Install(Box<InstallOptions>),
    Uninstall(UninstallOptions),
    Update(UpdateOptions),
}

/// What the updater starts a kit's own installer with. `check`: only whether it can go ahead ([`why_not`] says why it
/// cannot). The updater of one kit runs the installer of a later one: what is here keeps its meaning.
pub fn installer_args(kit: &str, fast: bool, check: bool) -> Vec<String> {
    let mut a = vec![INSTALL_ARG, "--kit", kit, "--no-questions"];
    if fast {
        a.push("--fast-update");
    }
    if check {
        a.push("--check");
    }
    a.into_iter().map(str::to_string).collect()
}

/// What `--check` puts before the reason it cannot go ahead.
pub const CHECK_SAYS: &str = "cannot install: ";

/// The reason in what `--check` printed.
pub fn why_not(said: &str) -> Option<String> {
    said.lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix(CHECK_SAYS))
        .map(|why| why.trim().to_string())
}

/// `--install`'s options that only a build with the `test-hooks` feature takes. The exe players get runs as
/// administrator at a click, and any program of theirs can start it with a command line of its own: it takes nothing
/// that names a Python to run, a file to copy where everyone can read it, or packages to fetch. install.ps1 has them.
const TEST_BUILD_OPTIONS: [&str; 6] = [
    "--python",
    "--ref-audio",
    "--ref-text",
    "--checkpoint",
    "--speaker",
    "--standard",
];

/// The arguments the app starts the updater with (`owner`: its own process id).
pub fn update_params(channel: Channel, owner: u32) -> String {
    format!("{UPDATE_ARG} --channel {} --owner {owner}", channel.as_str())
}

fn parse_update(rest: &[String]) -> Result<UpdateOptions, String> {
    let mut o = UpdateOptions {
        channel: Channel::Alpha,
        owner: None,
    };
    let mut args = rest.iter();
    while let Some(a) = args.next() {
        let value = args.next().map(String::as_str);
        match (a.as_str(), value) {
            ("--channel", Some("alpha")) => o.channel = Channel::Alpha,
            ("--channel", Some("stable")) => o.channel = Channel::Stable,
            ("--owner", Some(v)) => {
                let pid = v.parse().ok().filter(|p| *p > 0);
                o.owner = Some(pid.ok_or_else(|| format!("--owner {v} is not a process id"))?);
            }
            ("--channel", v) => return Err(format!("--channel is alpha or stable, not {}", v.unwrap_or("nothing"))),
            ("--owner", None) => return Err("--owner needs a value".into()),
            (other, _) => return Err(format!("{UPDATE_ARG} does not take {other}")),
        }
    }
    Ok(o)
}

/// Reads `--install ...`, `--uninstall ...` or `--update ...` (the first argument after the exe). `Ok(None)` when it
/// is none of them (the app itself runs); `Err` names what is wrong.
pub fn parse<I, S>(args: I) -> Result<Option<Command>, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let args: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    let Some(first) = args.first() else { return Ok(None) };
    let rest = &args[1..];
    if first == UNINSTALL_ARG {
        let mut o = UninstallOptions::default();
        for a in rest {
            match a.as_str() {
                "--keep-files" => o.keep_files = true,
                "--yes" => o.yes = true,
                other => return Err(format!("--uninstall does not take {other}")),
            }
        }
        return Ok(Some(Command::Uninstall(o)));
    }
    if first == UPDATE_ARG {
        return parse_update(rest).map(|o| Some(Command::Update(o)));
    }
    if first != INSTALL_ARG {
        return Ok(None);
    }
    let mut o = InstallOptions::default();
    let mut i = 0;
    let value = |i: &mut usize, name: &str| -> Result<String, String> {
        *i += 1;
        let v = rest.get(*i).ok_or_else(|| format!("{name} needs a value"))?;
        let v = clean_arg(v);
        if v.is_empty() {
            return Err(format!("{name} needs a value"));
        }
        Ok(v)
    };
    while i < rest.len() {
        if TEST_BUILD_OPTIONS.contains(&rest[i].as_str()) && !cfg!(feature = "test-hooks") {
            return Err(format!("only a test build takes {} (install.ps1 has it)", rest[i]));
        }
        match rest[i].as_str() {
            "--kit" => o.kit = value(&mut i, "--kit")?,
            "--install-dir" => o.install_dir = Some(value(&mut i, "--install-dir")?),
            "--voice-name" => o.voice_name = value(&mut i, "--voice-name")?,
            "--player-name" => {
                // An empty name is a name (none: Kafka says "Hi there"), so it is read as it is, then cleaned.
                i += 1;
                let v = rest.get(i).ok_or("--player-name needs a value")?;
                o.player_name = Some(crate::health::clean_player_name(&clean_arg(v)));
            }
            "--user" => o.user = Some(value(&mut i, "--user")?),
            "--checkpoint" => o.checkpoint = Some(value(&mut i, "--checkpoint")?),
            "--ref-audio" => o.ref_audio = Some(value(&mut i, "--ref-audio")?),
            "--ref-text" => o.ref_text = Some(value(&mut i, "--ref-text")?),
            "--speaker" => {
                // Goes unquoted into start-server.cmd and the server's task: letters, digits, _ and - only
                let v = value(&mut i, "--speaker")?;
                if !v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
                    return Err(format!(
                        "--speaker {v} is not a speaker's name (letters, digits, _ and - only)"
                    ));
                }
                o.speaker = v;
            }
            "--port" => {
                let v = value(&mut i, "--port")?;
                o.port = v
                    .parse()
                    .ok()
                    .filter(|p| *p > 0)
                    .ok_or_else(|| format!("--port {v} is not a port"))?;
            }
            "--python" => o.python = Some(value(&mut i, "--python")?),
            "--fast-update" => {
                o.skip_python = true;
                o.yes = true;
            }
            "--skip-python" => o.skip_python = true,
            "--no-questions" => o.yes = true,
            "--check" => o.check = true,
            "--standard" => o.standard = true,
            "--no-task" => o.no_task = true,
            "--start-with-windows" => o.start_with_windows = true,
            "--yes" => {
                o.yes = true;
                o.unattended = true;
            }
            "--no-voice-test" => o.no_voice_test = true,
            "--no-launch" => o.no_launch = true,
            WINDOW_ARG => {
                let run = value(&mut i, WINDOW_ARG)?;
                if !crate::setup::progress::is_run(&run) {
                    return Err(format!("{WINDOW_ARG} takes 8 to 32 letters and digits"));
                }
                o.window = Some(run);
                o.yes = true;
            }
            other => return Err(format!("--install does not take {other}")),
        }
        i += 1;
    }
    if o.kit.is_empty() {
        return Err("--install needs --kit <the unpacked kit's folder>".into());
    }
    Ok(Some(Command::Install(Box::new(o))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_choice() {
        assert_eq!(Engine::parse(None), Engine::PowerShell);
        assert_eq!(Engine::parse(Some(" RUST ")), Engine::Rust);
        assert_eq!(Engine::parse(Some("ps")), Engine::PowerShell);
        assert_eq!(Engine::from_values(Some(""), Some("rust")), Engine::Rust);
        assert_eq!(Engine::from_values(Some("ps"), Some("rust")), Engine::PowerShell);
        assert_eq!(Engine::from_values(None, None), Engine::PowerShell);
    }

    #[test]
    fn what_the_window_starts_the_installer_with() {
        use crate::setup::choices::{Answers, install_params};
        // (as Windows splits this line: no value here has a quote or ends in a backslash)
        let split = |line: &str| -> Vec<String> {
            let mut words = Vec::new();
            for (i, part) in line.split('"').enumerate() {
                if i % 2 == 1 {
                    words.push(part.to_string());
                } else {
                    words.extend(part.split_whitespace().map(str::to_string));
                }
            }
            words
        };
        let read = |line: String| match parse(split(&line)) {
            Ok(Some(Command::Install(o))) => *o,
            other => panic!("{line}: {other:?}"),
        };
        let mut answers = Answers {
            dir: r"D:\Games and voices\Koaxia TTS".into(),
            name: "Thrall".into(),
            start_with_windows: true,
        };
        let o = read(install_params(r"C:\k 1", false, "0123456789abcdef", Some(&answers)));
        assert_eq!(
            (o.kit.as_str(), o.window.as_deref()),
            (r"C:\k 1", Some("0123456789abcdef"))
        );
        assert_eq!(o.install_dir.as_deref(), Some(answers.dir.as_str()));
        assert_eq!(o.player_name.as_deref(), Some("Thrall"));
        assert!(o.yes && !o.unattended && !o.skip_python && o.start_with_windows && !o.no_task);
        answers.name.clear();
        answers.start_with_windows = false;
        let o = read(install_params(r"C:\k", true, "0123456789abcdef", Some(&answers)));
        assert_eq!(o.player_name.as_deref(), Some(""));
        assert!(o.skip_python && o.no_task && !o.start_with_windows);
        // Nothing else passes for an install's name
        for run in ["", "short", r"..\..\elsewhere", "0123456789abcde\u{e9}"] {
            assert!(parse(["--install", "--kit", "k", "--window", run]).is_err(), "{run}");
        }
    }

    #[test]
    fn install_options_as_get_kafka_passes_them() {
        let c = parse([
            "--install",
            "--kit",
            r"D:\KafkaKit\kit\KafkaTTS_0.14.0",
            "--fast-update",
        ])
        .unwrap();
        let Some(Command::Install(o)) = c else { panic!("{c:?}") };
        assert_eq!(o.kit, r"D:\KafkaKit\kit\KafkaTTS_0.14.0");
        assert!(o.skip_python && o.yes && !o.no_task);
        assert_eq!(o.voice_name, "Spoken Players Kafka");
        assert_eq!(o.player_name, None);
        assert_eq!(o.port, 41729);
    }

    #[test]
    fn a_stopped_update_stays_on_screen_unless_nobody_is_there() {
        // The app's update asks nothing, but someone pressed the button: a stop must stay readable
        let of = |extra: &[&str]| {
            let mut a = vec!["--install", "--kit", "k"];
            a.extend_from_slice(extra);
            match parse(a).unwrap() {
                Some(Command::Install(o)) => o,
                other => panic!("{other:?}"),
            }
        };
        let update = of(&["--fast-update"]);
        assert!(update.yes && !update.unattended);
        // --yes is for a run nobody watches (get-kafka.ps1's own tests, CI)
        assert!(of(&["--yes"]).unattended);
        assert!(of(&["--fast-update", "--yes"]).unattended);
        assert!(!of(&[]).unattended);
    }

    /// The updater of one kit starts the installer of a later one: these arguments and exit codes stay as they are.
    #[test]
    fn what_the_updater_starts_the_kits_installer_with() {
        let of =
            |fast, check| match parse(installer_args(r"C:\ProgramData\KafkaTTS\update\kit\K", fast, check)).unwrap() {
                Some(Command::Install(o)) => o,
                other => panic!("{other:?}"),
            };
        for fast in [true, false] {
            for check in [true, false] {
                let o = of(fast, check);
                assert_eq!(o.kit, r"C:\ProgramData\KafkaTTS\update\kit\K");
                assert_eq!((o.skip_python, o.check), (fast, check));
                // The player pressed Download update: nothing more to ask, but a stop waits to be read
                assert!(o.yes && !o.unattended);
            }
        }
        assert_eq!((EXIT_OK, EXIT_FAILED, EXIT_CANCELLED, EXIT_FULL_KIT), (0, 1, 3, 5));
    }

    #[test]
    fn a_check_says_why_not_on_its_last_line() {
        let out = format!("  disk: 90 GB free on C:\\\r\n{CHECK_SAYS}no NVIDIA graphics card found\r\n");
        assert_eq!(why_not(&out).as_deref(), Some("no NVIDIA graphics card found"));
        assert_eq!(why_not("  kit complete\r\n"), None);
        assert_eq!(why_not(""), None);
    }

    /// The exe players get runs as administrator at a click, and any program can start it: it takes nothing that names a
    /// Python to run, a file to copy where everyone can read it, or packages to fetch from the internet.
    #[test]
    fn options_that_only_a_test_build_takes() {
        for a in [
            vec!["--python", r"C:\x\python.exe"],
            vec!["--ref-audio", r"C:\x.wav"],
            vec!["--ref-text", r"C:\x.txt"],
            vec!["--checkpoint", r"C:\x"],
            vec!["--speaker", "x"],
            vec!["--standard"],
        ] {
            let line = ["--install", "--kit", "k"].into_iter().chain(a.iter().copied());
            let r = parse(line);
            if cfg!(feature = "test-hooks") {
                assert!(r.is_ok(), "{a:?}");
            } else {
                assert!(r.unwrap_err().contains(a[0]), "{a:?}");
            }
        }
    }

    #[test]
    fn update_options() {
        use crate::update::Channel;
        assert_eq!(
            parse(["--update", "--channel", "stable", "--owner", "4321"]).unwrap(),
            Some(Command::Update(UpdateOptions {
                channel: Channel::Stable,
                owner: Some(4321)
            }))
        );
        assert_eq!(
            parse(["--update"]).unwrap(),
            Some(Command::Update(UpdateOptions {
                channel: Channel::Alpha,
                owner: None
            }))
        );
        // It runs as administrator and any program can start it: nothing that says where to download from, or what
        for bad in ["--kit", "--from", "--tag", "--url", "x"] {
            assert!(parse(["--update", bad, "C:\\x"]).is_err(), "{bad}");
        }
        assert!(parse(["--update", "--channel", "beta"]).is_err());
        assert!(parse(["--update", "--owner", "0"]).is_err());
        assert!(parse(["--update", "--owner", "1 --kit x"]).is_err());
    }

    #[test]
    fn the_app_and_the_updater_agree_on_the_command_line() {
        use crate::update::Channel;
        for channel in [Channel::Alpha, Channel::Stable] {
            let line = update_params(channel, 77);
            let args: Vec<&str> = line.split(' ').collect();
            assert_eq!(
                parse(args).unwrap(),
                Some(Command::Update(UpdateOptions {
                    channel,
                    owner: Some(77)
                }))
            );
        }
    }

    #[test]
    fn values_are_cleaned_and_names_too() {
        let c = parse([
            "--install",
            "--kit",
            "k\\",
            "--player-name",
            "\"{skull}Thrall\"",
            "--voice-name",
            "- -NoTask",
            "--port",
            "5000",
        ])
        .unwrap();
        let Some(Command::Install(o)) = c else { panic!() };
        assert_eq!(o.kit, "k");
        assert_eq!(o.player_name.as_deref(), Some("Thrall"));
        assert_eq!(o.voice_name, "NoTask");
        assert_eq!(o.port, 5000);
        let c = parse(["--install", "--kit", "k", "--player-name", ""]).unwrap();
        assert!(matches!(c, Some(Command::Install(ref o)) if o.player_name.as_deref() == Some("")));
    }

    #[test]
    fn mistakes_are_named() {
        assert!(parse(["--install"]).unwrap_err().contains("--kit"));
        assert!(parse(["--install", "--kit"]).unwrap_err().contains("needs a value"));
        assert!(
            parse(["--install", "--kit", "k", "--port", "x"])
                .unwrap_err()
                .contains("not a port")
        );
        assert!(
            parse(["--install", "--kit", "k", "--calc"])
                .unwrap_err()
                .contains("--calc")
        );
        assert!(parse(["--uninstall", "--x"]).is_err());
        assert_eq!(
            parse(["--uninstall", "--keep-files"]).unwrap(),
            Some(Command::Uninstall(UninstallOptions {
                keep_files: true,
                yes: false
            }))
        );
        assert_eq!(parse(["--minimized"]).unwrap(), None);
        assert_eq!(parse(Vec::<String>::new()).unwrap(), None);
    }
}

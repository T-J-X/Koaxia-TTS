//! The installer's command line: `Koaxia TTS.exe --install --kit <dir> [options]`, `Koaxia TTS.exe
//! --uninstall [--keep-files]` and `Koaxia TTS.exe --update [--channel <c>] [--owner <pid>]`, and the setting that
//! chooses which installer runs (`InstallerEngine`). `--install`'s options are install.ps1's parameters; every value
//! that comes from outside is cleaned as `New-InstallerStartInfo` cleans it (no quote, no switch-like start).

use super::names::DEFAULT_VOICE_NAME;
use super::rules::clean_arg;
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
/// The updater: another one is downloading on this PC.
pub const EXIT_BUSY: i32 = 4;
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
    /// No logon task for the app.
    pub no_task: bool,
    /// No questions (the update, CI).
    pub yes: bool,
    /// Nobody watches (`--yes` itself, not the update's `--fast-update`): a stop does not wait for Enter.
    pub unattended: bool,
    /// Do not start the server and speak the test line at the end.
    pub no_voice_test: bool,
    /// Do not open the app at the end (tests).
    pub no_launch: bool,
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
            yes: false,
            unattended: false,
            no_voice_test: false,
            no_launch: false,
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
            "--standard" => o.standard = true,
            "--no-task" => o.no_task = true,
            "--yes" => {
                o.yes = true;
                o.unattended = true;
            }
            "--no-voice-test" => o.no_voice_test = true,
            "--no-launch" => o.no_launch = true,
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

//! The installer's rules that need no Windows: what `install/common.ps1` and `install/install.ps1` decide from
//! text, names and numbers. Each function names the PowerShell it ports; the Windows side (`win::install`) reads
//! the facts and does what these say.

use std::collections::HashMap;
use std::path::Path;

use super::names::{DEFAULT_VOICE_NAME, VENV_PINS, VENV_RETIRED};
use super::ours;

/// `Get-TokenKeyName`: the voicepack's own key for "Spoken Players Kafka", else one made from the name.
pub fn token_key_name(voice_name: &str) -> String {
    if voice_name == DEFAULT_VOICE_NAME {
        return "SpokenPlayers_kafka".to_string();
    }
    let mut key = String::new();
    let mut gap = false;
    for c in voice_name.chars() {
        if c.is_ascii_alphanumeric() {
            if gap && !key.is_empty() {
                key.push('_');
            }
            gap = false;
            key.push(c);
        } else {
            gap = true;
        }
    }
    format!("KafkaTTS_{key}")
}

/// `New-InstallerStartInfo`'s clean: no double quote, and no space or dash at the start nor space or backslash
/// at the end (a value can never end its argument or read as a switch).
pub fn clean_arg(value: &str) -> String {
    let v: String = value.chars().filter(|&c| c != '"').collect();
    v.trim_start_matches(|c: char| c.is_whitespace() || c == '-')
        .trim_end_matches(|c: char| c.is_whitespace() || c == '\\')
        .to_string()
}

/// `Test-CommandLineNames`: `file` as a whole word in a command line (after a slash, quote or space or at the
/// start; before a quote or space or at the end), any case. The test scripts that name the kit's scripts in
/// their own command lines are never a match.
pub fn command_line_names(command_line: &str, file: &str) -> bool {
    let line = command_line.to_lowercase();
    if [
        "ui_checks.ps1",
        "installer_checks.ps1",
        "reinstall_checks.ps1",
        "migration_checks.ps1",
        "sapi_smoke.ps1",
    ]
    .iter()
    .any(|t| line.contains(t))
    {
        return false;
    }
    let file = file.to_lowercase();
    if file.is_empty() {
        return false;
    }
    let bytes = line.as_bytes();
    let mut from = 0;
    while let Some(at) = line[from..].find(&file) {
        let start = from + at;
        let end = start + file.len();
        let before_ok = start == 0 || matches!(bytes[start - 1], b'\\' | b'/' | b'"' | b'\'' | b' ');
        let after_ok = end == bytes.len() || matches!(bytes[end], b'"' | b'\'' | b' ');
        if before_ok && after_ok {
            return true;
        }
        from = start + 1;
    }
    false
}

/// A program's file name from its full path (`C:\a\b.exe` -> `b.exe`), lower case.
pub fn image_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase()
}

/// `Get-StartCommand`: the voice token's `StartCommand` (the bridge runs it hidden with `CreateProcess`).
pub fn start_command(system_root: &str, start_cmd: &str) -> String {
    format!(
        "\"{}\\System32\\cmd.exe\" /d /s /c \"\"{start_cmd}\"\"",
        system_root.trim_end_matches('\\')
    )
}

/// What the server is started with: `"<kafka_server.py>" --checkpoint "<dir>" --port N` and the voice's own
/// options (install.ps1 step 4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSpec {
    pub server_py: String,
    pub checkpoint: String,
    pub port: u16,
    /// A Base model clones a clip (`--ref-audio`, `--ref-text`); a fine-tuned one names its speaker.
    pub voice: VoiceSpec,
    pub piper: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceSpec {
    Clone {
        ref_audio: String,
        ref_text: Option<String>,
    },
    Speaker(String),
}

impl ServerSpec {
    /// The arguments, each quoted path in quotes, as `$serverArgs`.
    pub fn args(&self) -> Vec<String> {
        let q = |s: &str| format!("\"{s}\"");
        let mut a = vec![
            q(&self.server_py),
            "--checkpoint".into(),
            q(&self.checkpoint),
            "--port".into(),
        ];
        a.push(self.port.to_string());
        match &self.voice {
            VoiceSpec::Clone { ref_audio, ref_text } => {
                a.push("--ref-audio".into());
                a.push(q(ref_audio));
                if let Some(t) = ref_text {
                    a.push("--ref-text".into());
                    a.push(q(t));
                }
            }
            VoiceSpec::Speaker(s) => {
                a.push("--speaker".into());
                a.push(s.clone());
            }
        }
        if let Some(p) = &self.piper {
            a.push("--piper".into());
            a.push(q(p));
        }
        a
    }

    /// What the voice's settings record (`Voice`): "clone of <clip>" or "fine-tuned speaker <name>".
    pub fn voice_label(&self) -> String {
        match &self.voice {
            VoiceSpec::Clone { ref_audio, .. } => format!("clone of {ref_audio}"),
            VoiceSpec::Speaker(s) => format!("fine-tuned speaker {s}"),
        }
    }
}

/// `Write-StartServerCmd`: the lines of `start-server.cmd`, which the voice runs when a line finds the server
/// down. It starts the server's task, waits for the port to listen, else starts the server itself; after Quit in
/// the app (`app-quit.flag`) it starts nothing. `%` is doubled in every value (cmd expands it). Written in the
/// console's OEM code page by the caller.
pub fn start_server_cmd(
    task: &str,
    pythonw: &str,
    args: &[String],
    dir: &str,
    port: u16,
    base: Option<&str>,
) -> Vec<String> {
    let q = |t: &str| t.replace('%', "%%");
    let joined = q(&args.join(" "));
    let mut lines: Vec<String> = [
        "@echo off",
        "rem Starts the Kafka TTS server (written by the installer). The voice runs this when a line finds it down.",
        "setlocal",
        r#"set "logdir=%LOCALAPPDATA%\KafkaTTS""#,
        r#"if defined KAFKA_TTS_LOG_DIR set "logdir=%KAFKA_TTS_LOG_DIR%""#,
        r#"if not exist "%logdir%" mkdir "%logdir%" >nul 2>&1"#,
        r#"set "log=%logdir%\start.log""#,
        r#"if exist "%LOCALAPPDATA%\KafkaTTS\app-quit.flag" goto quit"#,
    ]
    .iter()
    .map(|s| (*s).to_string())
    .collect();
    lines.push(format!(r#"schtasks.exe /End /TN "{}" >nul 2>&1"#, q(task)));
    lines.push(format!(
        r#"schtasks.exe /Run /TN "{}" >nul 2>&1 || goto direct"#,
        q(task)
    ));
    lines.extend(
        [
            r#">>"%log%" echo %date% %time% asked the scheduled task to start the server"#,
            "set /a waited=0",
            ":wait",
            "call :listening && goto listens",
            "if %waited% geq 20 goto direct",
            "set /a waited+=1",
            "ping -n 2 127.0.0.1 >nul",
            "goto wait",
            ":listens",
            r#">>"%log%" echo %date% %time% the server listens"#,
            "exit /b 0",
            ":listening",
        ]
        .iter()
        .map(|s| (*s).to_string()),
    );
    lines.push(format!(
        r#"netstat -an -p TCP | find "127.0.0.1:{port} " | find "0.0.0.0:0 " >nul"#
    ));
    lines.push("exit /b %errorlevel%".into());
    lines.push(":direct".into());
    lines.push(r#">>"%log%" echo %date% %time% starting the server directly"#.into());
    match base {
        Some(base) => {
            lines.push(format!(r#"set "__PYVENV_LAUNCHER__={}""#, q(pythonw)));
            lines.push(format!(r#"start "" /D "{}" "{}" {joined}"#, q(dir), q(base)));
        }
        None => lines.push(format!(r#"start "" /D "{}" "{}" {joined}"#, q(dir), q(pythonw))),
    }
    lines.extend(
        [
            "exit /b 0",
            ":quit",
            r#">>"%log%" echo %date% %time% not starting the server: Koaxia TTS was quit, opening the app starts it"#,
            "exit /b 1",
        ]
        .iter()
        .map(|s| (*s).to_string()),
    );
    lines
}

/// One of the kit's scheduled tasks, as Task Scheduler's XML (`Register-ServerTask`, `Register-StudioTrayTask`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSpec {
    pub description: String,
    pub user: String,
    pub command: String,
    pub arguments: String,
    pub working_dir: String,
    /// Starts at the user's logon (the app's task); the server's task has no trigger.
    pub at_logon: bool,
    pub priority: u8,
    /// The server's task: started late when missed, and again up to 3 times a minute apart when it fails.
    pub restart_on_failure: bool,
}

impl TaskSpec {
    /// The server's task: the server as the playing user, never stopped for running long, no trigger.
    pub fn server(user: &str, pythonw: &str, args: &[String], dir: &str) -> TaskSpec {
        TaskSpec {
            description: if args.first().is_some_and(|arg| arg == crate::launch::SERVER_ARG) {
                "Koaxia TTS: the native TTS server (SoVITS and the Piper backup), started on demand."
            } else {
                "Koaxia TTS: the TTS server (Qwen3-TTS and the Piper backup), started on demand."
            }
            .into(),
            user: user.into(),
            command: pythonw.into(),
            arguments: args.join(" "),
            working_dir: dir.into(),
            at_logon: false,
            priority: 4,
            restart_on_failure: true,
        }
    }

    /// The app at logon, hidden in the tray (`--minimized`): it starts the server.
    pub fn tray(user: &str, exe: &str) -> TaskSpec {
        let dir = exe.rsplit_once('\\').map_or("", |(d, _)| d);
        TaskSpec {
            description:
                "Koaxia TTS: the app and its tray icon, hidden in the tray at logon; it starts the TTS server.".into(),
            user: user.into(),
            command: exe.into(),
            arguments: "--minimized".into(),
            working_dir: dir.into(),
            at_logon: true,
            priority: 7,
            restart_on_failure: false,
        }
    }

    /// Task Scheduler 2.0 XML for this task (registered with `ITaskFolder::RegisterTask`, never a file).
    pub fn xml(&self) -> String {
        let e = xml_escape;
        let trigger = if self.at_logon {
            format!(
                "<Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{}</UserId></LogonTrigger></Triggers>",
                e(&self.user)
            )
        } else {
            "<Triggers />".to_string()
        };
        let restart = if self.restart_on_failure {
            "<StartWhenAvailable>true</StartWhenAvailable>\
             <RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure>"
        } else {
            ""
        };
        let args = if self.arguments.is_empty() {
            String::new()
        } else {
            format!("<Arguments>{}</Arguments>", e(&self.arguments))
        };
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\
<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\
<RegistrationInfo><Description>{desc}</Description></RegistrationInfo>\
{trigger}\
<Principals><Principal id=\"Author\"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType>\
<RunLevel>LeastPrivilege</RunLevel></Principal></Principals>\
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\
<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\
<ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>{prio}</Priority>{restart}<Enabled>true</Enabled></Settings>\
<Actions Context=\"Author\"><Exec><Command>{cmd}</Command>{args}<WorkingDirectory>{dir}</WorkingDirectory></Exec></Actions>\
</Task>",
            desc = e(&self.description),
            user = e(&self.user),
            prio = self.priority,
            cmd = e(&self.command),
            dir = e(&self.working_dir),
        )
    }
}

/// Text as XML character data or an attribute value.
pub fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

/// `pyvenv.cfg`'s `home` (the folder of the interpreter the venv was made from), trimmed.
pub fn venv_home(cfg: &str) -> Option<String> {
    cfg_value(cfg, "home")
}

fn cfg_value(cfg: &str, key: &str) -> Option<String> {
    cfg.lines()
        .find_map(|line| {
            let (k, v) = line.split_once('=')?;
            (k.trim().eq_ignore_ascii_case(key)).then(|| v.trim().to_string())
        })
        .filter(|v| !v.is_empty())
}

/// `rest` when `text` starts with `prefix`, comparing ASCII letters without regard to case (Windows paths); every
/// other byte must match exactly, so the cut is always at a character boundary.
pub fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let (t, p) = (text.as_bytes(), prefix.as_bytes());
    (t.len() >= p.len() && t[..p.len()].eq_ignore_ascii_case(p)).then(|| &text[prefix.len()..])
}

/// `path` is `dir` or inside it (ASCII case aside): the rest after `dir`, starting with `\` or empty.
pub fn under_dir<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    let rest = strip_prefix_ci(path, dir.trim_end_matches('\\'))?;
    (rest.is_empty() || rest.starts_with('\\')).then_some(rest)
}

/// Whether `path` is in the new folder already, where that is the old one's name with more behind it: a folder inside the old
/// one, where a player chose it, or `Koaxia TTS` beside `Koaxia`. Then it must not move once more.
fn there_already(path: &str, old_dir: &str, new_dir: &str) -> bool {
    strip_prefix_ci(new_dir.trim_end_matches('\\'), old_dir.trim_end_matches('\\')).is_some_and(|more| !more.is_empty())
        && under_dir(path, new_dir).is_some()
}

/// Where a path in the old folder is once that has moved to the new one. `None` for any other path.
pub fn moved_path(path: &str, old_dir: &str, new_dir: &str) -> Option<String> {
    let rest = under_dir(path, old_dir)?;
    (!there_already(path, old_dir, new_dir)).then(|| format!("{}{rest}", new_dir.trim_end_matches('\\')))
}

/// `Update-MovedVenv`: after an install folder moves, `pyvenv.cfg` with every path inside the old folder in its
/// `home`, `executable` and `command` values naming the new folder instead (a kit Python copied into `python\` moved
/// with it); only a value that starts with the old folder is changed (a Python installed for the PC stays). `None`
/// when nothing changed: it is asked twice in a move, once the Python has moved and once the environment has.
pub fn rewrite_venv_cfg(cfg: &str, old_dir: &str, new_dir: &str) -> Option<String> {
    let old = old_dir.trim_end_matches('\\');
    let new = new_dir.trim_end_matches('\\');
    // Each place the old folder starts a path: at the value's start or after a space, then a backslash, a space or the
    // end (never C:\KafkaTTS2 for C:\KafkaTTS), and not where it is the new folder's already
    let to_change = |v: &str| {
        let rest = strip_prefix_ci(v, old);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(['\\', ' '])) && !there_already(v, old, new)
    };
    let replace_all = |v: &str| -> String {
        let mut out = String::with_capacity(v.len());
        let mut i = 0;
        while i < v.len() {
            let starts = i == 0 || v.as_bytes()[i - 1] == b' ';
            if starts && to_change(&v[i..]) {
                out.push_str(new);
                i += old.len();
                continue;
            }
            let c = v[i..].chars().next().unwrap_or(' ');
            out.push(c);
            i += c.len_utf8();
        }
        out
    };
    let mut changed = false;
    let mut out = Vec::new();
    for line in cfg.lines() {
        let rewritten = line.split_once('=').and_then(|(k, v)| {
            let key = k.trim().to_ascii_lowercase();
            if !matches!(key.as_str(), "home" | "executable" | "command") {
                return None;
            }
            let value = v.trim_start();
            let lead = &v[..v.len() - value.len()];
            to_change(value).then(|| format!("{k}={lead}{}", replace_all(value)))
        });
        match rewritten {
            Some(l) => {
                changed = true;
                out.push(l);
            }
            None => out.push(line.to_string()),
        }
    }
    changed.then(|| {
        let mut text = out.join("\r\n");
        if cfg.ends_with('\n') {
            text.push_str("\r\n");
        }
        text
    })
}

/// `Test-KeptVenv`'s reading of the probe: `name=version;...` -> a map.
pub fn parse_pins(said: &str) -> HashMap<String, String> {
    said.trim()
        .split(';')
        .filter_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            Some((k.trim().to_string(), v.trim().to_string()))
        })
        .collect()
}

/// The first pin a venv does not have at its version: `(name, have, want)`; `None` when every pin matches.
pub fn pin_mismatch<'a>(
    have: &HashMap<String, String>,
    pins: &'a [(&'a str, &'a str)],
) -> Option<(&'a str, String, &'a str)> {
    pins.iter().find_map(|(name, want)| {
        let got = have.get(*name).cloned().unwrap_or_default();
        (got != *want).then_some((*name, got, *want))
    })
}

/// The first retired package still installed in a kept environment.
pub fn retired_package(have: &HashMap<String, String>) -> Option<&'static str> {
    VENV_RETIRED.iter().copied().find(|name| have.contains_key(*name))
}

/// The kit's pins.
pub fn kit_pins() -> &'static [(&'static str, &'static str)] {
    &VENV_PINS
}

/// What the kit in a folder says of itself (`kit-version.txt`, its version first), or what the folder lacks to be a whole kit: each
/// says which one it is. A native kit has both inventories instead of the Python server.
pub fn kit_version_text(folder: &Path) -> Result<String, &'static str> {
    let text = std::fs::read(folder.join("kit-version.txt")).unwrap_or_default();
    let text = String::from_utf8_lossy(&text).into_owned();
    if kit_version_label(&text).is_empty() {
        return Err("kit-version.txt");
    }
    if folder.join(super::native::PARTS).try_exists().unwrap_or(true) {
        return folder
            .join(super::native::SIZES)
            .is_file()
            .then_some(text)
            .ok_or(super::native::SIZES);
    }
    let lists = folder.join("python").exists().then_some("kit-manifest.txt");
    let lacks = [Some("server/kafka_server.py"), lists]
        .into_iter()
        .flatten()
        .find(|file| !folder.join(file).is_file());
    lacks.map_or(Ok(text), Err)
}

/// Whether a 64-bit program carries a signature, by the start of its file: the fifth of its directories says how long that is.
/// One that cannot be read counts as signed.
pub fn carries_signature(program: &[u8]) -> bool {
    let number = |at: usize| Some(u32::from_le_bytes(program.get(at..at + 4)?.try_into().ok()?) as usize);
    let length = number(0x3C).and_then(|headers| number(headers + 24 + 112 + 4 * 8 + 4));
    length != Some(0)
}

/// `Test-KitManifest`'s lines: `<size> <path>` with `/` separators.
pub fn manifest_entries(text: &str) -> Vec<(u64, String)> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim_end_matches('\r');
            let (size, path) = line.split_once(' ')?;
            if size.is_empty() || !size.bytes().all(|b| b.is_ascii_digit()) || path.is_empty() {
                return None;
            }
            Some((size.parse().ok()?, path.to_string()))
        })
        .collect()
}

/// `Get-CheckpointKind`: `tts_model_type` from a checkpoint's `config.json`.
pub fn checkpoint_kind(config_json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(config_json).ok()?;
    v.get("tts_model_type")?.as_str().map(str::to_string)
}

/// `Test-Checkpoint`: why a folder is not a usable checkpoint, or `None` when it is.
pub fn checkpoint_problem(
    config_json: Option<&str>,
    has_weights: bool,
    has_tokenizer: bool,
    speaker: &str,
) -> Option<String> {
    let Some(text) = config_json else {
        return Some("no config.json".into());
    };
    if !has_weights {
        return Some("no *.safetensors weights".into());
    }
    if !has_tokenizer {
        return Some(r"no speech_tokenizer\ folder".into());
    }
    let json: serde_json::Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => return Some(format!("config.json does not parse: {e}")),
    };
    let kind = json.get("tts_model_type").and_then(|v| v.as_str()).unwrap_or("");
    if kind == "base" {
        return None;
    }
    if kind != "custom_voice" {
        return Some(format!("it is a '{kind}' model, not base or custom_voice"));
    }
    let speakers: Vec<String> = json
        .pointer("/talker_config/spk_id")
        .and_then(|v| v.as_object())
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default();
    if !speakers.iter().any(|s| *s == speaker.to_lowercase()) {
        return Some(format!("no speaker '{speaker}' (it has: {})", speakers.join(", ")));
    }
    None
}

/// A Hugging Face repo id (`owner/name`) rather than a folder, as `$isRepoId` reads it.
pub fn is_repo_id(text: &str) -> bool {
    let ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    };
    matches!(text.split_once('/'), Some((a, b)) if ok(a) && ok(b))
}

/// What happens to `server\lexicon.txt` (install.ps1 step 2): an unedited one (the same as the last kit's
/// `lexicon.default.txt`) takes the new kit's; an edited one stays; none is copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lexicon {
    Update,
    KeepEdited,
    Copy,
}

pub fn lexicon_action(exists: bool, same_as_default: bool) -> Lexicon {
    match (exists, same_as_default) {
        (false, _) => Lexicon::Copy,
        (true, true) => Lexicon::Update,
        (true, false) => Lexicon::KeepEdited,
    }
}

/// `Find-FallbackToken`'s choice among the voices Windows has (each: token key, CLSID, language): the kept
/// voicepack voice when there is one, else Zira, Hazel or David, else any other engine's voice, English first.
pub fn fallback_token(
    backup_kept: bool,
    backup_path: &str,
    voices: &[(String, String, String)],
    clsid: &str,
) -> Option<String> {
    const TOKENS: &str = r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Speech\Voices\Tokens";
    if backup_kept {
        return Some(backup_path.to_string());
    }
    for want in [
        "TTS_MS_EN-US_ZIRA_11.0",
        "TTS_MS_EN-GB_HAZEL_11.0",
        "TTS_MS_EN-US_DAVID_11.0",
    ] {
        if voices.iter().any(|(k, _, _)| k.eq_ignore_ascii_case(want)) {
            return Some(format!(r"{TOKENS}\{want}"));
        }
    }
    let others: Vec<_> = voices
        .iter()
        .filter(|(_, c, _)| !c.is_empty() && !c.eq_ignore_ascii_case(clsid))
        .collect();
    let english = others
        .iter()
        .find(|(_, _, lang)| lang.starts_with("409") || lang.starts_with("809"));
    english.or(others.first()).map(|(k, _, _)| format!(r"{TOKENS}\{k}"))
}

/// One NVIDIA card as `nvidia-smi --query-gpu=name,driver_version,memory.total` prints it (`$GpuLinePattern`):
/// its name, driver and memory in MiB.
pub fn parse_gpu_line(line: &str) -> Option<(String, String, f64)> {
    let mut f = line.split(',').map(str::trim);
    let name = f.next()?.to_string();
    let driver = f.next()?.to_string();
    let parts: Vec<&str> = driver.split('.').collect();
    if name.is_empty()
        || parts.len() < 2
        || !parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let mib = f.next().and_then(|m| m.parse::<f64>().ok()).unwrap_or(0.0);
    Some((name, driver, mib))
}

/// The torch probe's line (`<version> | <card or none>`), and whether its failure says the card is too old.
pub fn torch_too_old(output: &str) -> bool {
    let t = output.to_lowercase();
    t.contains("no kernel image")
        || t.contains("not compatible with the current pytorch")
        || t.contains("cuda capability")
}

/// The PyTorch probe the installer runs in the venv (`$probe` in install.ps1 step 3).
pub const TORCH_PROBE: &str = "import torch; ok = torch.cuda.is_available() and float((torch.ones(8, device='cuda') * 2).sum()) \
== 16.0; print(torch.__version__, '|', torch.cuda.get_device_name(0) if ok else 'none')";

/// What a process of the app's exe is there for, from its command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The app (its speak mode too).
    App,
    /// The server in Rust, or what speaks for it (the voice worker, the backup voice): headless.
    Server,
    /// An installer or uninstaller.
    Installer,
    /// The updater: it starts an installer and then ends by itself.
    Updater,
}

/// Its first argument decides, as it does in `main`.
pub fn role(command_line: &str) -> Role {
    use super::options::{INSTALL_ARG, STEP_ARG, UNINSTALL_ARG, UPDATE_ARG};
    use crate::launch::{BACKUP_VOICE_ARG, SERVER_ARG, VOICE_WORKER_ARG};
    let line = command_line.trim_start();
    let rest = match line.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').map_or("", |(_, rest)| rest),
        None => line.split_once(char::is_whitespace).map_or("", |(_, rest)| rest),
    };
    match rest.split_whitespace().next().unwrap_or("") {
        UPDATE_ARG => Role::Updater,
        // (the installer's window is a part of it: it stays while the app is closed)
        INSTALL_ARG | UNINSTALL_ARG | STEP_ARG | crate::setup::choices::SETUP_ARG => Role::Installer,
        SERVER_ARG | VOICE_WORKER_ARG | BACKUP_VOICE_ARG => Role::Server,
        _ => Role::App,
    }
}

/// The setup process and its options, using the same argument rules as the window. A quoted kit folder can itself
/// contain spaces and words such as --watch.
pub fn setup_window(command_line: &str) -> Option<(String, crate::setup::choices::SetupOptions)> {
    let args = crate::server::cli::split_command_line(command_line);
    let (exe, args) = args.split_first()?;
    Some((exe.clone(), crate::setup::choices::parse(args)?.ok()?))
}

fn setup_prefix(pid: u32) -> String {
    format!("w{pid:08x}")
}

/// A window starting the installer itself includes its process id in the run name, before the 16 random digits.
/// Even a retry from an updater's window has a new run, while its --watch argument still names the first one.
pub fn window_run(pid: u32, nonce: &str) -> String {
    format!("{}{nonce}", setup_prefix(pid))
}

/// Whether this setup window follows the install called `run` and will open the app again at the end.
pub fn window_follows(command_line: &str, pid: u32, run: &str) -> bool {
    let Some((_, setup)) = setup_window(command_line) else {
        return false;
    };
    setup.watch.as_deref() == Some(run)
        || run
            .strip_prefix(&setup_prefix(pid))
            .is_some_and(|nonce| nonce.len() == 16 && nonce.bytes().all(|c| c.is_ascii_hexdigit()))
}

/// The graphics cards when `nvidia-smi` named none (it is missing, or fails because the driver is broken or the card is
/// gone): `Err` stops the install, `Ok` is a warning. `cards`: what Windows lists.
pub fn no_gpu_line(cards: &[String]) -> Result<String, String> {
    let list = cards.join(", ");
    if cards.iter().any(|c| c.to_ascii_uppercase().contains("NVIDIA")) {
        Ok(format!(
            "the NVIDIA driver's nvidia-smi says nothing of a card ({list}): if the voice stays silent, install the latest driver from nvidia.com/drivers"
        ))
    } else {
        Err(format!(
            "No NVIDIA graphics card found ({list}). The Kafka voice runs on an NVIDIA card (RTX 20-series or newer). If there is one, install its latest driver from nvidia.com/drivers (or the NVIDIA app), restart the PC and run the install again."
        ))
    }
}

/// Ends what runs, with `stop`, until nothing is `left`: a program that was opened while the others were being ended goes the
/// next time round. What is still there after a whole try of its own cannot be ended, and is the error; so is something that
/// comes back each time.
pub fn until_nothing_runs(mut stop: impl FnMut(), mut left: impl FnMut() -> Vec<String>) -> Result<(), Vec<String>> {
    let mut before = Vec::new();
    for _ in 0..5 {
        stop();
        let now = left();
        if now.is_empty() {
            return Ok(());
        }
        if now.iter().any(|one| before.contains(one)) {
            return Err(now);
        }
        before = now;
    }
    Err(before)
}

/// Whether the server's `error` is its last word (test-voice.ps1's `Test-QwenSettled`): it starts its worker again by
/// itself and says so, which is only waited for, unless the worker has stopped three times without ever loading.
pub fn gave_up(health: &serde_json::Value) -> bool {
    let says = health.get("error").and_then(serde_json::Value::as_str).unwrap_or("");
    let again = says.contains("starting it again in") || says.contains("trying again at");
    let starts = health.pointer("/worker/starts").and_then(serde_json::Value::as_u64);
    !again || starts.unwrap_or(0) >= 3
}

/// Why a file is not a setup by `wanted` that this PC trusts, or `None` (`Get-PublisherProblem`). `signer`: the organisation
/// in the certificate and whether it rests on a root this PC trusts for everyone, of a signature that is valid; `status`:
/// Windows' word for the signature.
pub fn publisher_problem(signer: Option<(&str, bool)>, status: &str, wanted: &str) -> Option<String> {
    let why = match signer {
        Some((who, true)) if who == wanted => return None,
        Some((who, false)) if who == wanted => "with a certificate only this Windows account trusts".to_string(),
        Some((who, _)) => format!("by {who}"),
        None => status.to_string(),
    };
    Some(format!("is not signed by {wanted} ({why})"))
}

/// Who spoke the line said between two answers of the server's `/health`: it counts its lines by voice. The bridge speaks
/// with a backup voice of Windows' by itself when the server does not, or with none; SAPI then too says that all went well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spoke {
    /// Her real voice, or a server that does not say.
    Kafka,
    Piper,
    NotTheServer,
    /// The server did not answer after the line.
    Unknown,
}

pub fn who_spoke(before: Option<&serde_json::Value>, after: Option<&serde_json::Value>) -> Spoke {
    let lines = |health: Option<&serde_json::Value>, voice: &str| {
        health?
            .get("lines_by_voice")?
            .get(voice)
            .and_then(serde_json::Value::as_u64)
    };
    let more = |voice: &str| lines(after, voice).unwrap_or(0) > lines(before, voice).unwrap_or(0);
    if more("qwen") {
        Spoke::Kafka
    } else if more("piper") {
        Spoke::Piper
    } else if after.is_none() {
        Spoke::Unknown
    } else if lines(after, "qwen").is_some() {
        Spoke::NotTheServer
    } else {
        Spoke::Kafka
    }
}

/// The exit code of a scheduled task's run once it has ended, from its state and its last result; `None` while it is
/// queued, not started yet, or running. (Task Scheduler takes its time: right after the start all three happen.)
pub fn task_ended(state: i32, last_result: i32) -> Option<i32> {
    const QUEUED: i32 = 2; // TASK_STATE_QUEUED
    const RUNNING: i32 = 4; // TASK_STATE_RUNNING
    // SCHED_S_TASK_RUNNING, SCHED_S_TASK_HAS_NOT_RUN, SCHED_S_TASK_QUEUED
    let not_yet = [0x0004_1301, 0x0004_1303, 0x0004_1325];
    (!matches!(state, QUEUED | RUNNING) && !not_yet.contains(&last_result)).then_some(last_result)
}

/// The engine file of another voice's COM class (`InprocServer32`) when it names one by its full path on a drive:
/// whether that is there says whether the voice can still speak (`Test-VoiceEngine`). `None` when it cannot tell (a
/// bare name Windows looks up).
pub fn engine_file(inproc_server: &str) -> Option<&str> {
    let file = inproc_server.trim_matches(['"', ' ']);
    let drive = file.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) && file.get(1..3) == Some(r":\");
    drive.then_some(file)
}

/// Whether a text is a COM class id (`{8-4-4-4-12}`).
pub fn is_clsid(text: &str) -> bool {
    let hex = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit());
    text.strip_prefix('{')
        .and_then(|t| t.strip_suffix('}'))
        .is_some_and(|t| {
            let parts: Vec<&str> = t.split('-').collect();
            parts.len() == 5 && parts.iter().zip([8, 4, 4, 4, 12]).all(|(p, n)| hex(p, n))
        })
}

/// `Get-LostVoiceNote`: how to get the voicepack's own Kafka back when no copy of it is kept (`kept`: one that can still
/// speak) though the voicepack is on this PC. Kits 0.12.3 to 0.13.4 lost the copy on an update. `voices`: every
/// voice's token key, name and CLSID.
pub fn lost_voice_note(token_key: &str, kept: bool, voices: &[(String, String, String)]) -> Option<&'static str> {
    let theirs = |(key, name, clsid): &&(String, String, String)| {
        let starts = |text: &str, with: &str| text.get(..with.len()).is_some_and(|t| t.eq_ignore_ascii_case(with));
        (starts(key, "SpokenPlayers_") || starts(name, "Spoken Players "))
            && !clsid.is_empty()
            && !clsid.eq_ignore_ascii_case(super::names::CLSID)
    };
    (token_key == "SpokenPlayers_kafka" && !kept && voices.iter().any(|v| theirs(&v))).then_some(
        "the voicepack's own Kafka is not on this PC any more (an earlier update could lose it). To have it back as the backup voice, run the voicepack's setup, then install Koaxia TTS again",
    )
}

/// `Get-AddedEnginesNote`: what became of the voice engines the player added, for the end of the install (`None`:
/// there are none). `left`: the ones that stayed in an earlier install folder, by path.
pub fn engines_note(kept: &[String], off: &[String], left: &[String]) -> Option<String> {
    let mut parts = Vec::new();
    if !kept.is_empty() {
        parts.push(format!("kept {}", kept.join(", ")));
    }
    if !off.is_empty() {
        parts.push(format!(
            "kept but turned off: {} (to use it, look through its files, then rename engine.json.off in it to engine.json)",
            off.join(", ")
        ));
    }
    if !left.is_empty() {
        parts.push(format!("not moved: {} (the log says why)", left.join(", ")));
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// `Get-EarlierLeftNote`: for the end of the install: the earlier folders that are still there. `None` when there is nothing to
/// say.
pub fn earlier_note(folders: &[String]) -> Option<String> {
    let mut named: Vec<&str> = Vec::new();
    for folder in folders {
        if !named.iter().any(|n| n.eq_ignore_ascii_case(folder)) {
            named.push(folder);
        }
    }
    let are = if named.len() == 1 { "is" } else { "are" };
    (!named.is_empty()).then(|| {
        format!(
            "{} {are} still there, with what did not move (the log lists it)",
            named.join(", ")
        )
    })
}

/// `Get-MovedAsideNote`: the same for what is in the install's `set aside` folder (`names`, by their paths in there), from this
/// install or one before it: one that stopped has told nobody.
pub fn aside_note(names: &[String], folder: &str) -> Option<String> {
    (!names.is_empty()).then(|| {
        format!(
            "{} in {folder}: not the kit's, and nothing uses it there. Take out what you need and delete the rest",
            ours::join_names(names, 5)
        )
    })
}

/// `Get-StartWithWindows`: whether the app starts with Windows, as the player last had it; `None` when no kit is installed.
/// Its logon task says so (`task`: whether it is on, when there is one). An install takes that away and makes it again, so
/// one that stopped in between has left the answer in HKLM (`said`). An install without it has only the server's task.
pub fn start_with_windows(task: Option<bool>, said: Option<&str>, server_task: bool) -> Option<bool> {
    let left = match said.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("on") => Some(true),
        Some("off") => Some(false),
        _ => None,
    };
    task.or(left).or(server_task.then_some(false))
}

/// Whether a shortcut's bytes name the file `path`: in UTF-16 or in the PC's own 8-bit letters (`narrow`), ASCII letters in
/// any case. (Windows is not asked to read a shortcut that anybody could have made.)
pub fn shortcut_names(lnk: &[u8], path: &str, narrow: &[u8]) -> bool {
    let wide: Vec<u8> = path.encode_utf16().flat_map(u16::to_le_bytes).collect();
    [narrow, &wide[..]]
        .iter()
        .any(|text| !text.is_empty() && lnk.windows(text.len()).any(|at| at.eq_ignore_ascii_case(text)))
}

/// Whether a shortcut's bytes name a program or page of a kit, wherever it is: one that does not is something else of the
/// player's, whatever it is called.
pub fn names_a_kit(lnk: &[u8]) -> bool {
    [
        "Koaxia TTS.exe",
        "True Kafka TTS.exe",
        "true_kafka_tts.exe",
        "helper-ui.ps1",
        "kafka_tray.py",
        "tutorial.html",
    ]
    .iter()
    .any(|name| shortcut_names(lnk, name, name.as_bytes()))
}

/// Whether an `engine.json` names a file in the folder `from` (`Write-EnginesOldPathNote`): its weights, say, by a full
/// path that no longer holds once the install has moved to `to`.
pub fn names_folder(engine_json: &str, from: &str, to: &str) -> bool {
    let plain = engine_json.replace(r"\\", r"\").replace('/', r"\").to_lowercase();
    let from = format!(r"{}\", from.trim_end_matches('\\').to_lowercase());
    let to = format!(r"{}\", to.trim_end_matches('\\').to_lowercase());
    // (the new folder may be inside the old one: a path in there holds)
    let there = |rest: &str| to.starts_with(&from) && rest.starts_with(&to);
    plain.match_indices(&from).any(|(at, _)| !there(&plain[at..]))
}

/// The free space an install needs on its disk, in GB (`Get-RoomFor`): 1, and 6 more for the kit's voice model unless that is there
/// already, and for the Python environment unless one is there that it keeps.
pub fn install_needs_gb(has_model: bool, keeps_venv: bool) -> u64 {
    [has_model, keeps_venv]
        .iter()
        .filter(|there| !**there)
        .fold(1, |gb, _| gb + 6)
}

/// What the voice test waits for, `waited` seconds in, from the server's `/health`.
pub fn waiting_for(health: Option<&serde_json::Value>, waited: u64) -> String {
    let Some(h) = health else {
        return format!("the TTS server does not answer yet ({waited} s)");
    };
    match h.get("state").and_then(serde_json::Value::as_str).unwrap_or("?") {
        "loading" => format!(
            "loading Kafka's voice, ready in {} ({waited} s)",
            crate::health::eta_text(health)
        ),
        other => format!("the TTS server says {other} ({waited} s)"),
    }
}

/// The last `n` lines of a program's output that say something (for the log, after it failed).
pub fn last_lines(text: &str, n: usize) -> Vec<String> {
    let lines: Vec<String> = text
        .split(['\r', '\n'])
        .map(|l| {
            l.chars()
                .filter(|c| !c.is_control())
                .collect::<String>()
                .trim()
                .to_string()
        })
        .filter(|l| !l.is_empty())
        .collect();
    lines[lines.len().saturating_sub(n)..].to_vec()
}

/// The plain path of an open folder from what Windows says of its handle (`\\?\D:\K` is `D:\K`); `None` when it is on
/// another computer (`\\?\UNC\...`), which then keeps the path it was given by.
pub fn plain_place(opened: &str) -> Option<String> {
    let plain = opened.strip_prefix(r"\\?\")?;
    let drive = plain.get(1..3) == Some(r":\");
    drive.then(|| plain.to_string())
}

/// Whether an open file or folder is where the path it was opened by says: `opened` is the path Windows gives for the
/// open handle (`GetFinalPathNameByHandleW`: `\\?\C:\...`, `\\?\UNC\server\share\...`), which names where it
/// really is, past every junction, link, mounted folder and substituted drive. Case and a trailing backslash aside,
/// the two are the same only when nothing on the way was one.
pub fn same_place(path: &str, opened: &str) -> bool {
    let plain = |p: &str| {
        let p = p.replace('/', "\\");
        let p = match p.strip_prefix(r"\\?\UNC\") {
            Some(share) => format!(r"\\{share}"),
            None => p.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(p),
        };
        p.trim_end_matches('\\').to_lowercase()
    };
    let path = plain(path);
    !path.is_empty() && path == plain(opened)
}

/// The probe that finds a usable interpreter (`$PythonProbe`): its own path when it is 3.10 to 3.13.
pub const PYTHON_PROBE: &str = "import sys; print(sys.executable if (3,10) <= sys.version_info[:2] <= (3,13) else '')";

/// `kit-version.txt`'s first line.
pub fn kit_version_label(text: &str) -> String {
    text.lines().next().unwrap_or_default().trim().to_string()
}

/// A file's SHA-256 as the kit's `.sha256` files hold it (the first word), upper case; `None` when the text does
/// not start with 64 hex digits (fails closed).
pub fn sha256_from_text(text: &str) -> Option<String> {
    let word = text.split_whitespace().next()?;
    (word.len() == 64 && word.bytes().all(|b| b.is_ascii_hexdigit())).then(|| word.to_ascii_uppercase())
}

/// Bytes as upper-case hex.
pub fn hex_upper(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

/// A file's SHA-256, upper case.
pub fn file_sha256(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest as _, Sha256};
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut sum = Sha256::new();
    let mut part = vec![0u8; 1 << 20];
    loop {
        match file.read(&mut part)? {
            0 => return Ok(hex_upper(&sum.finalize())),
            n => sum.update(&part[..n]),
        }
    }
}

/// A `<name>-<version>.dist-info` folder name as (name, version): the name lower case with `_` read as `-` (as the
/// pins probe reads `importlib.metadata`), `None` for anything else.
pub fn dist_info_name(folder: &str) -> Option<(String, String)> {
    let stem = folder.strip_suffix(".dist-info")?;
    let (name, version) = stem.split_once('-')?;
    (!name.is_empty() && !version.is_empty()).then(|| (name.to_lowercase().replace('_', "-"), version.to_string()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_is_opened_while_the_rest_is_ended_goes_the_next_time() {
        let runs = |rounds: &[&[&str]]| {
            let mut stops = 0;
            let mut rounds = rounds.iter();
            let result = super::until_nothing_runs(
                || stops += 1,
                || {
                    rounds
                        .next()
                        .map_or(vec![], |r| r.iter().map(|one| one.to_string()).collect())
                },
            );
            (result.map_err(|left| left.join(", ")), stops)
        };
        assert_eq!(runs(&[&[]]), (Ok(()), 1));
        // The player opened the app just then: it has ended by the next look, or is ended
        assert_eq!(runs(&[&["Koaxia TTS.exe 7260"], &[]]), (Ok(()), 2));
        assert_eq!(runs(&[&["Koaxia TTS.exe 7260"], &["server 12"], &[]]), (Ok(()), 3));
        // One that stays cannot be ended
        let stuck = &["Koaxia TTS.exe 7260", "server 12"][..];
        assert_eq!(runs(&[stuck, &["server 12"], &[]]), (Err("server 12".into()), 2));
        let again: [&[&str]; 6] = [
            &["server 1"],
            &["server 2"],
            &["server 3"],
            &["server 4"],
            &["server 5"],
            &[],
        ];
        assert_eq!(runs(&again), (Err("server 5".into()), 5));
    }

    use super::*;

    #[test]
    fn token_keys_as_common_ps1_makes_them() {
        assert_eq!(token_key_name("Spoken Players Kafka"), "SpokenPlayers_kafka");
        assert_eq!(token_key_name("My  Voice!"), "KafkaTTS_My_Voice");
        assert_eq!(token_key_name("--Kafka 2--"), "KafkaTTS_Kafka_2");
        assert_eq!(token_key_name("ReinstallTest"), "KafkaTTS_ReinstallTest");
    }

    #[test]
    fn clean_arg_takes_quotes_dashes_and_trailing_backslashes() {
        assert_eq!(clean_arg("- -NoTask"), "NoTask");
        assert_eq!(clean_arg(r"a\ \"), "a");
        assert_eq!(clean_arg(r#"x" & echo pwned"#), "x & echo pwned");
        assert_eq!(
            clean_arg(r"C:\Program Files\Koaxia TTS\"),
            r"C:\Program Files\Koaxia TTS"
        );
    }

    #[test]
    fn command_lines_match_whole_file_names_only() {
        let ps = r#""C:\WINDOWS\System32\WindowsPowerShell\v1.0\powershell.exe" -File "C:\Program Files\KafkaTTS\helper-ui.ps1""#;
        assert!(command_line_names(ps, "helper-ui.ps1"));
        assert!(command_line_names("pythonw kafka_tray.py", "kafka_tray.py"));
        assert!(command_line_names(
            "pythonw.exe C:/k/kafka_tray.py --x",
            "KAFKA_TRAY.PY"
        ));
        assert!(!command_line_names("pythonw my_kafka_tray.py", "kafka_tray.py"));
        assert!(!command_line_names("pythonw kafka_tray.pyc", "kafka_tray.py"));
        assert!(!command_line_names(
            r"powershell -File reinstall_checks.ps1 helper-ui.ps1",
            "helper-ui.ps1"
        ));
        assert!(!command_line_names("", "helper-ui.ps1"));
    }

    #[test]
    fn start_command_quotes_as_the_bridge_expects() {
        assert_eq!(
            start_command(r"C:\Windows", r"C:\Program Files\Koaxia TTS\start-server.cmd"),
            r#""C:\Windows\System32\cmd.exe" /d /s /c ""C:\Program Files\Koaxia TTS\start-server.cmd"""#
        );
    }

    fn spec() -> ServerSpec {
        ServerSpec {
            server_py: r"C:\K\server\kafka_server.py".into(),
            checkpoint: r"C:\K\models\Qwen--Qwen3-TTS-12Hz-1.7B-Base".into(),
            port: 41729,
            voice: VoiceSpec::Clone {
                ref_audio: r"C:\K\refs\kafka_ref_clean.wav".into(),
                ref_text: Some(r"C:\K\refs\kafka_ref_clean.txt".into()),
            },
            piper: Some(r"C:\K\piper\en_US-kafka-medium.onnx".into()),
        }
    }

    #[test]
    fn server_args_match_install_ps1() {
        assert_eq!(
            spec().args().join(" "),
            r#""C:\K\server\kafka_server.py" --checkpoint "C:\K\models\Qwen--Qwen3-TTS-12Hz-1.7B-Base" --port 41729 --ref-audio "C:\K\refs\kafka_ref_clean.wav" --ref-text "C:\K\refs\kafka_ref_clean.txt" --piper "C:\K\piper\en_US-kafka-medium.onnx""#
        );
        let mut s = spec();
        s.voice = VoiceSpec::Speaker("kafka".into());
        s.piper = None;
        assert!(s.args().join(" ").ends_with("--port 41729 --speaker kafka"));
        assert_eq!(s.voice_label(), "fine-tuned speaker kafka");
    }

    #[test]
    fn start_server_cmd_doubles_percent_and_uses_the_base_interpreter() {
        let lines = start_server_cmd(
            "KafkaTTS Server",
            r"C:\100%\venv\Scripts\pythonw.exe",
            &spec().args(),
            r"C:\K\server",
            41729,
            Some(r"C:\Py\pythonw.exe"),
        );
        assert_eq!(lines[0], "@echo off");
        assert!(lines.contains(&r#"schtasks.exe /Run /TN "KafkaTTS Server" >nul 2>&1 || goto direct"#.to_string()));
        assert!(lines.contains(&r#"set "__PYVENV_LAUNCHER__=C:\100%%\venv\Scripts\pythonw.exe""#.to_string()));
        assert!(
            lines.iter().any(
                |l| l.starts_with(r#"start "" /D "C:\K\server" "C:\Py\pythonw.exe" "C:\K\server\kafka_server.py""#)
            )
        );
        assert!(
            lines.contains(&r#"netstat -an -p TCP | find "127.0.0.1:41729 " | find "0.0.0.0:0 " >nul"#.to_string())
        );
        assert_eq!(lines.last().unwrap(), "exit /b 1");
        let direct = start_server_cmd("T", "p.exe", &[], "d", 1, None);
        assert!(direct.contains(&r#"start "" /D "d" "p.exe" "#.to_string()));
        assert!(!direct.iter().any(|l| l.contains("__PYVENV_LAUNCHER__")));
    }

    #[test]
    fn task_xml_has_the_definitions_of_common_ps1() {
        let server = TaskSpec::server(
            r"PC\Player",
            r"C:\K\venv\Scripts\pythonw.exe",
            &["\"a&b.py\"".into(), "--port".into(), "1".into()],
            r"C:\K\server",
        );
        let x = server.xml();
        assert!(x.contains("Qwen3-TTS"));
        let native = TaskSpec::server(
            "Player",
            "Koaxia TTS.exe",
            &["--server".into(), "--port".into(), "1127".into()],
            "K",
        )
        .xml();
        assert!(native.contains("SoVITS") && !native.contains("Qwen"));
        assert!(native.contains("<Arguments>--server --port 1127</Arguments>"));
        assert!(x.contains("<Triggers />"));
        assert!(x.contains("<UserId>PC\\Player</UserId><LogonType>InteractiveToken</LogonType>"));
        assert!(x.contains("<RunLevel>LeastPrivilege</RunLevel>"));
        assert!(x.contains("<RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure>"));
        assert!(x.contains("<Arguments>&quot;a&amp;b.py&quot; --port 1</Arguments>"));
        assert!(x.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>4</Priority>"));
        assert!(x.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
        let tray = TaskSpec::tray(r"PC\Player", r"C:\Program Files\Koaxia TTS\Koaxia TTS.exe").xml();
        assert!(tray.contains("<LogonTrigger><Enabled>true</Enabled><UserId>PC\\Player</UserId></LogonTrigger>"));
        assert!(tray.contains(
            "<Arguments>--minimized</Arguments><WorkingDirectory>C:\\Program Files\\Koaxia TTS</WorkingDirectory>"
        ));
        assert!(tray.contains("<Priority>7</Priority>"));
        assert!(!tray.contains("RestartOnFailure"));
    }

    #[test]
    fn venv_cfg_is_read_and_moved_with_its_folder() {
        let cfg = "home = C:\\Program Files\\KafkaTTS\\python\r\ninclude-system-site-packages = false\r\nversion = 3.12.10\r\nexecutable = C:\\Program Files\\KafkaTTS\\python\\python.exe\r\ncommand = C:\\Program Files\\KafkaTTS\\python\\python.exe -m venv C:\\Program Files\\KafkaTTS\\venv\r\n";
        assert_eq!(venv_home(cfg).as_deref(), Some(r"C:\Program Files\KafkaTTS\python"));
        let moved = rewrite_venv_cfg(cfg, r"C:\Program Files\KafkaTTS", r"C:\Program Files\Koaxia TTS\").unwrap();
        assert_eq!(
            venv_home(&moved).as_deref(),
            Some(r"C:\Program Files\Koaxia TTS\python")
        );
        assert!(moved.contains(r"executable = C:\Program Files\Koaxia TTS\python\python.exe"));
        assert!(moved.contains("version = 3.12.10"));
        // A home outside the old folder (a Python installed for the PC) is left alone
        assert_eq!(
            rewrite_venv_cfg("home = C:\\Python312\n", r"C:\Program Files\KafkaTTS", r"C:\X"),
            None
        );
        // A folder that only starts with the old name is not it
        assert_eq!(
            rewrite_venv_cfg("home = C:\\KafkaTTS2\\python\n", r"C:\KafkaTTS", r"C:\X"),
            None
        );
        assert_eq!(
            rewrite_venv_cfg("home = c:\\kafkatts\\python\n", r"C:\KafkaTTS", r"C:\X").as_deref(),
            Some("home = C:\\X\\python\r\n")
        );
    }

    #[test]
    fn pins_are_read_and_compared() {
        let have = parse_pins(
            "torch=2.10.0+cu128;torchaudio=2.10.0+cu128;faster-qwen3-tts=0.5.4;transformers=5.15.1+koaxia.1;piper-tts=1.9.0;qwen-tts-hf=0.1.1.post1+koaxia.1;accelerate=1.12.0+koaxia.1\r\n",
        );
        assert_eq!(pin_mismatch(&have, kit_pins()), None);
        assert_eq!(retired_package(&have), None);
        for retired in VENV_RETIRED {
            let mut stale = have.clone();
            stale.insert(retired.into(), "1.0".into());
            assert_eq!(pin_mismatch(&stale, kit_pins()), None);
            assert_eq!(retired_package(&stale), Some(retired));
        }
        let old = parse_pins("torch=2.8.0;torchaudio=;faster-qwen3-tts=0.5.4");
        assert_eq!(
            pin_mismatch(&old, kit_pins()),
            Some(("torch", "2.8.0".into(), "2.10.0+cu128"))
        );
        assert_eq!(
            pin_mismatch(&HashMap::new(), &[("pip", "1")]),
            Some(("pip", String::new(), "1"))
        );
    }

    #[test]
    fn manifest_lines_are_size_and_path() {
        let m = manifest_entries("12 install/install.ps1\r\nnot a line\n0 app/Koaxia TTS.exe\n x y\n");
        assert_eq!(
            m,
            vec![(12, "install/install.ps1".into()), (0, "app/Koaxia TTS.exe".into())]
        );
    }

    #[test]
    fn checkpoints_are_checked_as_test_checkpoint() {
        let base = r#"{"tts_model_type":"base"}"#;
        assert_eq!(checkpoint_problem(Some(base), true, true, "kafka"), None);
        assert_eq!(checkpoint_kind(base).as_deref(), Some("base"));
        assert_eq!(
            checkpoint_problem(None, true, true, "kafka").as_deref(),
            Some("no config.json")
        );
        assert_eq!(
            checkpoint_problem(Some(base), false, true, "kafka").as_deref(),
            Some("no *.safetensors weights")
        );
        assert_eq!(
            checkpoint_problem(Some(base), true, false, "kafka").as_deref(),
            Some(r"no speech_tokenizer\ folder")
        );
        let custom = r#"{"tts_model_type":"custom_voice","talker_config":{"spk_id":{"kafka":1,"bob":2}}}"#;
        assert_eq!(checkpoint_problem(Some(custom), true, true, "Kafka"), None);
        assert!(
            checkpoint_problem(Some(custom), true, true, "eve")
                .unwrap()
                .starts_with("no speaker 'eve'")
        );
        assert!(
            checkpoint_problem(Some(r#"{"tts_model_type":"x"}"#), true, true, "k")
                .unwrap()
                .contains("'x' model")
        );
        assert!(is_repo_id("Qwen/Qwen3-TTS-12Hz-1.7B-Base"));
        assert!(!is_repo_id(r"D:\models\run"));
        assert!(!is_repo_id("a/b/c"));
    }

    #[test]
    fn lexicon_and_fallback_rules() {
        assert_eq!(lexicon_action(false, false), Lexicon::Copy);
        assert_eq!(lexicon_action(true, true), Lexicon::Update);
        assert_eq!(lexicon_action(true, false), Lexicon::KeepEdited);
        let v = |k: &str, c: &str, l: &str| (k.to_string(), c.to_string(), l.to_string());
        let voices = vec![
            v("Other", "{1}", "407"),
            v("TTS_MS_EN-GB_HAZEL_11.0", "{2}", "809"),
            v("Ours", CLSID_T, "409"),
        ];
        assert_eq!(
            fallback_token(
                true,
                "HKEY_LOCAL_MACHINE\\SOFTWARE\\KafkaTTS\\Tokens\\k",
                &voices,
                CLSID_T
            )
            .as_deref(),
            Some("HKEY_LOCAL_MACHINE\\SOFTWARE\\KafkaTTS\\Tokens\\k")
        );
        assert!(
            fallback_token(false, "", &voices, CLSID_T)
                .unwrap()
                .ends_with("TTS_MS_EN-GB_HAZEL_11.0")
        );
        let none_english = vec![v("Ours", CLSID_T, "409"), v("De", "{1}", "407"), v("Us", "{3}", "409")];
        assert!(
            fallback_token(false, "", &none_english, CLSID_T)
                .unwrap()
                .ends_with("\\Us")
        );
        assert_eq!(fallback_token(false, "", &[v("Ours", CLSID_T, "409")], CLSID_T), None);
    }
    const CLSID_T: &str = "{fb2427b7-6214-4ca4-8b52-aaf531bd0ae1}";

    /// With ServerEngine rust the server is this exe too: it is no app that was open, nor one that started in the tray.
    #[test]
    fn what_a_process_of_the_exe_is() {
        let exe = r#""C:\Program Files\Koaxia TTS\Koaxia TTS.exe""#;
        for (args, want) in [
            ("", Role::App),
            (" --minimized", Role::App),
            (
                " --speak --voice \"Spoken Players Kafka\" --text \"the --server is up\"",
                Role::App,
            ),
            (" --server --python x k.py", Role::Server),
            (" --install --kit C:\\k", Role::Installer),
            (" --uninstall", Role::Installer),
            (" --install-step stop-app", Role::Installer),
            (" --setup --kit C:\\k", Role::Installer),
            (" --update --channel alpha --owner 12", Role::Updater),
        ] {
            assert_eq!(role(&format!("{exe}{args}")), want, "{args}");
        }
        assert_eq!(role(r"C:\k\true_kafka_tts.exe --server"), Role::Server);
        assert_eq!(role(r"C:\k\true_kafka_tts.exe"), Role::App);
        assert_eq!(role(""), Role::App);
    }

    #[test]
    fn a_window_follows_its_own_install_and_no_other() {
        let exe = r#""D:\Kafka Kit\kit\Koaxia TTS.exe""#;
        // Two independent 16-digit suffixes, drawn from the same OS source as setup's new_run.
        let names = crate::server::worker::fresh_key().unwrap();
        let (run, other) = names.split_at(16);
        let pid = 42;
        let own = window_run(pid, run);
        assert!(crate::setup::progress::is_run(&own));
        // The window that started the installer itself (get-kafka.ps1 opened it)
        let direct = format!(r#"{exe} --setup --kit "D:\雪 & co --watch kit" --fast-update"#);
        assert!(window_follows(&direct, pid, &own));
        assert!(!window_follows(&direct, pid + 1, &own));
        assert!(!window_follows(&direct, pid, run));
        assert!(!window_follows(&direct, pid, &own[..own.len() - 1]));
        let bad_digit = format!("{}z", &own[..own.len() - 1]);
        assert!(!window_follows(&direct, pid, &bad_digit));
        // The one the updater had opened, for this install and for no other
        let watching = format!(r#"{exe} --setup --kit "D:\雪 & co --watch kit" --watch "{run}""#);
        assert!(window_follows(&watching, pid, run));
        assert!(!window_follows(&watching, pid, other));
        assert!(window_follows(&watching, pid, &own), "Try again in that same window");
        assert!(!window_follows(&watching, pid + 1, &own));
        // Not the installer, the app, or a kit in a folder with a telling name
        for other in [
            format!(r"{exe} --install --kit D:\kit --window {run}"),
            exe.to_string(),
            format!("{exe} --minimized"),
            format!(r"{exe} --install --kit D:\--setup"),
            format!(r#"{exe} --install --kit "D:\kit --setup other""#),
            format!(r"{exe} --setup --kit D:\kit --watch"),
            String::new(),
        ] {
            assert!(!window_follows(&other, pid, &own), "{other}");
        }
    }

    #[test]
    fn what_became_of_the_engines_added_by_hand() {
        let v = |names: &[&str]| names.iter().map(|n| (*n).to_string()).collect::<Vec<_>>();
        assert_eq!(engines_note(&[], &[], &[]), None);
        assert_eq!(
            engines_note(&v(&["linked", "sovits", "tone"]), &[], &[]).unwrap(),
            "kept linked, sovits, tone"
        );
        let off = engines_note(&[], &v(&["mine"]), &[]).unwrap();
        assert!(
            off.starts_with("kept but turned off: mine (to use it, look through its files"),
            "{off}"
        );
        let all = engines_note(&v(&["a"]), &v(&["b"]), &v(&[r"C:\Old\server\engines\c"])).unwrap();
        assert!(all.contains("; not moved: C:\\Old\\server\\engines\\c"), "{all}");
        let json = r#"{"id": "sovits", "weights": "C:\\Program Files\\KafkaTTS\\server\\engines\\sovits\\v2.ckpt"}"#;
        let names = |json: &str, from: &str| names_folder(json, from, r"C:\Program Files\Koaxia TTS");
        assert!(names(json, r"C:\Program Files\KafkaTTS"));
        assert!(names(
            r#"{"weights": "c:/program files/kafkatts/x"}"#,
            r"C:\Program Files\KafkaTTS\"
        ));
        assert!(!names(
            r#"{"weights": "weights/v2.ckpt"}"#,
            r"C:\Program Files\KafkaTTS"
        ));
        assert!(!names(json, r"C:\Program Files\Kafka"));
    }

    #[test]
    fn another_engines_voice() {
        assert!(is_clsid("{0c4a3a5e-52a1-4b1e-9d1c-6f7a5e1b2c30}") && is_clsid(crate::install::names::CLSID));
        for bad in [
            "",
            "{}",
            "0c4a3a5e-52a1-4b1e-9d1c-6f7a5e1b2c30",
            r"{..\..\x}",
            "{0c4a3a5e-52a1-4b1e-9d1c-6f7a5e1b2c3}",
        ] {
            assert!(!is_clsid(bad), "{bad}");
        }
        assert_eq!(engine_file(r#""C:\Voices\engine.dll" "#), Some(r"C:\Voices\engine.dll"));
        assert_eq!(engine_file("sapi.dll"), None);
        assert_eq!(engine_file(""), None);
        let voice = |key: &str, name: &str, clsid: &str| (key.to_string(), name.to_string(), clsid.to_string());
        let orc = voice(
            "SpokenPlayers_orc_male",
            "Spoken Players Orc",
            "{0c4a3a5e-52a1-4b1e-9d1c-6f7a5e1b2c30}",
        );
        let ours = voice(
            "SpokenPlayers_kafka",
            "Spoken Players Kafka",
            crate::install::names::CLSID,
        );
        let zira = voice(
            "TTS_MS_EN-US_ZIRA_11.0",
            "Microsoft Zira",
            "{C64501F6-E6E6-451f-A150-25D0839BC510}",
        );
        let note = |key: &str, kept: bool, voices: &[(String, String, String)]| lost_voice_note(key, kept, voices);
        assert!(
            note("SpokenPlayers_kafka", false, &[ours.clone(), orc.clone()])
                .unwrap()
                .contains("voicepack's setup")
        );
        assert_eq!(
            note("SpokenPlayers_kafka", true, std::slice::from_ref(&orc)),
            None,
            "a copy is kept"
        );
        assert_eq!(
            note("KafkaTTS_Mine", false, &[orc]),
            None,
            "a voice by a name of its own"
        );
        assert_eq!(
            note("SpokenPlayers_kafka", false, &[ours, zira]),
            None,
            "no voicepack here"
        );
    }

    #[test]
    fn no_card_from_nvidia_smi() {
        let cards = |names: &[&str]| names.iter().map(|n| (*n).to_string()).collect::<Vec<_>>();
        let gone = no_gpu_line(&cards(&["AMD Radeon RX 7800 XT", "Microsoft Basic Render Driver"])).unwrap_err();
        assert!(gone.contains("No NVIDIA graphics card found (AMD Radeon RX 7800 XT"));
        let broken = no_gpu_line(&cards(&["NVIDIA GeForce RTX 3060"])).unwrap();
        assert!(broken.contains("driver") && broken.contains("RTX 3060"));
        assert!(no_gpu_line(&[]).is_err());
    }

    #[test]
    fn a_server_that_starts_its_worker_again_has_not_given_up() {
        use serde_json::json;
        let again = "the model worker stopped (exit code 1); starting it again in 5 s";
        assert!(!gave_up(
            &json!({"state": "error", "error": again, "worker": {"starts": 1}})
        ));
        assert!(!gave_up(
            &json!({"state": "error", "error": "no memory; trying again at 14:02"})
        ));
        assert!(gave_up(
            &json!({"state": "error", "error": again, "worker": {"starts": 3}})
        ));
        assert!(gave_up(
            &json!({"state": "error", "error": "the checkpoint is not a model"})
        ));
        assert!(gave_up(&json!({"state": "error"})));
    }

    /// The voice test can wait ten minutes for the model: the window says every 15 s what it waits for.
    #[test]
    fn what_the_voice_test_waits_for() {
        use serde_json::json;
        let at = |h: serde_json::Value, s| waiting_for(Some(&h), s);
        assert_eq!(waiting_for(None, 30), "the TTS server does not answer yet (30 s)");
        assert_eq!(
            at(json!({"state": "loading", "loading_s": 31, "last_load_s": 96}), 40),
            "loading Kafka's voice, ready in about 1 minute (40 s)"
        );
        assert_eq!(
            at(json!({"state": "loading", "loading_s": 31}), 75),
            "loading Kafka's voice, ready in a few minutes (75 s)"
        );
        assert_eq!(
            at(json!({"state": "stopping"}), 5),
            "the TTS server says stopping (5 s)"
        );
    }

    #[test]
    fn who_spoke_the_test_line() {
        let health = |qwen: u64, piper: u64| serde_json::json!({ "lines_by_voice": { "qwen": qwen, "piper": piper } });
        let (none, kafka, piper) = (health(3, 1), health(4, 1), health(3, 2));
        assert_eq!(who_spoke(Some(&none), Some(&kafka)), Spoke::Kafka);
        assert_eq!(who_spoke(Some(&none), Some(&piper)), Spoke::Piper);
        assert_eq!(
            who_spoke(Some(&none), Some(&none)),
            Spoke::NotTheServer,
            "the server said no line"
        );
        assert_eq!(who_spoke(Some(&none), None), Spoke::Unknown, "it did not answer");
        let old = serde_json::json!({ "state": "ready" });
        assert_eq!(
            who_spoke(Some(&old), Some(&old)),
            Spoke::Kafka,
            "a server that does not count"
        );
    }

    #[test]
    fn a_setup_is_its_publishers_only_under_a_root_the_whole_pc_trusts() {
        const WANTED: &str = "Microsoft Corporation";
        let problem = |signer| publisher_problem(signer, "NotSigned", WANTED).unwrap_or_default();
        assert_eq!(problem(Some((WANTED, true))), "");
        assert!(problem(Some((WANTED, false))).contains("only this Windows account trusts"));
        assert!(problem(Some(("Microsoft Corporation, Inc", true))).contains("by Microsoft Corporation, Inc"));
        assert!(problem(Some(("", true))).contains("not signed by Microsoft Corporation"));
        assert!(problem(None).contains("NotSigned"));
    }

    #[test]
    fn a_task_that_has_not_started_yet_has_not_ended() {
        const READY: i32 = 3;
        for (state, result) in [
            (READY, 267_011),
            (READY, 267_009),
            (READY, 267_045),
            (2, 0),
            (4, 0),
            (4, 267_009),
        ] {
            assert_eq!(task_ended(state, result), None, "{state} {result}");
        }
        assert_eq!(task_ended(READY, 0), Some(0));
        assert_eq!(task_ended(READY, 11), Some(11));
        assert_eq!(task_ended(READY, -2_147_024_894), Some(-2_147_024_894));
    }

    #[test]
    fn room_for_the_install_itself() {
        assert_eq!((install_needs_gb(false, false), install_needs_gb(true, false)), (13, 7));
        assert_eq!((install_needs_gb(false, true), install_needs_gb(true, true)), (7, 1));
    }

    #[test]
    fn the_end_of_what_a_program_said() {
        let said = "one\r\n\r\n  two  \n\u{1b}[31mthree\rfour\n\n";
        assert_eq!(last_lines(said, 2), vec!["[31mthree".to_string(), "four".to_string()]);
        assert_eq!(last_lines(said, 9).len(), 4);
        assert_eq!(last_lines("", 3), Vec::<String>::new());
    }

    #[test]
    fn a_program_says_in_its_headers_that_it_is_signed() {
        let mut program = vec![0; 0x400];
        program[0x3C] = 0x80;
        assert!(!carries_signature(&program));
        program[0x80 + 24 + 112 + 36] = 1;
        assert!(carries_signature(&program));
        assert!(
            carries_signature(&[0; 0x40]) && carries_signature(b""),
            "nobody can tell"
        );
    }

    #[test]
    fn a_kit_says_which_one_it_is_and_a_full_one_lists_its_files() {
        let root = std::env::temp_dir().join(format!("kafka-a-kit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let put = |file: &str, text: &str| {
            let to = root.join(file);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(to, text).unwrap();
        };
        let says = || kit_version_text(&root);
        put("server/requirements.txt", "");
        assert_eq!(says(), Err("kit-version.txt"));
        put("kit-version.txt", "\r\n");
        assert_eq!(says(), Err("kit-version.txt"), "it says nothing");
        put("kit-version.txt", "kit-v0.14.0 (abc)\r\n");
        assert_eq!(says(), Err("server/kafka_server.py"));
        put("server/kafka_server.py", "");
        assert_eq!(says().as_deref(), Ok("kit-v0.14.0 (abc)\r\n"));
        put("python/python.exe", "");
        assert_eq!(says(), Err("kit-manifest.txt"));
        put("kit-manifest.txt", "");
        assert!(says().is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_kit_behind_a_junction_is_read_from_where_it_is() {
        assert_eq!(plain_place(r"\\?\D:\KafkaKit\kit").as_deref(), Some(r"D:\KafkaKit\kit"));
        assert_eq!(plain_place(r"\\?\UNC\nas\share\kit"), None);
        assert_eq!(plain_place(r"\\?\Volume{0}\kit"), None);
        assert_eq!(plain_place(r"D:\kit"), None);
        assert_eq!(plain_place(""), None);
    }

    /// `GetFinalPathNameByHandleW`'s answer beside the path that was opened: any difference is a link on the way.
    #[test]
    fn an_open_file_is_where_its_path_says_or_not() {
        let p = r"C:\Users\Public\AppData\Local\KafkaTTS\app-quit.flag";
        assert!(same_place(p, &format!(r"\\?\{p}")));
        assert!(same_place(p, p));
        assert!(same_place(&p.to_uppercase(), &format!(r"\\?\{p}")));
        assert!(same_place(r"C:\K\", r"\\?\C:\K"));
        assert!(same_place(r"C:\", r"\\?\C:\"));
        assert!(same_place(
            r"\\nas\home\Desktop\a.lnk",
            r"\\?\UNC\nas\home\Desktop\a.lnk"
        ));
        assert!(same_place("C:/K/a", r"\\?\C:\K\a"));
        // Reached through a junction, a mounted folder or another drive letter
        assert!(!same_place(p, r"\\?\C:\Windows\System32\app-quit.flag"));
        assert!(!same_place(r"X:\K\a", r"\\?\C:\K\a"));
        assert!(!same_place(r"C:\K\a", r"\\?\UNC\nas\K\a"));
        assert!(!same_place(r"C:\K\a", r"\\?\C:\K\ab"));
        assert!(!same_place("", ""));
    }

    #[test]
    fn the_end_names_what_stayed_behind_and_what_was_set_aside() {
        assert_eq!(earlier_note(&[]), None);
        let one = [r"D:\Old".to_string(), r"d:\old".into()];
        assert_eq!(
            earlier_note(&one).as_deref(),
            Some(r"D:\Old is still there, with what did not move (the log lists it)")
        );
        let two = [r"D:\Old".to_string(), r"E:\Older".into()];
        assert!(
            earlier_note(&two)
                .unwrap()
                .starts_with(r"D:\Old, E:\Older are still there, ")
        );
        assert_eq!(aside_note(&[], r"D:\K\set aside"), None);
        let aside = ["My Tool.exe".to_string(), r"server\mine.py".into()];
        assert_eq!(
            aside_note(&aside, r"D:\K\set aside").as_deref(),
            Some(
                r"My Tool.exe, server\mine.py in D:\K\set aside: not the kit's, and nothing uses it there. Take out what you need and delete the rest"
            )
        );
    }

    #[test]
    fn start_with_windows_stays_as_the_player_had_it() {
        // Nothing installed; the box unticked; ticked; turned off in Task Manager; an install that stopped in between
        assert_eq!(start_with_windows(None, None, false), None);
        assert_eq!(start_with_windows(None, None, true), Some(false));
        assert_eq!(start_with_windows(Some(true), None, true), Some(true));
        assert_eq!(start_with_windows(Some(false), Some("on"), true), Some(false));
        assert_eq!(start_with_windows(None, Some("off"), false), Some(false));
        assert_eq!(start_with_windows(None, Some("On "), true), Some(true));
        assert_eq!(start_with_windows(None, Some("?"), false), None);
    }

    #[test]
    fn a_shortcut_says_where_it_leads() {
        let path = r"C:\Program Files\Koaxia TTS\Koaxia TTS.exe";
        let narrow = path.as_bytes();
        let wide: Vec<u8> = path.to_uppercase().encode_utf16().flat_map(u16::to_le_bytes).collect();
        let lnk = |inside: &[u8]| [&[0x4c, 0, 0, 0, 1][..], inside, &[0, 0, 9]].concat();
        assert!(shortcut_names(&lnk(narrow), path, narrow));
        assert!(
            shortcut_names(&lnk(&wide), path, narrow),
            "at an odd place, in capitals"
        );
        assert!(!shortcut_names(
            &lnk(br"C:\Program Files\KafkaTTS\Koaxia TTS.exe"),
            path,
            narrow
        ));
        assert!(!shortcut_names(&[], path, narrow) && !shortcut_names(&lnk(b"x"), "", b""));
        // Any kit's, by any name the app or its guide ever had; a shortcut of the player's own only shares its name with one
        assert!(names_a_kit(&lnk(narrow)) && names_a_kit(&lnk(br"C:\Kafka\TUTORIAL.html")));
        assert!(!names_a_kit(&lnk(br"C:\My clips\Koaxia TTS")) && !names_a_kit(&[]));
    }

    #[test]
    fn small_parsers() {
        assert_eq!(
            parse_gpu_line("NVIDIA GeForce RTX 4090, 566.36, 24564"),
            Some(("NVIDIA GeForce RTX 4090".into(), "566.36".into(), 24564.0))
        );
        assert_eq!(parse_gpu_line("No devices were found"), None);
        assert!(torch_too_old("RuntimeError: CUDA error: no kernel image is available"));
        assert!(!torch_too_old("ImportError: DLL load failed"));
        assert_eq!(kit_version_label("kit-v0.13.3 (abc)\r\nmore"), "kit-v0.13.3 (abc)");
        let sha = "ab".repeat(32);
        assert_eq!(
            sha256_from_text(&format!("{sha}  KafkaTTS_update.zip\n")),
            Some(sha.to_ascii_uppercase())
        );
        assert_eq!(sha256_from_text("not a hash"), None);
        assert_eq!(hex_upper(&[0, 255, 16]), "00FF10");
        assert_eq!(
            image_name(r"C:\Program Files\Koaxia TTS\Koaxia TTS.exe"),
            "koaxia tts.exe"
        );
        assert_eq!(xml_escape("a<b>&\"'\u{1}"), "a&lt;b&gt;&amp;&quot;&apos;");
    }
}

#[cfg(test)]
mod move_tests {
    use super::*;

    #[test]
    fn every_path_in_the_old_folder_changes_and_the_cut_is_byte_safe() {
        let cmd = "command = C:\\K\\python\\python.exe -m venv C:\\K\\venv\n";
        assert_eq!(
            rewrite_venv_cfg(cmd, r"C:\K", r"D:\İ\Koaxia TTS").as_deref(),
            Some("command = D:\\İ\\Koaxia TTS\\python\\python.exe -m venv D:\\İ\\Koaxia TTS\\venv\r\n")
        );
        assert_eq!(
            rewrite_venv_cfg(
                "home = C:\\Python312\ncommand = C:\\Python312\\python.exe -m venv C:\\K\\venv\n",
                r"C:\K",
                "D:\\N"
            ),
            None
        );
        assert_eq!(
            under_dir(
                r"C:\Program Files\KafkaTTS\kafka_sapi.dll",
                r"c:\program files\kafkatts\"
            ),
            Some(r"\kafka_sapi.dll")
        );
        assert_eq!(under_dir(r"C:\KafkaTTS2\a", r"C:\KafkaTTS"), None);
        assert_eq!(under_dir(r"C:\KafkaTTS", r"C:\KafkaTTS"), Some(""));
        assert_eq!(strip_prefix_ci("İabc", "i"), None);
    }

    /// A player may choose a folder inside the one the kit is in now, and what moves is asked about more than once.
    #[test]
    fn what_is_in_the_new_folder_already_does_not_move_again() {
        let (old, new) = (r"C:\Program Files\KafkaTTS", r"C:\Program Files\KafkaTTS\Koaxia TTS");
        let cfg =
            |dir: &str| format!("home = {dir}\\python\r\ncommand = {dir}\\python\\python.exe -m venv {dir}\\venv\r\n");
        assert_eq!(rewrite_venv_cfg(&cfg(old), old, new), Some(cfg(new)));
        assert_eq!(rewrite_venv_cfg(&cfg(new), old, new), None);
        let half = format!("command = {new}\\python\\python.exe -m venv {old}\\venv\n");
        assert_eq!(rewrite_venv_cfg(&half, old, new), None, "it starts with the new one");
        let beside = |dir: &str| format!("home = {dir}\\Koaxia TTS 2\\python\r\n");
        assert_eq!(
            rewrite_venv_cfg(&beside(old), old, new),
            Some(beside(new)),
            "only starts like it"
        );
        // A name that goes on where the old one ends, after a space too
        let (short, long) = (r"D:\Koaxia", r"D:\Koaxia TTS");
        assert_eq!(rewrite_venv_cfg(&cfg(short), short, long), Some(cfg(long)));
        assert_eq!(rewrite_venv_cfg(&cfg(long), short, long), None);
        assert_eq!(rewrite_venv_cfg(&cfg(long), long, short), Some(cfg(short)));
        assert_eq!(moved_path(r"D:\Koaxia TTS\a.dll", short, long), None);
        // Out of a folder into the one around it: everything in the old one moves
        assert_eq!(rewrite_venv_cfg(&cfg(new), new, old), Some(cfg(old)));
        assert_eq!(
            moved_path(&format!("{old}\\a.dll"), old, new),
            Some(format!("{new}\\a.dll"))
        );
        assert_eq!(moved_path(&format!("{new}\\a.dll"), old, new), None);
        assert_eq!(
            moved_path(&format!("{new}\\a.dll"), new, old),
            Some(format!("{old}\\a.dll"))
        );
        assert_eq!(moved_path(r"D:\a.dll", old, new), None);
        let engine = |dir: &str| format!(r#"{{"weights": "{}/w.bin"}}"#, dir.replace('\\', "/"));
        assert!(names_folder(&engine(old), old, new) && !names_folder(&engine(new), old, new));
        assert!(names_folder(&engine(new), new, old));
        let both = engine(new) + &engine(old);
        assert!(names_folder(&both, old, new));
    }
}

#[cfg(test)]
mod dist_info_tests {
    use super::*;

    #[test]
    fn package_folders_read_as_the_probe_reads_them() {
        assert_eq!(
            dist_info_name("torch-2.10.0+cu128.dist-info"),
            Some(("torch".into(), "2.10.0+cu128".into()))
        );
        assert_eq!(
            dist_info_name("faster_qwen3_tts-0.5.4.dist-info"),
            Some(("faster-qwen3-tts".into(), "0.5.4".into()))
        );
        assert_eq!(
            dist_info_name("Piper_TTS-1.9.0.dist-info"),
            Some(("piper-tts".into(), "1.9.0".into()))
        );
        assert_eq!(dist_info_name("torch"), None);
        assert_eq!(dist_info_name("x.dist-info"), None);
        let have: HashMap<String, String> = [
            "torch-2.10.0+cu128.dist-info",
            "torchaudio-2.10.0+cu128.dist-info",
            "faster_qwen3_tts-0.5.4.dist-info",
            "transformers-5.15.1+koaxia.1.dist-info",
            "piper_tts-1.9.0.dist-info",
            "qwen_tts_hf-0.1.1.post1+koaxia.1.dist-info",
            "accelerate-1.12.0+koaxia.1.dist-info",
        ]
        .iter()
        .filter_map(|f| dist_info_name(f))
        .collect();
        assert_eq!(have.len(), kit_pins().len());
        assert_eq!(pin_mismatch(&have, kit_pins()), None);

        let mut stale = have.clone();
        stale.remove("accelerate");
        assert_eq!(
            pin_mismatch(&stale, kit_pins()),
            Some(("accelerate", "".into(), "1.12.0+koaxia.1"))
        );
        stale.insert("accelerate".into(), "1.12.0".into());
        assert_eq!(
            pin_mismatch(&stale, kit_pins()),
            Some(("accelerate", "1.12.0".into(), "1.12.0+koaxia.1"))
        );
    }
}

//! The update check: GitHub's releases list, the update channel, and what the update banner says. A port of
//! `Start-UpdateCheck`, `Complete-UpdateCheck`, `Show-UpdateBanner`, `Get-UpdateChannel` and the
//! `UpdateNowBtn` handler in `install/helper-ui.ps1` (the update selection itself is
//! [`crate::version::select_kit_update`]).
//!
//! The check runs at start, every 30 minutes while the window can be seen, and on demand (the top bar's
//! button, the tray menu's Check for updates, a change of channel). Only a check asked for by hand says
//! "up to date" or "failed"; one on its own shows the banner only for an update, and not for one the player
//! dismissed. Download update runs get-kafka.ps1, the same one-liner as the WPF app: it downloads the kit and
//! runs its installer, which closes this app first (the exit event).

use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::kit_progress::KitProgress;
use crate::version::{Installed, UNFINISHED, format_kit_version, kit_to_offer};

/// Where the releases are: `https://api.github.com/repos/T-J-X/Koaxia-TTS/releases?per_page=50`.
pub const RELEASES_HOST: &str = "api.github.com";
pub const RELEASES_PATH: &str = "/repos/T-J-X/Koaxia-TTS/releases?per_page=50";
/// GitHub refuses a request with no User-Agent.
pub const USER_AGENT: &str = "Koaxia-TTS-App";
/// How long the whole check may take (the WPF app gave up after 45 s).
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(45);
/// The largest releases list read (50 releases with their assets are a few hundred kilobytes).
pub const MAX_RELEASES_BYTES: usize = 8 * 1024 * 1024;
/// The check on its own, while the window can be seen.
pub const CHECK_EVERY: Duration = Duration::from_secs(30 * 60);
/// The registry value (`HKCU\SOFTWARE\KafkaTTS\UpdateChannel`).
pub const CHANNEL_VALUE: &str = "UpdateChannel";
/// The one-line installer Download update runs.
pub const GET_KAFKA_URL: &str = "https://raw.githubusercontent.com/T-J-X/Koaxia-TTS/main/get-kafka.ps1";

const DOT: char = '\u{00B7}';

/// Which releases count: `alpha` takes pre-releases, `stable` skips them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Alpha,
    Stable,
}

impl Channel {
    /// `Get-UpdateChannel` / `Set-UpdateChannel`: `stable` (any case, spaces round it) is stable; anything
    /// else, or nothing, is alpha.
    pub fn parse(text: Option<&str>) -> Channel {
        match text {
            Some(t) if t.trim().eq_ignore_ascii_case("stable") => Channel::Stable,
            _ => Channel::Alpha,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Alpha => "alpha",
            Channel::Stable => "stable",
        }
    }

    /// The channel button's other choice.
    pub fn other(self) -> Channel {
        match self {
            Channel::Alpha => Channel::Stable,
            Channel::Stable => Channel::Alpha,
        }
    }
}

/// What the banner shows: `checking`, `ready`, `current` or `failed` (its tone: blue, green, blue, amber).
/// Titles are in sentence case; the banner's label style sets them in capitals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Banner {
    pub state: &'static str,
    pub title: String,
    pub desc: String,
}

/// What a check found, for the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UpdateView {
    pub channel: Channel,
    /// The banner to show, or `None` to leave it as it is (a check on its own that found nothing, or an update
    /// the player dismissed).
    pub banner: Option<Banner>,
    /// The tag of the update that is ready (the top bar's dot), or `None`.
    pub available: Option<String>,
    /// What this offer is called when its card is put away with Later (`dismissed` at the next check). Not the tag alone for
    /// an install that stopped part way: the card of the update it came from may have been put away while that ran.
    pub offer: Option<String>,
    /// The channel that update is on ([`kit_to_offer`]).
    #[serde(skip)]
    pub on: Channel,
    /// The top bar button's tooltip.
    pub tooltip: String,
    /// What is installed, as it reads ("Alpha 0.12.2"), or "".
    pub installed: String,
    /// GitHub could not be read: the page keeps what an earlier check found (as the WPF app did).
    pub failed: bool,
}

/// The banner while a check asked for by hand runs.
pub fn checking_banner(channel: Channel) -> Banner {
    Banner {
        state: "checking",
        title: format!("Checking for updates  {DOT}  {} channel", title_case(channel.as_str())),
        desc: "Asking GitHub Releases for the newest kit...".into(),
    }
}

/// The top bar button's tooltip with nothing ready.
pub fn idle_tooltip(channel: Channel) -> String {
    format!("Check for updates ({} channel)", channel.as_str())
}

/// `Complete-UpdateCheck`. `releases`: GitHub's list, or `None` when it could not be read. `installed`: the
/// installed kit. `manual`: the player asked (the banner says "up to date" or "failed" too).
/// `dismissed`: the offer the player closed the banner on (a check on its own does not show it again).
pub fn complete_check(
    releases: Option<&Value>,
    installed: &Installed,
    channel: Channel,
    manual: bool,
    dismissed: Option<&str>,
) -> UpdateView {
    let installed_name = format_kit_version(&installed.tag);
    let mut view = UpdateView {
        channel,
        banner: None,
        available: None,
        offer: None,
        on: channel,
        tooltip: idle_tooltip(channel),
        installed: installed_name.clone(),
        failed: false,
    };
    // An answer that is not a list is a failure too (GitHub's "rate limited" object).
    let Some(list) = releases.filter(|r| r.is_array()) else {
        view.failed = true;
        if manual {
            view.banner = Some(Banner {
                state: "failed",
                title: "Update check failed".into(),
                desc: "Could not read GitHub Releases just now. Try again in a moment.".into(),
            });
        }
        return view;
    };
    // The installer in the exe stopped part way (it says so in kit-version.txt)
    let unfinished = installed.unfinished();
    match kit_to_offer(list, installed, channel) {
        Some((tag, on)) => {
            let name = Some(format_kit_version(&tag))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| tag.clone());
            let offer = match unfinished {
                true => format!("{UNFINISHED} {tag}"),
                false => tag.clone(),
            };
            view.tooltip = format!("Update ready: {name} (click to see it)");
            view.on = on;
            if manual || dismissed != Some(offer.as_str()) {
                let from = if installed_name.is_empty() {
                    String::new()
                } else {
                    format!("You have {installed_name}. ")
                };
                view.banner = Some(if unfinished {
                    Banner {
                        state: "ready",
                        title: format!("Install not finished  {DOT}  {name}"),
                        desc: "The last install stopped part way. Download update finishes it.".into(),
                    }
                } else {
                    Banner {
                        state: "ready",
                        title: format!("Update ready  {DOT}  {name}"),
                        desc: format!(
                            "{from}A fast update from the {} channel keeps your voice model and settings.",
                            channel.as_str()
                        ),
                    }
                });
            }
            view.offer = Some(offer);
            view.available = Some(tag);
        }
        None if unfinished => {
            view.offer = Some(UNFINISHED.into());
            if manual || dismissed != Some(UNFINISHED) {
                view.banner = Some(Banner {
                    state: "failed",
                    title: "Install not finished".into(),
                    desc: "The last install stopped part way, and GitHub has no kit that finishes it just now. Try again later.".into(),
                });
            }
        }
        None if manual => {
            let label = if installed_name.is_empty() {
                "newest".to_string()
            } else {
                installed_name
            };
            view.banner = Some(Banner {
                state: "current",
                title: format!("Up to date  {DOT}  {label}"),
                desc: format!("Nothing newer is ready on the {} channel.", channel.as_str()),
            });
        }
        None => {}
    }
    view
}

/// Reads GitHub's answer: the releases list, or why not. `status` is the HTTP status.
pub fn read_releases(status: u16, body: &[u8]) -> Result<Value, String> {
    if status != 200 {
        return Err(format!("GitHub answered {status}"));
    }
    let value: Value = serde_json::from_slice(body).map_err(|e| format!("GitHub's answer is not JSON: {e}"))?;
    if !value.is_array() {
        return Err("GitHub's answer is not a list of releases".into());
    }
    Ok(value)
}

/// The PowerShell command Download update runs (`UpdateNowBtn`): the channel for get-kafka.ps1, and
/// `KAFKA_KIT_PAUSE`, by which the script knows that the app started it and words what to do next for a player who has
/// seen no line to paste. The channel is one of two fixed words, so nothing from outside reaches the command.
///
/// The app runs it without a console window ([`UPDATE_CONSOLE_LOG`] takes what it says) and with nothing to read from: a
/// question of the script's, and its "Press Enter" after a stop, get an empty answer at once instead of waiting where
/// nobody can see. Its download window, the installer's own window and the app's banner say how it goes.
pub fn update_command(channel: Channel) -> String {
    format!(
        "$env:KAFKA_UPDATE_CHANNEL='{}'; $env:KAFKA_KIT_PAUSE='1'; irm {GET_KAFKA_URL} | iex",
        channel.as_str()
    )
}

/// The arguments for `powershell.exe` that run [`update_command`].
pub fn update_args(channel: Channel) -> [String; 5] {
    [
        "-NoProfile".into(),
        "-ExecutionPolicy".into(),
        "Bypass".into(),
        "-Command".into(),
        update_command(channel),
    ]
}

/// In the app's data folder: everything the PowerShell of Download update wrote, which runs without a window.
pub const UPDATE_CONSOLE_LOG: &str = "update_console.log";

/// Of that log, at most this much from its end is read.
pub const CONSOLE_LOG_END: u64 = 64 << 10;

/// Why a get-kafka.ps1 that nobody could see ended without installing, from what it wrote (`text`: the end of
/// [`UPDATE_CONSOLE_LOG`]): its `STOPPED:` lines (what failed, and "Do this: ..."), which it prints before it ends. Else,
/// when PowerShell itself failed (the script did not even come down), that error's message. Else what the script said
/// after the title of its last step, three lines at most. Colour codes, a question it asked of nobody and the banner's
/// box are left out. `None`: it wrote nothing that can be read.
pub fn console_says(text: &str) -> Option<String> {
    // (only the frame and title of a step carry colour codes: `Step` writes them, `Say` leaves colour to the console)
    let lines: Vec<(String, bool)> = text
        .lines()
        .map(|raw| (readable(raw), raw.contains('\u{1b}')))
        .collect();
    const MARK: &str = "STOPPED:";
    let said = match lines.iter().rposition(|(line, _)| line.starts_with(MARK)) {
        // (the script ends them with an empty line)
        Some(at) => lines[at..]
            .iter()
            .map(|(line, _)| line.as_str())
            .take_while(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join(" ")[MARK.len()..]
            .trim()
            .to_string(),
        None => {
            let from = lines.iter().rposition(|(_, step)| *step).map_or(0, |at| at + 1);
            let after: Vec<&str> = lines[from..].iter().map(|(line, _)| line.as_str()).collect();
            match after.iter().position(|line| line.starts_with("+ CategoryInfo")) {
                Some(at) => error_message(&after[..at]),
                None => {
                    // (a line that ends in a colon is a question it asked, of nobody)
                    let mut last: Vec<&str> = after
                        .iter()
                        .rev()
                        .filter(|line| line.chars().any(char::is_alphabetic) && !line.ends_with(':'))
                        .take(3)
                        .copied()
                        .collect();
                    last.reverse();
                    last.join(" ")
                }
            }
        }
    };
    (!said.is_empty()).then_some(said)
}

/// The message of an error as Windows PowerShell prints it, from the lines above its `+ CategoryInfo`: the message
/// (which a narrow console breaks into lines), one line that says where (in the language of Windows), then lines that
/// begin with a plus.
fn error_message(above: &[&str]) -> String {
    let mut end = above.len();
    while end > 0 && above[end - 1].starts_with('+') {
        end -= 1;
    }
    let message = &above[..end.saturating_sub(1)];
    let from = message.iter().rposition(|line| line.is_empty()).map_or(0, |at| at + 1);
    message[from..].join(" ")
}

/// One line of a console as words: no colour codes, no control characters, and nothing of a drawn box (which the
/// console's code page may have turned into characters that stand for nothing).
fn readable(line: &str) -> String {
    without_escapes(line)
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !('\u{2500}'..='\u{25ff}').contains(c) && *c != '\u{fffd}')
        .collect::<String>()
        .trim()
        .to_string()
}

/// The line get-kafka.ps1 writes once the installer it started has installed the kit.
const SCRIPT_DONE: &str = "KOAXIA TTS // DONE";
/// What it says when the player closed the installer's window before the install began.
const SCRIPT_CANCELLED: &str = "Installation was cancelled before starting.";
/// How both of its sentences end that say the newest kit (or a newer one) is installed.
const SCRIPT_CURRENT: &str = ": nothing to download.";
/// A script that ended without a word that can be read.
const SCRIPT_SILENT: &str = "The update ended without saying why. What it has is kept for the next try.";
/// The player closed its download window, the one thing of it they could close.
pub const SCRIPT_CLOSED: &str = "The download window was closed. What it has is kept for the next try.";

/// How a get-kafka.ps1 that ran without a window ended, while this app is still here (an install that begins closes
/// the app).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptEnd {
    /// The kit is installed: there is nothing to say.
    Installed,
    /// The newest kit was installed already: nothing was downloaded.
    Current,
    /// The player closed the installer before it began: what the banner says. They know, so nothing calls them.
    Cancelled(String),
    /// It stopped: why.
    Stopped(String),
}

/// Reads that end. `log_end`: the end of what the script wrote. `file`: its own progress file, when it wrote one in
/// this run (it does when its download window opened). The file's reason comes first: it is the same sentence, and
/// not in a console's code page.
pub fn script_end(log_end: &str, file: Option<&KitProgress>) -> ScriptEnd {
    let plain = without_escapes(log_end);
    // Step prints one marker before its heading. The OEM code page can turn that marker into a question mark.
    // A stop that quotes the heading (or a folder named like it) is still a stop.
    if plain.lines().any(|line| {
        line.trim()
            .strip_suffix(SCRIPT_DONE)
            .is_some_and(|mark| mark.trim().chars().count() <= 1)
    }) {
        return ScriptEnd::Installed;
    }
    let said = || console_says(log_end).unwrap_or_else(|| SCRIPT_SILENT.into());
    match file {
        Some(file) if file.failed => return ScriptEnd::Stopped(file.error.clone().unwrap_or_else(said)),
        Some(file) if file.current => return ScriptEnd::Current,
        _ => {}
    }
    // (the last lines count: a second run for the full kit writes into the same file)
    let last = plain
        .lines()
        .rev()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(4);
    for line in last {
        if line == SCRIPT_CANCELLED {
            return ScriptEnd::Cancelled(SCRIPT_CANCELLED.into());
        }
        if line.ends_with(SCRIPT_CURRENT) {
            return ScriptEnd::Current;
        }
    }
    ScriptEnd::Stopped(said())
}

/// Whether `command_line` is the download window of the get-kafka.ps1 that runs as process `owner`: the PowerShell
/// that script starts with `download-ui.ps1 ... -OwnerPid <its own id>`.
pub fn is_download_window(command_line: &str, owner: u32) -> bool {
    let words = crate::server::cli::split_command_line(command_line);
    // Only the script and its arguments count. A command mentioning the file or a folder named like it is not the
    // window, and ending such a command is not a request to stop the download.
    let mut args = words.iter().skip(1);
    loop {
        let Some(arg) = args.next() else { return false };
        match arg.to_ascii_lowercase().as_str() {
            "-file" => break,
            "-sta" | "-noprofile" => {}
            "-executionpolicy" | "-windowstyle" => {
                args.next();
            }
            _ => return false,
        }
    }
    let Some(path) = args.next() else { return false };
    if !path
        .rsplit(['\\', '/'])
        .next()
        .is_some_and(|name| name.eq_ignore_ascii_case("download-ui.ps1"))
    {
        return false;
    }
    args.any(|arg| arg.eq_ignore_ascii_case("-OwnerPid"))
        && args.next().is_some_and(|pid| pid.parse::<u32>() == Ok(owner))
}

/// The tray's balloon when an update stops while the window is out of sight: the banner says why.
pub const STOPPED_BALLOON: (&str, &str) = ("Update stopped", "Open Koaxia TTS to see why, and to try again.");

/// `text` without a terminal's escape sequences (`ESC [ ... letter`: the colours get-kafka.ps1 writes).
fn without_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
        } else if chars.peek() == Some(&'[') {
            chars.next();
            // (parameters, then one final character from `@` to `~`)
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
    }
    out
}

fn title_case(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Reads GitHub's releases list over HTTPS (WinHTTP: the system's proxy and certificate store), within
/// [`CHECK_TIMEOUT`] in all: the request runs on a thread of its own, and a request still going then (a slow proxy
/// discovery, a body that trickles) is left to end by itself while the check reports it took too long.
#[cfg(windows)]
pub fn fetch_releases() -> Result<Value, String> {
    let (send, answer) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("update-check".into())
        .spawn(move || {
            let _ = send.send(get_releases());
        })
        .map_err(|e| format!("the update check could not start: {e}"))?;
    let got = answer
        .recv_timeout(CHECK_TIMEOUT)
        .map_err(|_| format!("GitHub did not answer within {} s", CHECK_TIMEOUT.as_secs()))?;
    let (status, body) = got.map_err(|e| format!("GitHub could not be reached: {e}"))?;
    read_releases(status, &body)
}

/// GitHub's releases list as it answers: the status and the body. Each of the request's phases gets a quarter of
/// [`CHECK_TIMEOUT`], so together they stay within it, and so does the body's reading.
#[cfg(windows)]
pub(crate) fn get_releases() -> std::io::Result<(u16, Vec<u8>)> {
    let deadline = std::time::Instant::now() + CHECK_TIMEOUT;
    let url = crate::server::hf_http::parse_url(&format!("https://{RELEASES_HOST}{RELEASES_PATH}"))
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    let accept = "Accept: application/vnd.github+json";
    let reply = crate::win::winhttp::get(&url, USER_AGENT, &[accept], CHECK_TIMEOUT / 4)?;
    let status = reply.status;
    Ok((status, reply.read_all(MAX_RELEASES_BYTES, deadline)?))
}

#[cfg(not(windows))]
pub fn fetch_releases() -> Result<Value, String> {
    Err("the update check runs on Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn releases() -> Value {
        json!([
            {"tag_name": "kit-v0.13.0", "draft": false, "prerelease": true, "published_at": "2026-12-20T00:00:00Z", "assets": [{"name": "kit.json"}]},
            {"tag_name": "kit-v0.12.3", "draft": false, "prerelease": false, "published_at": "2026-12-01T00:00:00Z", "assets": [{"name": "kit.json"}]},
            {"tag_name": "kit-v0.14.0", "draft": true, "prerelease": true, "assets": [{"name": "kit.json"}]}
        ])
    }

    #[test]
    fn the_channel_reads_as_the_powershell_does() {
        assert_eq!(Channel::parse(None), Channel::Alpha);
        assert_eq!(Channel::parse(Some("")), Channel::Alpha);
        assert_eq!(Channel::parse(Some(" Stable ")), Channel::Stable);
        assert_eq!(Channel::parse(Some("STABLE")), Channel::Stable);
        assert_eq!(Channel::parse(Some("beta")), Channel::Alpha);
        assert_eq!(Channel::Alpha.other(), Channel::Stable);
        assert_eq!(Channel::Stable.other().as_str(), "alpha");
        assert_eq!(serde_json::to_value(Channel::Stable).unwrap(), json!("stable"));
    }

    #[test]
    fn checking_says_the_channel() {
        let b = checking_banner(Channel::Stable);
        assert_eq!(b.state, "checking");
        assert_eq!(b.title, "Checking for updates  \u{00B7}  Stable channel");
        assert_eq!(b.desc, "Asking GitHub Releases for the newest kit...");
        assert_eq!(idle_tooltip(Channel::Alpha), "Check for updates (alpha channel)");
    }

    #[test]
    fn an_install_that_stopped_part_way_is_offered_again() {
        let list = json!([
            {"tag_name": "kit-v0.13.7", "prerelease": true, "assets": [{"name": "kit.json"}]},
            {"tag_name": "kit-v8", "prerelease": false, "assets": [{"name": "kit.json"}]}
        ]);
        let stopped = Installed {
            tag: UNFINISHED.into(),
            stopped: Some("kit-v0.13.7".into()),
        };
        let check = |channel, dismissed| complete_check(Some(&list), &stopped, channel, false, dismissed);
        for channel in [Channel::Alpha, Channel::Stable] {
            let v = check(channel, None);
            assert_eq!(v.available.as_deref(), Some("kit-v0.13.7"));
            assert_eq!((v.channel, v.on), (channel, Channel::Alpha));
            let b = v.banner.unwrap();
            assert_eq!(b.state, "ready");
            assert_eq!(b.title, "Install not finished  \u{00B7}  Alpha 0.13.7");
            assert!(b.desc.contains("Download update finishes it"), "{}", b.desc);
        }
        // Later on the card of the update that then stopped does not hide this; Later on this one does
        let v = check(Channel::Alpha, Some("kit-v0.13.7"));
        assert!(v.banner.is_some());
        let quiet = check(Channel::Alpha, v.offer.as_deref());
        assert_eq!(quiet.banner, None);
        assert_eq!(quiet.available.as_deref(), Some("kit-v0.13.7"));
        // No kit that finishes it: never "up to date"
        let none = |manual, dismissed| complete_check(Some(&json!([])), &stopped, Channel::Alpha, manual, dismissed);
        let v = none(false, None);
        assert_eq!(v.available, None);
        assert_eq!(v.banner.clone().unwrap().title, "Install not finished");
        assert_eq!(none(true, None).banner, v.banner);
        assert_eq!(none(false, v.offer.as_deref()).banner, None);
    }

    #[test]
    fn an_update_shows_ready_with_what_is_installed() {
        let list = releases();
        let v = complete_check(
            Some(&list),
            &"kit-v0.12.2 (abc1234)".into(),
            Channel::Alpha,
            false,
            None,
        );
        assert_eq!(v.available.as_deref(), Some("kit-v0.13.0"));
        assert_eq!(v.installed, "Alpha 0.12.2");
        assert_eq!(v.tooltip, "Update ready: Alpha 0.13.0 (click to see it)");
        let b = v.banner.unwrap();
        assert_eq!(b.state, "ready");
        assert_eq!(b.title, "Update ready  \u{00B7}  Alpha 0.13.0");
        assert_eq!(
            b.desc,
            "You have Alpha 0.12.2. A fast update from the alpha channel keeps your voice model and settings."
        );
        // Stable skips the pre-release.
        let v = complete_check(Some(&list), &"kit-v0.12.2".into(), Channel::Stable, false, None);
        assert_eq!(v.available.as_deref(), Some("kit-v0.12.3"));
        assert!(v.banner.unwrap().desc.contains("from the stable channel"));
        // Nothing installed says which: the banner leaves "You have" out.
        let v = complete_check(Some(&list), &"".into(), Channel::Alpha, false, None);
        assert!(v.banner.unwrap().desc.starts_with("A fast update"));
    }

    #[test]
    fn a_dismissed_update_stays_dismissed_until_asked() {
        let list = releases();
        let on_its_own = complete_check(
            Some(&list),
            &"kit-v0.12.2".into(),
            Channel::Alpha,
            false,
            Some("kit-v0.13.0"),
        );
        assert_eq!(on_its_own.banner, None);
        assert_eq!(
            on_its_own.available.as_deref(),
            Some("kit-v0.13.0"),
            "the top bar's dot stays"
        );
        let asked = complete_check(
            Some(&list),
            &"kit-v0.12.2".into(),
            Channel::Alpha,
            true,
            Some("kit-v0.13.0"),
        );
        assert_eq!(asked.banner.unwrap().state, "ready");
        // A newer one than the dismissed one shows.
        let other = complete_check(
            Some(&list),
            &"kit-v0.12.2".into(),
            Channel::Alpha,
            false,
            Some("kit-v0.12.3"),
        );
        assert_eq!(other.banner.unwrap().state, "ready");
    }

    #[test]
    fn up_to_date_only_when_asked() {
        let list = releases();
        let v = complete_check(Some(&list), &"kit-v0.13.0".into(), Channel::Alpha, false, None);
        assert_eq!((v.banner, v.available), (None, None));
        assert_eq!(v.tooltip, "Check for updates (alpha channel)");
        let v = complete_check(Some(&list), &"kit-v0.13.0".into(), Channel::Alpha, true, None);
        let b = v.banner.unwrap();
        assert_eq!(b.state, "current");
        assert_eq!(b.title, "Up to date  \u{00B7}  Alpha 0.13.0");
        assert_eq!(b.desc, "Nothing newer is ready on the alpha channel.");
        let v = complete_check(Some(&json!([])), &"".into(), Channel::Stable, true, None);
        assert_eq!(v.banner.unwrap().title, "Up to date  \u{00B7}  newest");
    }

    #[test]
    fn a_failed_check_says_so_only_when_asked() {
        let quiet = complete_check(None, &"kit-v0.12.2".into(), Channel::Alpha, false, None);
        assert_eq!((quiet.banner, quiet.failed), (None, true));
        assert!(!complete_check(Some(&releases()), &"kit-v0.12.2".into(), Channel::Alpha, false, None).failed);
        let b = complete_check(None, &"kit-v0.12.2".into(), Channel::Alpha, true, None)
            .banner
            .unwrap();
        assert_eq!(b.state, "failed");
        assert_eq!(b.title, "Update check failed");
        // GitHub's "rate limited" object is not a list: a failure, not "up to date".
        let limited = json!({"message": "API rate limit exceeded"});
        assert_eq!(
            complete_check(Some(&limited), &"kit-v0.12.2".into(), Channel::Alpha, true, None)
                .banner
                .unwrap()
                .state,
            "failed"
        );
    }

    #[test]
    fn githubs_answer_is_read_carefully() {
        assert!(read_releases(200, br#"[{"tag_name": "kit-v0.13.0"}]"#).is_ok());
        assert_eq!(read_releases(403, b"{}").unwrap_err(), "GitHub answered 403");
        assert!(read_releases(200, b"<html>").unwrap_err().contains("not JSON"));
        assert!(
            read_releases(200, br#"{"message": "x"}"#)
                .unwrap_err()
                .contains("not a list")
        );
    }

    #[test]
    fn download_update_runs_the_one_liner_with_the_channel() {
        assert_eq!(
            update_command(Channel::Stable),
            "$env:KAFKA_UPDATE_CHANNEL='stable'; $env:KAFKA_KIT_PAUSE='1'; \
             irm https://raw.githubusercontent.com/T-J-X/Koaxia-TTS/main/get-kafka.ps1 | iex"
        );
        let args = update_args(Channel::Alpha);
        assert_eq!(&args[..4], ["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command"]);
        assert!(args[4].contains("KAFKA_UPDATE_CHANNEL='alpha'"));
        // The same command as helper-ui.ps1's UpdateNowBtn.
        let helper = include_str!("../../../install/helper-ui.ps1");
        assert!(helper.contains(
            "`$env:KAFKA_UPDATE_CHANNEL='$ch'; `$env:KAFKA_KIT_PAUSE='1'; irm https://raw.githubusercontent.com/T-J-X/Koaxia-TTS/main/get-kafka.ps1 | iex"
        ));
        assert!(helper.contains("'https://api.github.com/repos/T-J-X/Koaxia-TTS/releases?per_page=50'"));
    }

    /// The title of a step as get-kafka.ps1's `Step` writes it: an empty line, the frame, the title, all in colour.
    fn step(title: &str) -> String {
        format!(
            "\r\n  \u{1b}[38;2;200;46;134m\u{2500}\u{2500}\u{2500}\u{1b}[38;2;62;230;255m\u{2500}\u{2500}\u{2500}\u{1b}[0m\r\n  \
             \u{1b}[38;2;62;230;255m? \u{1b}[38;2;242;245;249m{title}\u{1b}[0m\r\n"
        )
    }

    #[test]
    fn a_stop_nobody_saw_is_read_from_what_the_script_wrote() {
        // As get-kafka.ps1 writes it: colours, a box in the console's code page, the reason, what to do, an empty line,
        // and the Enter that nobody is asked for
        let log = format!(
            "{}  STOPPED: Could not reach GitHub: Der Remotename konnte nicht aufgel\u{f6}st werden: 'api.github.com'\r\n  Do this: \
             check the internet connection. Then click Try again (or Download update) in Koaxia TTS: it carries on where it \
             stopped.\r\n\r\n  Press Enter to close this window: \r\n",
            step("Finding the newest Kafka kit (alpha channel)")
        );
        assert_eq!(
            console_says(&log).unwrap(),
            "Could not reach GitHub: Der Remotename konnte nicht aufgel\u{f6}st werden: 'api.github.com' Do this: check the \
             internet connection. Then click Try again (or Download update) in Koaxia TTS: it carries on where it stopped."
        );
        // The last stop counts (a second run for the full kit writes into the same console)
        assert_eq!(
            console_says("  STOPPED: one\n\n  STOPPED: two\n  Do this: three\n").unwrap(),
            "two Do this: three"
        );
        // No stop: what it said after its last step's title, without a question and without the frame
        let log = format!(
            "{}  Alpha 0.14.0 (kit-v0.14.0): 4 parts, 7.3 GB in all\r\n{}  Koaxia TTS is installed in D:\\Koaxia TTS, and drive D:\\ \
             is not there now.\r\n  Connect it and start this again: that is a small update.\r\n  Go on without that drive? (y/n): \r\n  \
             Nothing was changed.\r\n\u{2500}\u{2500}\u{2500}\r\n\r\n",
            step("Finding the newest Kafka kit (alpha channel)"),
            step("Checking what is installed")
        );
        assert_eq!(
            console_says(&log).unwrap(),
            "Koaxia TTS is installed in D:\\Koaxia TTS, and drive D:\\ is not there now. Connect it and start this again: \
             that is a small update. Nothing was changed."
        );
        // Never the title of a step, nor what came before it
        let log = format!(
            "  unpacked fast update to D:\\kit\r\n{}  The Koaxia TTS installer opens its own window.\r\n",
            step("Installing: click Yes when Windows asks to allow changes.")
        );
        assert_eq!(
            console_says(&log).unwrap(),
            "The Koaxia TTS installer opens its own window."
        );
        // The script did not even come down: PowerShell's own error, its message and not where it happened
        let log = "irm : The remote name could not be resolved: 'raw.githubusercontent.com'\r\nAt line:1 char:63\r\n+ ... \
                   $env:KAFKA_KIT_PAUSE='1'; irm https://raw.githubusercontent.com/ ...\r\n+                             \
                   ~~~~~~~~~~~\r\n    + CategoryInfo          : InvalidOperation: (System.Net.HttpWebRequest:HttpWebRequest) \
                   [Invoke-RestMethod], WebException\r\n    + FullyQualifiedErrorId : WebCmdletWebResponseException\r\n \r\n";
        assert_eq!(
            console_says(log).unwrap(),
            "irm : The remote name could not be resolved: 'raw.githubusercontent.com'"
        );
        assert_eq!(console_says(""), None);
        assert_eq!(console_says("\u{1b}[0m\r\n \u{2502} \r\n"), None);
        assert_eq!(console_says("  STOPPED: \n"), None);
        assert_eq!(console_says("    + CategoryInfo          : NotSpecified\n"), None);
        // An escape that never ends takes the rest with it, and nothing else
        assert_eq!(console_says("fine\n\u{1b}[38;2;"), None);
        assert_eq!(console_says("fine\nmore\u{1b}[38;2;"), None);
    }

    #[test]
    fn how_a_script_ended_is_read_from_its_file_and_its_last_lines() {
        use ScriptEnd::{Cancelled, Current, Installed, Stopped};
        let stop = "  STOPPED: The installer needs administrator rights, and Windows did not give them (No was clicked?).\n  \
                    Do this: click Yes when Windows asks.\n\n";
        let Stopped(why) = script_end(stop, None) else {
            panic!("a stop")
        };
        assert!(why.starts_with("The installer needs administrator rights"));
        assert!(why.ends_with("Do this: click Yes when Windows asks."));
        // Its own file has the reason too, for its download window, which is gone by now: that one is said
        let file = |failed: bool, current: bool, error: Option<&str>| KitProgress {
            failed,
            current,
            error: error.map(str::to_string),
            ..KitProgress::at_work(1)
        };
        assert_eq!(
            script_end(
                stop,
                Some(&file(true, false, Some("No was clicked. Do this: click Yes.")))
            ),
            Stopped("No was clicked. Do this: click Yes.".into())
        );
        assert_eq!(script_end(stop, Some(&file(true, false, None))), Stopped(why));
        assert_eq!(
            script_end("", Some(&file(true, false, None))),
            Stopped(SCRIPT_SILENT.into())
        );
        // The kit is installed (this app was not the one it replaced), whatever an earlier try left in the file
        let done = format!(
            "{}  Koaxia TTS Alpha 0.14.0 by TJX is installed.\n",
            step("KOAXIA TTS // DONE")
        );
        assert_eq!(script_end(&done, None), Installed);
        assert_eq!(script_end(&done, Some(&file(true, false, Some("earlier")))), Installed);
        assert_eq!(script_end("  \u{25b8} KOAXIA TTS // DONE\r\n", None), Installed);
        assert!(matches!(script_end("STOPPED: no KOAXIA TTS // DONE", None), Stopped(_)));
        // Closed at the installer's first screen: its one sentence, and not what was said before it
        let cancelled = format!(
            "  unpacked fast update to D:\\kit\r\n{}  The Koaxia TTS installer opens its own window.\r\n  Installation was \
             cancelled before starting.\r\n",
            step("Installing: click Yes when Windows asks to allow changes.")
        );
        assert_eq!(
            script_end(&cancelled, Some(&file(false, false, None))),
            Cancelled("Installation was cancelled before starting.".into())
        );
        // The newest is installed: by its file, or (its download window did not open) by what it said
        assert_eq!(script_end("", Some(&file(false, true, None))), Current);
        let current = format!(
            "{}  The Kafka voice Alpha 0.14.0 (kit-v0.14.0) is already installed: nothing to download.\r\n  Install it again \
             anyway (it repairs a broken install)? (y/n):   To hear her: right-click the Koaxia K by the clock > Test voice.\r\n",
            step("Checking what is installed")
        );
        assert_eq!(script_end(&current, None), Current);
        let newer = "  Alpha 0.14.1 is installed, and nothing newer is on the stable channel (the newest there is Alpha 0.14.0): \
                     nothing to download.\n  To hear her: right-click the Koaxia K by the clock > Test voice.\n";
        assert_eq!(script_end(newer, None), Current);
        // Ended (by another program, or Windows) before it wrote anything
        assert_eq!(script_end("", None), Stopped(SCRIPT_SILENT.into()));
    }

    #[test]
    fn the_download_window_is_known_by_the_script_that_owns_it() {
        let line = r#""C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe" -STA -NoProfile -ExecutionPolicy Bypass -File "C:\kit\ui\download-ui.ps1" -StateFile "C:\kit\ui\progress.json" -OwnerPid 4242"#;
        assert!(is_download_window(line, 4242));
        assert!(!is_download_window(line, 424));
        assert!(!is_download_window(line, 42420));
        assert!(is_download_window(
            &line.replace("-OwnerPid 4242", "-ownerpid \"4242\""),
            4242
        ));
        assert!(!is_download_window(
            &line.replace("download-ui.ps1", "installer-ui.ps1"),
            4242
        ));
        assert!(is_download_window(&line.replace(r"C:\kit", r"D:\夏 & co [1]"), 4242));
        for other in [
            line.replace("download-ui.ps1", "other-download-ui.ps1"),
            line.replace("download-ui.ps1", r"download-ui.ps1\other.ps1"),
            line.replace("-File", "-Command"),
            line.replace("-File", "-c echo -File"),
            line.replace("-OwnerPid 4242", r#""-OwnerPid 4242""#),
            "powershell.exe -File".into(),
        ] {
            assert!(!is_download_window(&other, 4242), "{other}");
        }
        assert!(!is_download_window("", 0));
    }

    #[test]
    fn the_script_still_writes_a_stop_the_way_it_is_read() {
        // (get-kafka.ps1 on `main` is what every installed app runs: this holds the reader to it)
        // (a checkout on Windows may have given it other line ends)
        let script = include_str!("../../../get-kafka.ps1").replace("\r\n", "\n");
        assert!(script.contains("Say \"  STOPPED: $said\" 'Red'\n    Say ''"));
        assert!(script.contains("function Fail([string]$What, [string]$Fix) { throw \"$What`n  Do this: $Fix\" }"));
        // What it asks is answered by an end of input, and after a stop its Enter is caught
        assert!(script.contains("try { Read-Host '  Press Enter to close this window' | Out-Null } catch { }"));
        assert!(script.contains("$FromApp = $env:KAFKA_KIT_PAUSE -eq '1'"));
        assert!(script.contains(&format!("Step '{SCRIPT_DONE}'")));
        // Its quiet ends: closed before it began (twice: either installer), and the newest is installed (two sentences)
        assert_eq!(
            script
                .matches(&format!("Say '  {SCRIPT_CANCELLED}' 'Yellow'\n"))
                .count(),
            2
        );
        assert_eq!(script.matches(&format!("{SCRIPT_CURRENT}\" 'Green'\n")).count(), 2);
        // A step's title is in colour and what is said under it is not: that is how its last words are found
        assert!(script.contains(
            "function Say([string]$Text, [string]$Color = 'Gray') { Write-Host $Text -ForegroundColor $Color }"
        ));
        assert!(script.contains("Write-Host \"  $cCyn$([char]0x25B8) $cWht$Text$rst\""));
        // Its download window is started with the script's own process id
        assert!(script.contains("'-OwnerPid', \"$PID\""));
        // Without a console to type in it carries on by itself (its own check, and the answers an end of input gives)
        assert!(script.contains("[Console]::IsInputRedirected -or [Console]::IsOutputRedirected"));
    }
}

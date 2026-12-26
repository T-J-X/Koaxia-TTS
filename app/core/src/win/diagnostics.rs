//! Native Kafka Doctor, Test Kafka Voice and Simulate WoW. As in the desktop tools they replace,
//! the player starts them and each line goes through the registered Windows voice, never /speak.
//! A separate, bounded --speak process keeps the bridge out of this process and the app.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows::Win32::UI::Shell::FOLDERID_Desktop;

use super::install::{com, console, run, sys};
use super::{CREATE_NO_WINDOW, checks, job::Job, notify, pipe, settings};
use crate::checks::Level;
use crate::launch::{self, Transport};
use crate::paths;
use crate::server_api::{Client, DEFAULT_PORT};
use crate::speech::{self, SpeakExit, SpeakRequest};
use crate::tools::diagnostics::{self, Request, State};
use crate::tools::{Launch, Tool};

/// The registered executable only. The Alpha's commands still start its own tools.
pub fn installed_launch(tool: Tool) -> Option<Launch> {
    tool.native_launch(&settings::native_server_exe()?)
}

pub fn main(args: &[String]) -> Option<i32> {
    let parsed = diagnostics::parse(args)?;
    let request = match parsed {
        Ok(request) => request,
        Err(usage) => {
            console::line(usage);
            if !args.iter().any(|s| s == "--no-ui") {
                notify::warn_box("Koaxia TTS", usage);
            }
            return Some(1);
        }
    };
    let title = match request.tool {
        Tool::Console => "Test Kafka Voice",
        tool => tool.title(),
    };
    if !request.no_ui {
        console::open(title);
    }
    let mut report = Report::default();
    report.note(title);
    if run::is_admin() {
        // Neither a user's SAPI engine nor a report in the user's folders may run elevated.
        report.fail(1, "Open this tool as the player, without Run as administrator.");
    } else {
        if let Err(why) = test(&request, &mut report) {
            report.fail(1, why);
        }
        if let Err(error) = report.save(&request) {
            report.fail(
                1,
                format!("The report could not be saved. Check the logs folder. {error}"),
            );
        }
    }
    if !request.no_ui {
        if let Some(message) = &report.problem {
            // Also visible when Windows could not attach or create a console.
            notify::warn_box(title, message);
        } else if request.tool != Tool::Console || request.text.is_some() {
            console::pause("Press Enter to close this window");
        }
        console::close();
    }
    Some(report.code)
}

#[derive(Default)]
struct Report {
    lines: String,
    problem: Option<String>,
    code: i32,
}

impl Report {
    fn note(&mut self, line: impl AsRef<str>) {
        let text = line.as_ref();
        console::line(text);
        self.lines.push_str(text);
        self.lines.push_str("\r\n");
    }

    fn fail(&mut self, code: i32, why: impl Into<String>) {
        let why = why.into();
        self.note(format!("Check needed. {why}"));
        if self.problem.is_none() {
            self.problem = Some(why);
            self.code = code;
        }
    }

    fn save(&self, request: &Request) -> io::Result<()> {
        let dir = paths::data_dir();
        let (file, data) = match request.tool {
            Tool::Doctor => {
                let target = if request.no_ui {
                    dir
                } else {
                    PathBuf::from(sys::known_folder(&FOLDERID_Desktop)?)
                };
                (target.join("KafkaDoctor.txt"), self.lines.clone())
            }
            Tool::Console => {
                // Retain last-test.json for callers of Test Kafka Voice. No user-entered text.
                let result = match self.code {
                    0 => "kafka",
                    2 => "piper",
                    3 => "windows",
                    4 => "silent",
                    5 => "unknown",
                    _ => "failed",
                };
                let data = json!({
                    "at": paths::log_stamp(), "result":result,
                    "headline":self.problem.as_deref().unwrap_or("Kafka spoke through Windows."),
                    "why":self.problem.as_deref().unwrap_or(""), "fix":"", "report":self.lines
                });
                (dir.join("last-test.json"), data.to_string())
            }
            _ => (dir.join("simulate-wow.txt"), self.lines.clone()),
        };
        sys::write_user_file(&file, data.as_bytes())?;
        console::line(&format!("Report saved in {}", file.display()));
        Ok(())
    }
}

fn test(request: &Request, report: &mut Report) -> Result<(), &'static str> {
    let exe = settings::native_server_exe().ok_or("Open this tool from the installed native Koaxia TTS kit.")?;
    let dir = exe
        .parent()
        .ok_or("The installation folder could not be found. Reinstall Koaxia TTS.")?;
    let facts = checks::facts();
    for check in crate::checks::evaluate(&facts) {
        // The one variable label includes the voice's name. Keep it and local paths out of shared reports.
        let label = if check.label == crate::checks::voice_list_label(&facts.voice_name) {
            "Windows lists the voice"
        } else {
            &check.label
        };
        if check.level == Level::Ok {
            report.note(format!("OK  {label}"));
        } else {
            let fix = if check.fix.contains("Doctor offers to") {
                r"The Wine registry key can hide Windows voices. Review HKEY_CURRENT_USER\Software\Wine before making changes."
            } else {
                &check.fix
            };
            report.fail(1, format!("{label} failed. {fix}"));
        }
    }
    for relative in diagnostics::files() {
        let path = dir.join(&relative);
        if !sys::no_link_on_way(&path) || !path.is_file() {
            report.fail(
                1,
                format!("{} is missing or linked. Reinstall Koaxia TTS.", relative.display()),
            );
        }
    }
    match com::task_enabled(launch::SERVER_TASK) {
        Some(true) => report.note("OK  KafkaTTS Server is scheduled."),
        Some(false) => report.fail(1, "Enable KafkaTTS Server in Windows Task Scheduler and try again."),
        None => report.fail(
            1,
            "The KafkaTTS Server task is missing or inaccessible. Reinstall Koaxia TTS.",
        ),
    }
    if report.problem.is_some() {
        return Ok(());
    }

    let mut client = Client::new(settings::installed_port().unwrap_or(DEFAULT_PORT));
    if settings::transport() == Transport::Pipe {
        client = client.with_pipe(pipe::my_name());
    }
    let before = ready(&client, report)?;
    if let Some(description) = diagnostics::device(&before) {
        report.note(description);
    } else {
        report.fail(
            1,
            "The server did not identify its speech device. Restart Koaxia TTS and try again.",
        );
    }
    if before.pointer("/piper/state").and_then(Value::as_str) == Some("ready") {
        report.note("OK  Piper is ready on the processor.");
    } else {
        report.fail(
            1,
            "Piper is unavailable. Restart Koaxia TTS. If it stays unavailable, reinstall the kit.",
        );
    }
    let mut first = Some(before);
    let mut say = |line: &str| {
        // Re-read after an interactive pause. Any chat in the meantime is outside the test.
        let Some(before) = first.take().or_else(|| client.health()) else {
            report.fail(1, "The server stopped. Open Koaxia TTS and use Restart.");
            return false;
        };
        let started = Instant::now();
        let process = match speak(&exe, dir, &facts.voice_name, line) {
            Ok(exit) => exit,
            Err(error) => {
                report.fail(1, format!("The voice test could not start or finish. {error}"));
                return false;
            }
        };
        let elapsed = started.elapsed().as_secs_f64();
        let after = client.health().or_else(|| client.health());
        let (code, text) = diagnostics::result(process, &before, after.as_ref());
        if code != 0 {
            report.fail(code, text);
            return false;
        }
        report.note(format!("{text} The line took {elapsed:.1} s including playback."));
        if let Some(device) = after.as_ref().and_then(diagnostics::device)
            && diagnostics::device(&before).as_ref() != Some(&device)
        {
            report.note(device);
        }
        true
    };

    if request.tool == Tool::Simulate {
        // A small repeatable raid chat sample from install/simulate-wow.ps1. SAPI delivers the
        // addon's tags, markers and item link to the bridge for its normal chat cleanup.
        for line in [
            "{sp:0}Pull in three.",
            "{sp:0}Kill {skull} first, then {cross}. Tank, pick up the adds.",
            "{sp:0}|cffa335ee|Hitem:19019::::::::60:::::|h[Thunderfury]|h|r, anyone need it?",
            "{sp:0}Pull in three.",
        ] {
            if !say(line) {
                break;
            }
        }
    } else if say(request
        .text
        .as_deref()
        .unwrap_or("This is Kafka. The Windows voice test is running."))
        && request.tool == Tool::Console
        && !request.no_ui
        && request.text.is_none()
    {
        loop {
            console::line("Type a line to hear it. Press Enter on an empty line to finish.");
            let mut line = String::new();
            io::stdin()
                .read_line(&mut line)
                .map_err(|_| "Could not read the line. Use the Voice tab in Koaxia TTS.")?;
            let Some(line) = speech::speakable(&line) else { break };
            if !say(&line) {
                break;
            }
        }
    }
    Ok(())
}

fn ready(client: &Client, report: &mut Report) -> Result<Value, &'static str> {
    const RETRY: &str = "The voice server did not answer. Open Koaxia TTS and use Restart, then try again.";
    let start = Instant::now();
    let mut started = false;
    let mut woke = false;
    report.note("Checking the voice server. This can take a minute.");
    while start.elapsed() < Duration::from_secs(60) {
        let health = client.health();
        match diagnostics::state(health.as_ref()) {
            State::Start if !started => {
                paths::clear_quit_flag(&paths::data_dir()).map_err(|_| RETRY)?;
                com::run_task(launch::SERVER_TASK).map_err(|_| RETRY)?;
                started = true;
            }
            State::Wake if !woke => {
                client
                    .post_json("/wake", &json!({}), Duration::from_secs(3))
                    .map_err(|_| RETRY)?;
                woke = true;
            }
            State::Ready => {
                let h = health.ok_or(RETRY)?;
                // The two voices warm independently. A main voice that wins the race must not
                // make a healthy backup look broken on a fresh install.
                let loading = matches!(
                    h.pointer("/piper/state").and_then(Value::as_str),
                    Some("idle" | "loading")
                );
                if !loading || start.elapsed() >= Duration::from_secs(15) {
                    return Ok(h);
                }
            }
            State::Failed => {
                return Err("Kafka could not load. Check the included voice on the Models tab and restart the server.");
            }
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err("The voice was not ready within a minute. Check Health in Koaxia TTS and try again.")
}

fn speak(exe: &Path, dir: &Path, voice: &str, text: &str) -> io::Result<Option<SpeakExit>> {
    let job = Job::kill_on_close()?;
    let mut command = Command::new(exe);
    command.current_dir(dir).args(speech::speak_args(&SpeakRequest {
        voice: voice.into(),
        text: text.into(),
    }));
    let mut child = job.spawn_required(&mut command, CREATE_NO_WINDOW)?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(90) {
        if let Some(exit) = child.try_wait()? {
            return Ok(exit.code().and_then(SpeakExit::from_code));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    job.terminate()?;
    let _ = child.wait();
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "Windows took over 90 seconds to say the line.",
    ))
}

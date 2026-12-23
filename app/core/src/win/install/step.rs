//! `--install-step <step> [--name value]...`: one installer step at a time, for `install/tests/reinstall_checks.ps1
//! -Engine rust` and `migration_checks.ps1 -Engine rust`, which drive the Rust functions the way they drive the
//! PowerShell ones. Only in a test build (the `test-hooks` feature); the exe players get has no such entry.
//! Prints `result=<value>` and exits 0, or prints why on stderr and exits 1.

use std::path::{Path, PathBuf};

use super::{com, fetch, procs, sign, steps, sys};
use crate::install::rules;
use crate::update::Channel;

fn arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn need<'a>(args: &'a [String], name: &str) -> Result<&'a str, String> {
    arg(args, name).ok_or_else(|| format!("{name} is needed"))
}

fn all<'a>(args: &'a [String], name: &str) -> Vec<&'a str> {
    args.windows(2)
        .filter(|w| w[0] == name)
        .map(|w| w[1].as_str())
        .collect()
}

fn tf(b: bool) -> String {
    if b { "True".into() } else { "False".into() }
}

fn pins() -> Vec<(String, String)> {
    std::env::var("KAFKA_APP_TEST_VENV_PINS")
        .ok()
        .map(|v| rules::parse_pins(&v).into_iter().collect())
        .unwrap_or_else(|| {
            rules::kit_pins()
                .iter()
                .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
                .collect()
        })
}

/// Runs one step; the process's exit code.
pub fn run(args: &[String]) -> i32 {
    let Some(step) = args.first() else {
        eprintln!("--install-step needs a step");
        return 2;
    };
    let rest = &args[1..];
    match one(step, rest) {
        Ok(result) => {
            println!("result={result}");
            0
        }
        Err(why) => {
            eprintln!("{why}");
            println!("error={why}");
            1
        }
    }
}

fn one(step: &str, a: &[String]) -> Result<String, String> {
    let p = pins();
    let pin_refs: Vec<(&str, &str)> = p.iter().map(|(x, y)| (x.as_str(), y.as_str())).collect();
    let io = |r: std::io::Result<()>| r.map(|()| "ok".to_string()).map_err(|e| e.to_string());
    match step {
        "remove-earlier-kits" => {
            let earlier: Vec<String> = all(a, "--from").into_iter().map(str::to_string).collect();
            steps::remove_earlier_kits(need(a, "--install-dir")?, need(a, "--user")?, &earlier, &pin_refs)
                .map(tf)
                .map_err(|e| e.to_string())
        }
        "move-earlier-folder" => Ok(tf(steps::move_earlier_folder(need(a, "--from")?, need(a, "--to")?))),
        "stop-app" => Ok(tf(procs::stop_app())),
        "remove-voice-registration" => {
            steps::remove_kit_voice_registration();
            Ok("ok".into())
        }
        "install-app-exe" => steps::install_app_exe(Path::new(need(a, "--kit")?), Path::new(need(a, "--install-dir")?))
            .map(|p| p.map(|p| p.display().to_string()).unwrap_or_default())
            .map_err(|e| e.to_string()),
        "register-server-task" => {
            let args: Vec<String> = all(a, "--arg").into_iter().map(str::to_string).collect();
            io(steps::register_server_task(
                need(a, "--user")?,
                need(a, "--pythonw")?,
                &args,
                need(a, "--dir")?,
            ))
        }
        "register-tray-task" => io(steps::register_tray_task(
            need(a, "--user")?,
            Path::new(need(a, "--exe")?),
        )),
        "new-app-shortcut" => {
            steps::new_app_shortcut(Path::new(need(a, "--install-dir")?), Path::new(need(a, "--exe")?))
                .map(|p| p.display().to_string())
                .map_err(|e| e.to_string())
        }
        "shortcut" => com::read_shortcut(Path::new(need(a, "--lnk")?))
            .map(|(t, args, id)| format!("{t}|{args}|{}", id.unwrap_or_default()))
            .map_err(|e| e.to_string()),
        "kept-venv" => Ok(tf(super::python::kept_venv(Path::new(need(a, "--venv")?), &pin_refs))),
        "remove-kit-code" => io(steps::remove_kit_code(need(a, "--install-dir")?, &pin_refs)),
        "folder-problem" => Ok(steps::install_folder_problem(need(a, "--install-dir")?).unwrap_or_default()),
        "protect-folder" => steps::protect_install_folder(need(a, "--install-dir")?)
            .map(|(p, _pin)| match p {
                steps::Protected::ProgramFiles => String::new(),
                steps::Protected::Made => "made".into(),
                steps::Protected::Already => "already".into(),
                steps::Protected::Changed => "changed".into(),
            })
            .map_err(|e| e.to_string()),
        "admin-only" => Ok(tf(sys::admin_only_acl(Path::new(need(a, "--path")?)))),
        "is-link" => Ok(tf(sys::is_link(Path::new(need(a, "--path")?)))),
        "no-link-on-way" => Ok(tf(sys::no_link_on_way(Path::new(need(a, "--path")?)))),
        "reparse-tag" => Ok(sys::reparse_tag(Path::new(need(a, "--path")?)).to_string()),
        "write-user-file" => Ok(tf(sys::write_user_file(
            Path::new(need(a, "--path")?),
            need(a, "--text")?.as_bytes(),
        )
        .is_ok())),
        "clear-user-files" => {
            // Clear-AppQuitFlag and Clear-LoadTries on one folder (the test plants a junction there)
            steps::clear_user_files(Path::new(need(a, "--data-dir")?));
            Ok("ok".into())
        }
        "clear-quit-flag" => {
            steps::clear_quit_flag_and_tries(need(a, "--user")?);
            Ok("ok".into())
        }
        "remove-kit-shortcuts" => Ok(steps::remove_kit_shortcuts(need(a, "--user")?, None).to_string()),
        "remove-kit-tasks" => Ok(steps::remove_kit_tasks("").join(";")),
        "task-xml" => Ok(com::task_xml(need(a, "--name")?)
            .unwrap_or_default()
            .replace(['\r', '\n'], "")),
        "sign" => {
            let files: Vec<PathBuf> = all(a, "--file").into_iter().map(PathBuf::from).collect();
            let refs: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
            sign::sign_and_trust(&refs).map_err(|e| e.to_string())
        }
        "remove-certificates" => Ok(sign::remove_certificates().to_string()),
        "clean-player-name" => Ok(crate::health::clean_player_name(need(a, "--name")?)),
        "engines-note" => Ok(steps::engines_note(Path::new(need(a, "--install-dir")?)).unwrap_or_default()),
        "added-engines" => {
            let e = steps::engines(Path::new(need(a, "--install-dir")?));
            Ok(e.kept.into_iter().chain(e.off).collect::<Vec<_>>().join(";"))
        }
        "save-other-voice" => steps::save_other_voice(need(a, "--token-key")?)
            .map(Option::unwrap_or_default)
            .map_err(|e| e.to_string()),
        "voice-can-speak" => Ok(tf(steps::voice_can_speak(need(a, "--token")?))),
        "lost-voice-note" => Ok(steps::lost_voice_note(need(a, "--token-key")?)
            .unwrap_or_default()
            .into()),
        // The app's half of Download update: from the installed exe, as administrator already (a CI runner asks nothing)
        "can-update" => Ok(tf(fetch::updater().is_some())),
        "start-update" => io(fetch::start(Channel::parse(arg(a, "--channel")))),
        "playing-user" => Ok(steps::playing_user()),
        "registered-dll" => Ok(steps::registered_dll().unwrap_or_default()),
        other => Err(format!("no step '{other}'")),
    }
}

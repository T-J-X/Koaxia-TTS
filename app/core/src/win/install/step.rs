//! `--install-step <step> [--name value]...`: one installer step at a time, for `install/tests/reinstall_checks.ps1
//! -Engine rust` and `migration_checks.ps1 -Engine rust`, which drive the Rust functions the way they drive the
//! PowerShell ones. Only in a test build (the `test-hooks` feature); the exe players get has no such entry.
//! Prints `result=<value>` and exits 0, or prints why on stderr and exits 1.

use std::path::Path;

use super::{com, fetch, procs, steps, sys};
use crate::install::{folder, ours, rules};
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
    let result = one(step, rest);
    // (each step is a program of its own: what the end of an install would say goes with it)
    if let Some(note) = steps::earlier_note() {
        println!("earlier-note={note}");
    }
    match result {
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
        "whole-venv" => Ok(tf(ours::whole_venv(Path::new(need(a, "--venv")?)))),
        "room-for" => {
            let to = need(a, "--install-dir")?;
            let earlier = steps::earlier_kit_folders(to, steps::registered_dir().as_deref());
            let room = steps::room_for(to, &earlier, a.iter().any(|x| x == "--fast-update"));
            let free = crate::win::hardware::disk_free(Path::new(&folder::path_root(to))).map_err(|e| e.to_string())?;
            Ok(format!("{}|{}", room.needs_gb, (free + room.comes_free) >> 30))
        }
        "remove-kit-code" => io(steps::remove_kit_code(need(a, "--install-dir")?, &pin_refs, false)),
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
        "clean-player-name" => Ok(crate::health::clean_player_name(need(a, "--name")?)),
        // What the keep-files checks ask (install/tests/keep_files_checks.ps1 -Engine rust)
        "kit-folder" => Ok(tf(steps::kit_folder(Path::new(need(a, "--path")?)))),
        "their-python" => Ok(tf(steps::theirs(Path::new(need(a, "--path")?)).python)),
        "aside-note" => {
            let note = steps::aside_note(Path::new(need(a, "--install-dir")?));
            Ok(note.map(|(note, _)| note).unwrap_or_default())
        }
        "move-aside" => io(steps::set_aside(
            Path::new(need(a, "--path")?),
            Path::new(need(a, "--install-dir")?),
            need(a, "--why")?,
        )),
        "copy-voice-file" => io(steps::copy_voice_file(
            Path::new(need(a, "--from")?),
            Path::new(need(a, "--install-dir")?),
            need(a, "--rel")?,
        )),
        "save-install-elsewhere" => io(steps::save_install_elsewhere()),
        "save-start-with-windows" => io(steps::save_start_with_windows(need(a, "--on")? == "True")),
        "players-things" => Ok(ours::players_things(Path::new(need(a, "--path")?), &sys::is_link).join("|")),
        "remove-kit-parts" => {
            let folder = Path::new(need(a, "--path")?);
            let theirs = steps::theirs(folder);
            Ok(tf(steps::remove_kit_parts(
                folder,
                None,
                theirs,
                None,
                sys::InUse::KeepsItself,
            )))
        }
        "kit-parts" => {
            let folder = Path::new(need(a, "--path")?);
            let mut theirs = steps::theirs(folder);
            theirs.python &= !a.iter().any(|x| x == "--kits-python");
            let parts = ours::kit_parts(folder, None, theirs, &sys::is_link);
            let parts: Vec<String> = parts.iter().map(|part| part.display().to_string()).collect();
            Ok(parts.join("|"))
        }
        "save-move-order" => {
            let earlier: Vec<String> = all(a, "--from").into_iter().map(str::to_string).collect();
            io(steps::save_move_order(&earlier))
        }
        "resolve-dir" => {
            let named = steps::registered_dir();
            let registered = folder::registered_here(named.as_deref(), sys::drive_there);
            let registered = registered.map(|r| steps::registered_really(r.to_string()));
            Ok(folder::resolve_install_dir(
                None,
                registered.as_deref(),
                &sys::program_files(),
            ))
        }
        "earlier-folders" => {
            let registered = steps::registered_dir();
            Ok(steps::earlier_kit_folders(need(a, "--install-dir")?, registered.as_deref()).join("|"))
        }
        "remove-shortcuts" => {
            let update = a.iter().any(|x| x == "--update");
            Ok(steps::remove_kit_shortcuts(need(a, "--user")?, None, update).to_string())
        }
        "update-desktop" => {
            steps::update_desktop_shortcuts(need(a, "--user")?, Path::new(need(a, "--install-dir")?));
            Ok("ok".into())
        }
        "start-with-windows" => Ok(match steps::start_with_windows() {
            Some(true) => "on".into(),
            Some(false) => "off".into(),
            None => String::new(),
        }),
        "engines-note" => Ok(steps::engines_note(Path::new(need(a, "--install-dir")?)).unwrap_or_default()),
        "added-engines" => {
            let e = steps::engines(Path::new(need(a, "--install-dir")?));
            Ok(e.kept.into_iter().chain(e.off).collect::<Vec<_>>().join(";"))
        }
        // The app's half of Download update: from the installed exe, as administrator already (a CI runner asks nothing)
        "can-update" => Ok(tf(fetch::updater().is_some())),
        "github" => fetch::github_status().map(|s| s.to_string()).map_err(|e| e.to_string()),
        "start-update" => io(fetch::start(Channel::parse(arg(a, "--channel")))),
        "playing-user" => Ok(steps::playing_user()),
        other => Err(format!("no step '{other}'")),
    }
}

//! Full and small native kits share the same transaction. Keep the old files
//! on this volume through the real voice check. Never run anything from the
//! previous Python installation to decide whether an update is possible.

use std::fs;

use super::*;
use crate::install::old_scripts;
use crate::install::replace::{self, Changes};
use crate::win::settings;

const SCRIPT: &str = "server/kafka_server.py";
const LEXICON: &str = "server/lexicon.txt";
const DEFAULTS: &str = "server/lexicon.default.txt";
const START: &str = "start-server.cmd";

/// A native update never takes the Alpha installer's route for cleaning
/// writable code. That would discard the old environment before the test.
pub(super) fn check_destination(dir: &Path, kit: &native::Kit) -> R<()> {
    if dir.try_exists().map_err(|err| err.to_string())?
        && !steps::code_is_kept(&dir.display().to_string())
        && e(fs::read_dir(dir))?.next().is_some()
    {
        return Err(format!(
            "{} can still be changed by other programs. Choose an empty folder under Program Files for this installation. The earlier files have been left alone.",
            dir.display()
        ));
    }
    for name in kit.parts.iter().filter_map(native::Part::destination).chain([
        BRIDGE,
        SCRIPT,
        START,
        LEXICON,
        DEFAULTS,
        native::PARTS,
        native::STAMP,
    ]) {
        e(replace::check(dir, name))?;
        let path = dir.join(name);
        for p in path.ancestors().take_while(|p| *p != dir) {
            if p.try_exists().map_err(|err| err.to_string())? && !sys::only_admins_change(p) {
                return Err(format!(
                    "Another program can change {}. Choose a protected folder.",
                    p.display()
                ));
            }
        }
    }
    Ok(())
}

/// The old registration stays recoverable until Windows has used the new voice.
/// Save only settings and voice keys the common SAPI registration step can touch.
struct Registration {
    root: String,
    keys: Vec<(String, Option<String>)>,
    server: bool,
    tray: bool,
    user: String,
}

impl Registration {
    fn save(voice: &str, user: &str, id: &str) -> io::Result<Self> {
        let root = format!(r"SOFTWARE\Koaxia-Setup-{id}");
        if sys::key_exists(sys::HKLM, &root) {
            return Err(io::Error::other("The setup recovery key already exists."));
        }
        let mut keys = vec![
            SETTINGS_KEY.to_owned(),
            format!(r"SOFTWARE\Classes\CLSID\{CLSID}"),
            format!(r"SOFTWARE\Classes\WOW6432Node\CLSID\{CLSID}"),
            format!(r"{}\{}", VOICE_TOKENS, rules::token_key_name(voice)),
        ];
        for tokens in [VOICE_TOKENS, VOICE_TOKENS_32] {
            for key in sys::subkeys(sys::HKLM, tokens) {
                let path = format!(r"{tokens}\{key}");
                if settings::read_string(sys::HKLM, &path, "CLSID").is_some_and(|s| s.eq_ignore_ascii_case(CLSID))
                    && !keys.iter().any(|k| k.eq_ignore_ascii_case(&path))
                {
                    keys.push(path);
                }
            }
        }
        let mut copies = Vec::new();
        for (i, key) in keys.into_iter().enumerate() {
            let mut copy = None;
            if sys::key_exists(sys::HKLM, &key) {
                let backup = format!(r"{root}\{i}");
                if let Err(err) = sys::copy_tree(sys::HKLM, &key, &backup) {
                    let _ = sys::delete_tree(sys::HKLM, &root);
                    return Err(err);
                }
                copy = Some(backup);
            }
            copies.push((key, copy));
        }
        Ok(Self {
            root,
            keys: copies,
            server: com::task_exists(SERVER_TASK),
            tray: com::task_enabled(TRAY_TASK).unwrap_or(false),
            user: settings::read_string(sys::HKLM, SETTINGS_KEY, "User")
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| user.to_owned()),
        })
    }

    fn restore(&self) -> io::Result<()> {
        let mut problem = None;
        for (key, backup) in &self.keys {
            if backup.as_ref().is_some_and(|copy| !sys::key_exists(sys::HKLM, copy)) {
                problem.get_or_insert(io::Error::other("The earlier voice registration backup is missing."));
                continue;
            }
            let saved = sys::delete_tree(sys::HKLM, key).and_then(|()| match backup {
                Some(from) => sys::copy_tree(sys::HKLM, from, key),
                None => Ok(()),
            });
            if let Err(err) = saved {
                problem.get_or_insert(err);
            }
        }
        if let Some(err) = problem {
            return Err(err);
        }
        // A task by the kit's name could have been created by any user.
        // Never register its XML as administrator. Rebuild only normal
        // least-privilege actions from the previous protected settings.
        if let Some(dir) = settings::installed_dir() {
            let app = std::iter::once(APP_EXE)
                .chain(LEGACY_APP_EXES)
                .map(|p| dir.join(p))
                .find(|p| p.is_file() && sys::no_link_on_way(p));
            if self.server {
                let (old, _) = settings::installed_server();
                if let (Some(exe), Some(args), Some(folder)) = (old.pythonw, old.args, old.dir) {
                    steps::register_server_task(&self.user, &exe, &[args], &folder)?;
                } else if let Some(exe) = app.as_ref() {
                    let port = settings::installed_port().unwrap_or(crate::server::cli::DEFAULT_PORT);
                    steps::register_server_task(
                        &self.user,
                        &exe.display().to_string(),
                        &server_args(port),
                        &dir.display().to_string(),
                    )?;
                }
            }
            if self.tray
                && let Some(exe) = app
            {
                steps::register_tray_task(&self.user, &exe)?;
            }
        }
        Ok(())
    }

    fn discard(&self) {
        let _ = sys::delete_tree(sys::HKLM, &self.root);
    }
}

struct Pending {
    stage: PathBuf,
    old: PathBuf,
    kept: PathBuf,
    files: Changes,
    registration: Registration,
    certificate: String,
    user_files: Vec<(PathBuf, Vec<u8>)>,
    /// Nonempty after a player file is saved for later. Do not remove the
    /// recovery folder on success when it contains these files.
    saved: bool,
}

impl Pending {
    fn begin(dir: &Path, o: &InstallOptions, user: &str) -> R<Self> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos();
        let id = format!("{}-{stamp}", std::process::id());
        let stage = dir.join(format!(".koaxia-setup-{id}"));
        e(sys::create_admin_only_dir(&stage))?;
        let registration = match Registration::save(&o.voice_name, user, &id) {
            Ok(r) => r,
            Err(err) => {
                let _ = fs::remove_dir(&stage);
                return Err(err.to_string());
            }
        };
        Ok(Self {
            old: stage.join("old"),
            kept: stage.join("saved"),
            stage,
            files: Changes::default(),
            registration,
            certificate: String::new(),
            user_files: Vec::new(),
            saved: false,
        })
    }

    fn place(&mut self, dir: &Path, name: &str, source: Option<&Path>, keep: bool) -> R<()> {
        let preserve = keep && dir.join(name).try_exists().map_err(|err| err.to_string())?;
        self.saved |= preserve;
        self.files
            .place(dir, if preserve { &self.kept } else { &self.old }, name, source)
            .map_err(|error| format!("Could not replace {name} ({error})."))
    }

    /// A quit flag left behind blocks the SAPI test. Keep the player's
    /// previous choice, and the previous restart history, for rollback.
    fn clear_startup_state(&mut self, user: &str) {
        const MAX: u64 = 64 * 1024;
        for dir in steps::data_dirs(user) {
            for name in [crate::paths::QUIT_FLAG, crate::paths::RESTARTS_FILE] {
                let path = dir.join(name);
                // read_user_file returns a suffix. Never restore a prefix
                // or suffix of an unexpected file over the real thing.
                if let Some(bytes) = sys::read_user_file(&path, MAX + 1)
                    && bytes.len() <= MAX as usize
                    && matches!(sys::remove_user_file(&path), Ok(true))
                {
                    self.user_files.push((path, bytes));
                }
            }
        }
    }

    fn cancel(&mut self, course: &mut Course) -> R<()> {
        com::stop_task(VOICE_TEST_TASK);
        steps::remove_kit_tasks(" (restoring the previous installation)");
        let stop = steps::stop_all();
        let restored = self.files.restore();
        let registration = self.registration.restore();
        let mut user_files = Ok(());
        for (path, bytes) in &self.user_files {
            user_files = user_files.and(sys::write_user_file(path, bytes));
        }
        // The general recovery routine must not install an unsigned exe over
        // a registration that just went back to the previous version.
        course.began = false;
        sign::remove_new_certificate(&self.certificate);
        e(restored.and(registration).and(user_files).and(stop))?;
        self.registration.discard();
        e(sys::remove_tree(&self.stage))
    }

    fn commit(self, course: &mut Course) {
        sign::remove_certificates_but(&self.certificate);
        self.registration.discard();
        let _ = sys::remove_tree(&self.old);
        let _ = sys::remove_tree(&self.stage.join("new"));
        if self.saved {
            console::warn(&format!("Your earlier files are in {}.", self.kept.display()));
            course.look_at(Note::FilesKept);
        } else {
            let _ = fs::remove_dir(&self.stage);
        }
    }
}

fn server_args(port: u16) -> Vec<String> {
    vec![crate::launch::SERVER_ARG.into(), "--port".into(), port.to_string()]
}

fn start_command(dir: &Path, port: u16) -> Vec<String> {
    rules::start_server_cmd(
        SERVER_TASK,
        &dir.join(APP_EXE).display().to_string(),
        &server_args(port),
        &dir.display().to_string(),
        port,
        None,
    )
}

fn original_start(dir: &Path) -> bool {
    let Some(port) = settings::installed_port() else {
        return false;
    };
    let expected = sys::in_code_page(&(start_command(dir, port).join("\r\n") + "\r\n"), sys::OEM);
    sys::read_user_file(&dir.join(START), expected.len() as u64 + 1).as_ref() == Some(&expected)
}

pub(super) fn install(o: &InstallOptions, course: &mut Course, plan: &Plan, kit: &native::Kit) -> Result<i32, Stopped> {
    let dir = Path::new(&plan.install_dir);
    if watched::asks_to_cancel() {
        return Ok(EXIT_CANCELLED);
    }
    watched::changes();
    console::step(2, 7, "INSTALLING THE APP, SOVITS VOICE AND BACKUP");
    (course.app_was_open, course.app_closed) = procs::keep_app_closed();
    procs::updater_gone();
    procs::stop_tray();
    for dll in course.dirs.iter().map(|p| p.join(BRIDGE)) {
        if dll.is_file() && dll_in_use(&dll) {
            return Err("Close the game and any program using the voice. No files were changed."
                .to_string()
                .into());
        }
    }
    let (_protected, _held) = e(steps::protect_native_folder(&plan.install_dir))?;
    check_destination(dir, kit)?;
    let mut pending = Pending::begin(dir, o, &plan.user)?;
    course.began = true;
    let result = apply(o, course, plan, kit, &mut pending);
    if let Err(error) = result {
        if let Err(reason) = pending.cancel(course) {
            return Err(format!("{} The previous installation could not be completely restored ({reason}). Keep {} and the recovery key {} for repair.",
                error.why, pending.stage.display(), pending.registration.root).into());
        }
        return Err(error);
    }
    // finish has observed the voice through SAPI with a positive primary
    // counter delta. No failed or skipped test can retire the Alpha runtime.
    let from_alpha = pending.old.join(SCRIPT).is_file();
    if from_alpha {
        // Authenticode on a previous kit's helpers can only be compared
        // while we still have its signed bridge and trust its certificate.
        for name in old_scripts::unchanged(dir, &pending.old) {
            if let Err(error) = sys::remove_user_file(&dir.join(name)) {
                console::warn(&format!("Kept {name} from the previous kit ({error})."));
                course.look_at(Note::FilesKept);
            }
        }
        let package = dir.join("server/kafkatts");
        if sys::no_link_on_way(&package) {
            let _ = sys::remove_user_file(&package); // only if empty
        }
    }
    pending.commit(course);
    if from_alpha {
        retire_alpha(dir, &plan.user, course);
    }
    result
}

fn apply(
    o: &InstallOptions,
    course: &mut Course,
    plan: &Plan,
    kit: &native::Kit,
    pending: &mut Pending,
) -> Result<i32, Stopped> {
    let dir = Path::new(&plan.install_dir);
    let new = pending.stage.join("new");
    e(fs::create_dir(&new))?;
    steps::remove_kit_tasks(" (preparing the native voice)");
    e(steps::stop_all())?;
    e(steps::save_start_with_windows(!course.no_task))?;
    let mut deploy = Vec::new();
    // Copy once into a fresh folder on the same volume. Hash the protected
    // copies before signing the exe or putting any file in its final place.
    for part in &kit.parts {
        let name = match part.name.as_str() {
            native::BRIDGE => BRIDGE,
            LEXICON => DEFAULTS,
            native::STAMP => native::STAMP,
            _ => match part.destination() {
                Some(name) => name,
                None => continue,
            },
        };
        if kit.small && part.reusable() {
            part.verify(&native::regular(dir, name)?)?;
            continue;
        }
        let copy = new.join(name);
        if let Some(folder) = copy.parent() {
            e(fs::create_dir_all(folder))?;
        }
        e(sys::copy_file(&plan.kit.join(&part.name), &copy))?;
        part.verify(&copy)?;
        if name == native::STAMP {
            if e(fs::read_to_string(&copy))? != plan.version_text {
                return Err("The kit changed after its version was checked.".to_string().into());
            }
            // Only finish may put this version in the live folder.
            continue;
        }
        let keep = part.reusable() && part.verify(&dir.join(name)).is_err();
        deploy.push((name, copy, keep));
    }
    console::step(3, 7, "CHECKING SIGNATURES AND INSTALLING THE VOICE RUNTIME");
    let restart_needed = setup::install_vc_runtime(&plan.kit);
    let exe = new.join(APP_EXE);
    let dll = new.join(BRIDGE);
    pending.certificate = e(sign::sign_and_trust(&[dll.as_path(), exe.as_path()]))?;
    let _ = sys::flush_file(&dll);
    let _ = sys::flush_file(&exe);
    let old_lexicon = dir.join(LEXICON);
    let same = [dir.join(DEFAULTS), new.join(DEFAULTS)]
        .iter()
        .any(|its| folder::same_file(&old_lexicon, its));
    if rules::lexicon_action(old_lexicon.is_file(), same) != Lexicon::KeepEdited {
        let lexicon = new.join(LEXICON);
        e(sys::copy_file(&new.join(DEFAULTS), &lexicon))?;
        deploy.push((LEXICON, lexicon, false));
    } else {
        console::line("Keeping your pronunciation changes in lexicon.txt.");
    }
    let exe = dir.join(APP_EXE);
    let args = server_args(o.port);
    let start = new.join(START);
    e(write_oem(&start, &start_command(dir, o.port)))?;
    let keep_start = native::native_layout(dir) && !original_start(dir);
    deploy.push((START, start, keep_start));
    let hashes = new.join(native::PARTS);
    e(sys::write_file(&hashes, kit.manifest.as_bytes()))?;
    deploy.push((native::PARTS, hashes, false));
    close_again(course)?;
    // Start with an unfinished marker in the same rollback transaction.
    // A power loss during the file moves must never advertise a complete kit.
    e(steps::mark_unfinished(&pending.stage, Some(&plan.version_text)))?;
    pending.place(dir, native::STAMP, Some(&pending.stage.join(native::STAMP)), false)?;
    for (name, path, keep) in deploy {
        pending.place(dir, name, Some(&path), keep)?;
        if name.ends_with(".cmd") || name.ends_with(".exe") {
            steps::strip_zone(&dir.join(name));
        }
    }
    // Only the absence of this launch point selects native mode. The whole
    // Alpha runtime stays untouched until a real SoVITS line has been counted.
    // An unknown or edited launcher goes to the player's recovery folder
    // instead. Its name alone cannot authorize retiring an environment.
    pending.place(dir, SCRIPT, None, !old_scripts::launcher_owned(dir))?;
    e(steps::known_here(&plan.install_dir))?;
    console::step(4, 7, "REGISTERING THE NATIVE TTS SERVER TASK");
    e(sys::delete_value(sys::HKLM, SETTINGS_KEY, "ServerPythonw"))?;
    e(sys::delete_value(sys::HKLM, SETTINGS_KEY, "ServerDir"))?;
    e(settings::write_string(
        sys::HKLM,
        SETTINGS_KEY,
        "ServerArgs",
        &format!("--port {}", o.port),
    ))?;
    e(settings::write_dword(
        sys::HKLM,
        SETTINGS_KEY,
        "Port",
        u32::from(o.port),
    ))?;
    pending.clear_startup_state(&plan.user);
    e(steps::register_server_task(
        &plan.user,
        &exe.display().to_string(),
        &args,
        &plan.install_dir,
    ))?;
    let ready = Ready {
        app_exe: Some(exe),
        restart_needed,
        checkpoint: dir.join(native::VOICE).display().to_string(),
        voice: "GPT-SoVITS v2 Pro".into(),
        thumbprint: pending.certificate.clone(),
    };
    finish(o, course, plan, ready)
}

/// Only after an actual Alpha upgrade. The separate ownership checks keep
/// downloads, modified environments and other programs' installations.
fn retire_alpha(dir: &Path, user: &str, course: &mut Course) {
    console::line("Checking the earlier kit's files. A large model can take a few minutes.");
    let cleanup = crate::install::alpha::after_speech(dir, true);
    for path in cleanup.removed {
        console::line(&format!("Removed the earlier kit's {}", path.display()));
    }
    let downloaded = steps::profile_dir(user)
        .and_then(|p| crate::install::alpha::downloaded_note(&p.join(r"AppData\Local\KafkaTTS")));
    for message in cleanup.notes.into_iter().chain(downloaded) {
        console::line(&message);
        course.look_at(Note::FilesKept);
    }
}

/// Decide while the previous registration, certificate and app are
/// still in place. Hold a native folder until its last file is handled.
pub(super) enum Removal {
    Alpha,
    Leave,
    Native { pin: sys::Held, owned: Vec<String> },
}

pub(super) fn plan_removal(dir: &Path, current: bool) -> R<Removal> {
    if !dir.exists() {
        return Ok(Removal::Leave);
    }
    let pin = e(sys::pin_dir(dir))?;
    if !native::native_layout(dir) {
        return Ok(Removal::Alpha);
    }
    let mut owned = native::unchanged(dir).map_err(|why| {
        format!(
            "Could not check the Beta inventory in {}. {why} Repair with the full kit, then uninstall again.",
            dir.display()
        )
    })?;
    // Setup signs these after copying. The distribution hashes cannot
    // identify them. An arbitrary replacement by the same name stays.
    let cert = settings::read_string(sys::HKLM, SETTINGS_KEY, "Certificate").unwrap_or_default();
    for name in [APP_EXE, BRIDGE] {
        if let Ok(path) = native::regular(dir, name) {
            let sig = crate::win::checks::signature(&path);
            if sig.trust.valid()
                && sig
                    .signer
                    .is_some_and(|s| s.thumbprint.len() == 40 && s.thumbprint.eq_ignore_ascii_case(&cert))
            {
                owned.push(name.to_owned());
            }
        }
    }
    if current && original_start(dir) {
        owned.push(START.to_owned());
    }
    Ok(Removal::Native { pin, owned })
}

/// Never use the Alpha file lists, even for --keep-files. Take only
/// individually identified files, then directories if they are empty.
pub(super) fn uninstall(dir: &Path, pin: sys::Held, owned: Vec<String>, all: bool) -> bool {
    let me = std::env::current_exe().unwrap_or_default();
    let mut failed = false;
    let mut dirs = std::collections::BTreeSet::new();
    for name in owned {
        if !all && name != APP_EXE && !RUNTIME_DLLS.contains(&name.as_str()) && name != RUNTIME_LICENSES {
            continue;
        }
        let path = dir.join(&name);
        if !sys::no_link_on_way(&path) || !path.is_file() {
            continue;
        }
        if name == APP_EXE && folder::same_dir(&me.display().to_string(), &path.display().to_string()) {
            if !set_aside(&path) {
                console::warn("Could not move the running app out of its folder.");
                failed = true;
            }
            continue;
        }
        if let Err(why) = sys::remove_user_file(&path) {
            console::warn(&format!("Could not remove {} ({why}).", path.display()));
            failed = true;
        }
        for parent in path.ancestors().skip(1).take_while(|p| *p != dir) {
            dirs.insert(parent.to_path_buf());
        }
    }
    if !all {
        return !failed;
    }
    for folder in dirs.iter().rev() {
        if sys::no_link_on_way(folder) {
            let _ = sys::remove_user_file(folder); // empty directories only
        }
    }
    if !failed {
        failed = sys::remove_user_file(&dir.join(native::PARTS)).is_err();
    }
    drop(pin);
    if !folder::is_drive_root(&dir.display().to_string()) {
        let _ = sys::remove_user_file(dir);
    }
    if dir.exists() {
        steps::say_left(
            &format!("Files kept in {}:", dir.display()),
            &ours::contents(dir, &sys::is_link),
        );
    }
    !failed
}

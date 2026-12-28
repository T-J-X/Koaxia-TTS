//! `Koaxia TTS.exe --install` and `--uninstall`: install.ps1 and uninstall.ps1 step by step, in the same order,
//! with the same checks (each section names the PowerShell it ports).

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::Win32::UI::Shell::{FOLDERID_PublicDesktop, IsUserAnAdmin};
use windows::core::HSTRING;

use super::console::{self, Tone};
use super::steps::{self, note};
use super::{com, fetch, procs, python, setup, sign, sys, watched};
use crate::install::names::*;
use crate::install::options::{
    CHECK_SAYS, EXIT_BUSY, EXIT_CANCELLED, EXIT_FAILED, EXIT_FULL_KIT, EXIT_NO_FOLDER, EXIT_OK, InstallOptions,
    UninstallOptions,
};
use crate::install::ours;
use crate::install::rules::{self, Lexicon, ServerSpec, VoiceSpec};
use crate::install::{folder, native};
use crate::setup::progress::Note;
use crate::win::front;
use crate::win::instance::AppInstance;

mod native_install;

type R<T> = Result<T, String>;

fn e<T>(r: io::Result<T>) -> R<T> {
    r.map_err(|e| e.to_string())
}

/// One installer at a time (shared with install.ps1): released when dropped.
struct InstallMutex(HANDLE, bool);

impl InstallMutex {
    fn take() -> R<InstallMutex> {
        // SAFETY: the handle is closed when dropped; the name outlives the call.
        unsafe {
            let h = CreateMutexW(None, false, &HSTRING::from(INSTALL_MUTEX)).map_err(|e| e.message())?;
            let w = WaitForSingleObject(h, 0);
            if w == WAIT_OBJECT_0 || w == WAIT_ABANDONED {
                return Ok(InstallMutex(h, true));
            }
            let _ = CloseHandle(h);
        }
        Err("The Kafka installer is already running in another window: let that one finish, and close this one.".into())
    }
}

impl Drop for InstallMutex {
    fn drop(&mut self) {
        // SAFETY: the mutex is owned by this thread when `.1` is set; the handle is open.
        unsafe {
            if self.1 {
                let _ = ReleaseMutex(self.0);
            }
            let _ = CloseHandle(self.0);
        }
    }
}

/// Whether an installer is at work on this PC (either engine's; not one that only waits for Enter).
pub fn installer_runs() -> bool {
    InstallMutex::take().is_err()
}

/// Whether this process runs as an administrator (elevated).
pub fn is_admin() -> bool {
    // SAFETY: a plain query.
    unsafe { IsUserAnAdmin() }.as_bool()
}

/// Why an install stopped, and the exit code that says so.
struct Stopped {
    code: i32,
    why: String,
}

impl From<String> for Stopped {
    fn from(why: String) -> Stopped {
        Stopped { code: EXIT_FAILED, why }
    }
}

/// What a stop has to put right, and what the player has to read at the end.
#[derive(Default)]
struct Course {
    kit: PathBuf,
    /// The folder it installs into, then the earlier ones.
    dirs: Vec<PathBuf>,
    user: String,
    /// The app was open when it started: it is opened again.
    app_was_open: bool,
    /// While this is held, the app cannot be opened ([`procs::keep_app_closed`]).
    app_closed: Option<AppInstance>,
    /// The earlier install is being taken apart.
    began: bool,
    /// The app does not start with Windows.
    no_task: bool,
    /// It is installed, but something in the window needs reading.
    look: bool,
    /// The same for the window that watches (`watched`).
    notes: Vec<Note>,
}

impl Course {
    fn look_at(&mut self, note: Note) {
        self.look = true;
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }
}

/// `--install`: the whole install. Returns the exit code (0 done, 1 failed, 3 cancelled before anything changed, 5 the
/// full kit is needed: nothing changed). With a window also 4, another installer runs, and 6, no safe folder to say in
/// where it is: nothing changed.
pub fn install(o: &InstallOptions) -> i32 {
    procs::may_end_any_program();
    sys::files_belong_to_administrators();
    if o.check {
        return check(o);
    }
    if o.window.is_none() {
        console::open("Koaxia TTS by TJX - installing, do not close this window");
    }
    let mut course = Course::default();
    // The log only once this installer is the one that runs: a second start must not wipe the first one's log
    let result = match InstallMutex::take() {
        Ok(_mutex) => {
            console::start_log();
            // Without it nobody would hear why it stops: this code says it
            if let Some(run) = &o.window
                && let Err(e) = watched::begin(run, o.skip_python)
            {
                console::to_log(&e.to_string());
                return EXIT_NO_FOLDER;
            }
            let result = install_inner(o, &mut course);
            if result.is_err() {
                put_back(o, &mut course);
            }
            setup::clear_temp();
            result
        }
        Err(_) if o.window.is_some() => return EXIT_BUSY,
        Err(why) => Err(why.into()),
    };
    // (its last word comes once another installer could run: Try again starts one)
    if o.window.is_some() {
        return match result {
            Ok(code) => {
                if code == EXIT_CANCELLED {
                    watched::cancelled();
                } else {
                    watched::done(&course.notes);
                }
                code
            }
            Err(Stopped { code, why }) => {
                console::to_log(&format!("STOPPED: {why}"));
                watched::stopped(&why, code == EXIT_FULL_KIT);
                code
            }
        };
    }
    match result {
        Ok(code) => {
            console::title("Koaxia TTS by TJX - finished, you can close this window");
            if !o.yes || (course.look && !o.unattended) {
                console::pause("Press Enter to close this window");
            } else {
                std::thread::sleep(Duration::from_secs(4));
            }
            code
        }
        Err(Stopped { code, why }) => {
            console::title("Koaxia TTS by TJX - stopped (read the red text), you can close this window");
            console::say(Tone::Red, "");
            console::say(Tone::Red, &format!("  STOPPED: {why}"));
            if code == EXIT_FULL_KIT {
                console::say(
                    Tone::Yellow,
                    "  Nothing was changed. To install the full kit, run in PowerShell:",
                );
                console::say(Tone::Yellow, &format!("  $env:KAFKA_FULL_KIT = '1'; {ONE_LINER}"));
            } else if course.began && fetch::is_ours(Path::new(&o.kit)) {
                // (get-kafka.ps1 has a folder of its own, and would download all of it again)
                console::say(
                    Tone::Yellow,
                    "  To try again: press Download update in Koaxia TTS. What it downloaded is kept.",
                );
            } else if course.began {
                console::say(Tone::Yellow, "  To try again, run in PowerShell:");
                console::say(Tone::Yellow, &format!("  {ONE_LINER}"));
            }
            console::say(
                Tone::Gray,
                &format!("  The installer's log: {}", console::log_path().display()),
            );
            // An update started from the app asks nothing, but someone is there to read this; only an unattended run
            // (`--yes`: get-kafka.ps1's own tests, CI) has nobody to press Enter
            if !o.unattended {
                console::pause("Press Enter to close this window");
            }
            code
        }
    }
}

/// The line that installs the kit, as the README and the Setup Guide give it.
const ONE_LINER: &str = "irm https://raw.githubusercontent.com/T-J-X/Koaxia-TTS/main/get-kafka.ps1 | iex";

/// `--install ... --check`: whether the install can go ahead, for the updater that asks before it hands over: the
/// checks that come before anything changes, without a window, a question or a log. Why not is on its last line.
fn check(o: &InstallOptions) -> i32 {
    let result = InstallMutex::take()
        .map_err(Stopped::from)
        .and_then(|_mutex| prepare(o).map(drop));
    match result {
        Ok(()) => EXIT_OK,
        Err(Stopped { code, why }) => {
            console::say(Tone::Plain, &format!("{CHECK_SAYS}{why}"));
            code
        }
    }
}

/// After a stop that came once the earlier install was being taken apart: whichever app is there (else the kit's) gets its
/// Start menu entry and its place in the tray at logon back, so the player can press Download update again. Then the app is
/// opened again, when it was open.
fn put_back(o: &InstallOptions, course: &mut Course) {
    course.app_closed = None;
    let there = course.dirs.iter().find_map(|d| {
        std::iter::once(APP_EXE)
            .chain(LEGACY_APP_EXES)
            .map(|name| d.join(name))
            .find(|p| p.is_file())
            .map(|exe| (d, exe))
    });
    if course.began
        && let Some((dir, exe)) = there.or_else(|| {
            // (the one in a folder others could change goes when that is locked)
            let dir = course.dirs.first().filter(|d| sys::only_admins_change(d))?;
            Some((dir, steps::install_app_exe(&course.kit, dir).ok()??))
        })
    {
        let shortcut = steps::new_app_shortcut(dir, &exe);
        let task = if course.no_task {
            Ok(())
        } else {
            steps::register_tray_task(&course.user, &exe)
        };
        match shortcut.map(|_| ()).and(task) {
            Ok(()) => console::line("Koaxia TTS is in the Start menu again (the voice is not finished)"),
            Err(why) => console::warn(&format!("could not put Koaxia TTS back into the Start menu: {why}")),
        }
    }
    if course.app_was_open {
        open_again(o, course.no_task, &course.dirs);
    }
}

/// Before files that a running program would hold are replaced: a server that something started since (a line spoken by
/// another program does) is ended, and an app that is about to find its name taken.
fn close_again(course: &mut Course) -> R<()> {
    course.app_was_open |= procs::stop_app();
    e(steps::stop_all())
}

/// What the checks before any change have settled.
struct Plan {
    kit: PathBuf,
    version_text: String,
    kit_version: String,
    full_kit: bool,
    native: Option<native::Kit>,
    install_dir: String,
    earlier: Vec<String>,
    user: String,
    player_name: String,
    /// The versions a kept Python environment must have.
    pins: Vec<(String, String)>,
}

impl Plan {
    fn pins(&self) -> Vec<(&str, &str)> {
        self.pins.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect()
    }
}

/// A path from outside made full (as [IO.Path]::GetFullPath): a relative or `..` path, or `/`, never slips past the
/// checks that compare folders.
fn full(path: &str) -> R<String> {
    sys::full_path(path).map_err(|e| format!("{path} is not a usable path: {e}"))
}

/// The exe players get installs only the kit it came with: it is that kit's app (`folder::is_kits_app`), as the kit brings it. That
/// one has no signature, an installed one has. What Windows asks the player about is then what is installed.
fn own_kit(kit: &str) -> R<()> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let me = sys::real_path(&me.display().to_string());
    if cfg!(feature = "test-hooks") || (folder::is_kits_app(&me, kit) && !sign::this_exe_is_signed()) {
        return Ok(());
    }
    Err(format!(
        "this Koaxia TTS.exe did not come with that kit: use the one-line installer, or {} as the kit's zip has it",
        Path::new(kit).join("app").join(APP_EXE).display()
    ))
}

/// Everything that can stop the install before it changes anything.
fn prepare(o: &InstallOptions) -> Result<Plan, Stopped> {
    if !is_admin() {
        return Err("Run this as administrator: Windows asks to allow changes; click Yes."
            .to_string()
            .into());
    }
    // Read from where it is: a kit behind a junction (an AppData moved to another disk) is that folder, and every check
    // below that refuses a link on the way means one in the kit
    let kit_s = sys::real_path(&full(&o.kit)?);
    let kit = PathBuf::from(&kit_s);
    let version_text = rules::kit_version_text(&kit).map_err(|lacks| {
        format!(
            "{kit_s} is not a whole kit (it has no {}): extract the kit's zip again, with room on the disk for all of it, or use the one-line installer",
            lacks.replace('/', "\\")
        )
    })?;
    own_kit(&kit_s)?;
    let named = steps::registered_dir();
    let registered = folder::registered_here(named.as_deref(), sys::drive_there);
    let requested = o.install_dir.as_deref().map(full).transpose()?;
    let really = registered.map(|r| steps::registered_really(r.to_string()));
    let install_dir = folder::resolve_install_dir(requested.as_deref(), really.as_deref(), &sys::program_files());
    // Never the folder this kit runs from
    let earlier = folder::without_kit(steps::earlier_kit_folders(&install_dir, registered), &kit_s);
    let user = o.user.clone().unwrap_or_else(steps::playing_user);
    let player_name = match &o.player_name {
        Some(n) => n.clone(),
        None => crate::win::settings::player_name().unwrap_or_default(),
    };
    let mut plan = Plan {
        kit_version: rules::kit_version_label(&version_text),
        version_text,
        full_kit: kit.join("kit-manifest.txt").is_file(),
        native: None,
        install_dir,
        earlier,
        user,
        player_name: crate::health::clean_player_name(&player_name),
        pins: test_pins().unwrap_or_else(|| {
            rules::kit_pins()
                .iter()
                .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
                .collect()
        }),
        kit,
    };
    let (kit, install_dir) = (&plan.kit, &plan.install_dir);

    console::boxed(
        "KOAXIA TTS // INSTALLER (RUST)",
        &[
            format!("version:      {}", plan.kit_version),
            format!("from:         {kit_s}"),
            format!("install into: {install_dir}"),
            format!("for user:     {}", plan.user),
            format!("github:       {}", crate::GITHUB_URL),
        ],
        Tone::Magenta,
    );
    if let Some(gone) = named.as_deref().filter(|_| registered.is_none()) {
        console::warn(&format!(
            "an earlier kit was in {gone}, on a disk that is not there: installing into {install_dir}"
        ));
    }

    // ---- 0. Checks, before anything changes ------------------------------------------------------------
    console::step(1, 7, "PRE-FLIGHT TELEMETRY // CHECKING KIT & HARDWARE");
    if kit.join(native::PARTS).try_exists().map_err(|err| err.to_string())? {
        console::to_log(native::BUILD_ID);
        if o.no_voice_test {
            return Err("Beta setup must verify the new voice before it can finish. Use --yes for a silent Windows speech test.".to_string().into());
        }
        let dir = Path::new(install_dir);
        let verified = native::preflight(kit, dir, o.skip_python).map_err(|problem| match problem {
            native::Problem::Full(why) => Stopped {
                code: EXIT_FULL_KIT,
                why,
            },
            native::Problem::Bad(why) => Stopped::from(why),
        })?;
        check_bridge(kit)?;
        check_install_dir(
            install_dir,
            &kit_s,
            &plan.earlier,
            o.skip_python,
            Some(verified.space_gb()),
        )?;
        native_install::check_destination(dir, &verified)?;
        e(setup::temp_dir().map(drop))?;
        console::line("Native kit and voice verified. The processor is available without a graphics card.");
        plan.native = Some(verified);
        return Ok(plan);
    }
    if !o.skip_python
        && test_pins().is_none()
        && (o.standard
            || !has_torch_wheel(&kit.join("wheels"))
            || !kit.join("wheels").join("requirements-lock.txt").is_file())
    {
        return Err(Stopped { code: EXIT_FULL_KIT, why: "This Alpha needs the full verified offline inference kit; online or standard-engine fallback is not supported.".into() });
    }
    if plan.full_kit {
        let missing = kit_manifest_missing(kit);
        if let Some(first) = missing.first() {
            return Err(format!(
                "The kit is not fully unzipped: {} file(s) missing or cut short, for example {first}. Delete the unzipped folder, make room on the disk, extract the zip again and run the install again.",
                missing.len()
            )
            .into());
        }
        console::line("kit complete");
    }
    check_bridge(kit)?;
    check_install_dir(install_dir, &kit_s, &plan.earlier, o.skip_python, None)?;
    if let Some(why) = own_model_in_the_way(Path::new(install_dir), o) {
        return Err(why.into());
    }
    if o.skip_python
        && let Some(why) = kept_python_problem(&plan)
    {
        return Err(Stopped {
            code: EXIT_FULL_KIT,
            why: format!("{why}, and a fast update brings no Python. This PC needs the full kit."),
        });
    }
    let in_there = |folder: &String| Path::new(folder).join(CLIP).is_file();
    let clip = in_there(&kit_s) || in_there(install_dir) || plan.earlier.iter().any(in_there);
    if o.skip_python && o.ref_audio.is_none() && o.checkpoint.is_none() && !clip {
        return Err(Stopped {
            code: EXIT_FULL_KIT,
            why: format!(
                r"the clip that Kafka's voice is cloned from is gone ({install_dir}\{CLIP}), and a fast update brings none. This PC needs the full kit."
            ),
        });
    }
    e(setup::temp_dir().map(drop))?;
    if !skip_gpu_check() {
        check_gpu()?;
    }
    Ok(plan)
}

/// The kit's voice engine is there, as it was built (step 2 puts it in place).
pub fn check_bridge(kit: &Path) -> R<()> {
    let dll = kit.join(KIT_BRIDGE);
    let bad = |what: &str| {
        format!(
            "kafka_sapi.dll in the kit {what} (antivirus?). Open Windows Security > Protection history, restore or allow kafka_sapi.dll if it is listed, then try again."
        )
    };
    if !dll.is_file() {
        return Err(bad("is missing"));
    }
    let sum = PathBuf::from(format!("{}.sha256", dll.display()));
    if let Ok(text) = std::fs::read_to_string(&sum) {
        let want = rules::sha256_from_text(&text).ok_or("kafka_sapi.dll.sha256 in the kit does not hold a SHA-256")?;
        if rules::file_sha256(&dll).map_err(|e| e.to_string())? != want {
            return Err(bad("has been changed or damaged"));
        }
    }
    Ok(())
}

/// The bridge DLL in a kit.
const KIT_BRIDGE: &str = r"bridge\dist\kafka_sapi.dll";
/// The clip Kafka's voice is cloned from, in a kit and in an install folder.
const CLIP: &str = r"refs\kafka_ref_clean.wav";

/// Why this PC's Python environment cannot be kept (`None`: it can), for an install that brings none: the one in the
/// install folder, or in an earlier folder that moves there; a whole one takes the place of half of one
/// (`steps::move_earlier_folder`). The same questions the install asks later, when the earlier kit is already taken apart: there
/// they would come too late.
fn kept_python_problem(plan: &Plan) -> Option<String> {
    let places = || std::iter::once(&plan.install_dir).chain(&plan.earlier);
    let whole = |d: &&String| steps::whole_environment(Path::new(d)) && steps::code_is_kept(d);
    let any = |d: &&String| Path::new(d).join(r"venv\Scripts\python.exe").is_file();
    let Some(dir) = places().find(whole).or_else(|| places().find(any)) else {
        return Some("there is no Python environment on this PC to keep".into());
    };
    let venv = Path::new(dir).join("venv");
    let held = (dir == &plan.install_dir).then_some(Path::new(dir));
    let why = if !steps::whole_environment(Path::new(dir)) {
        "it is not whole"
    } else if !steps::code_is_kept(dir) || !python::trusted_venv(&venv, held) {
        "other programs could change it"
    } else if !python::kept_venv(&venv, &plan.pins()) {
        "it is not this kit's"
    } else {
        return None;
    };
    Some(format!("the Python environment in {dir} cannot be kept ({why})"))
}

fn install_inner(o: &InstallOptions, course: &mut Course) -> Result<i32, Stopped> {
    let plan = prepare(o)?;
    let pins = plan.pins();
    let Plan {
        kit,
        version_text,
        kit_version,
        full_kit,
        install_dir,
        earlier,
        user,
        ..
    } = &plan;
    let dir = PathBuf::from(install_dir);
    course.dirs = std::iter::once(&dir)
        .cloned()
        .chain(earlier.iter().map(PathBuf::from))
        .collect();
    course.user.clone_from(user);
    course.kit.clone_from(kit);
    // The app starts with Windows as it did before, unless this install is told
    let no_task = o.no_task || (!o.start_with_windows && steps::start_with_windows() == Some(false));
    course.no_task = no_task;
    while procs::wow_running() {
        watched::game(true);
        if watched::asks_to_cancel() {
            return Ok(EXIT_CANCELLED);
        }
        if watched::is() {
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        if o.unattended {
            // Nobody would see the question
            return Err("World of Warcraft is running: close it completely, then try again."
                .to_string()
                .into());
        }
        if console::ask(
            "World of Warcraft is running: close it completely, then press Enter (or Q to stop)",
            &["", "Q"],
            "",
        ) == "Q"
        {
            return Ok(EXIT_CANCELLED);
        }
        // No console input (an empty line at once): check again every 2 s, not in a busy loop
        std::thread::sleep(Duration::from_secs(2));
    }
    watched::game(false);
    if !o.yes {
        let pick = console::ask("Install now? (Y = install, Q = cancel)", &["Y", "Q"], "Y");
        if pick == "Q" {
            console::say(Tone::Yellow, "  Install cancelled.");
            return Ok(EXIT_CANCELLED);
        }
    }

    if let Some(verified) = &plan.native {
        return native_install::install(o, course, &plan, verified);
    }

    // ---- 1. The voice model ---------------------------------------------------------------------------
    let checkpoint_in = o.checkpoint.clone().unwrap_or_else(|| BASE_MODEL.to_string());
    let is_repo = rules::is_repo_id(&checkpoint_in) && !Path::new(&checkpoint_in).exists();
    let checkpoint_in = if is_repo { checkpoint_in } else { full(&checkpoint_in)? };
    let (kind, mut checkpoint) = if is_repo {
        (
            if checkpoint_in.ends_with("-Base") {
                "base".to_string()
            } else {
                "custom_voice".to_string()
            },
            checkpoint_in.clone(),
        )
    } else {
        let c = folder::trim_dir(&checkpoint_in);
        let why = checkpoint_problem(Path::new(&c), &o.speaker);
        if let Some(w) = why {
            return Err(format!("{c} is not a usable checkpoint: {w}").into());
        }
        let kind = std::fs::read_to_string(Path::new(&c).join("config.json"))
            .ok()
            .and_then(|t| rules::checkpoint_kind(&t))
            .unwrap_or_default();
        (kind, c)
    };
    let clone = kind == "base";
    let mut ref_audio = match &o.ref_audio {
        Some(r) => PathBuf::from(full(r)?),
        None => kit.join(CLIP),
    };
    let mut ref_text: Option<PathBuf> = None;
    if clone {
        if !ref_audio.is_file() {
            // A fast update has no refs\: the clip an earlier install copied is used, where it is after the move
            let kept = std::iter::once(dir.clone())
                .chain(earlier.iter().map(PathBuf::from))
                .any(|d| d.join(CLIP).is_file());
            if o.ref_audio.is_none() && kept {
                ref_audio = dir.join(CLIP);
            } else {
                return Err(format!("no reference clip at {} (pass --ref-audio)", ref_audio.display()).into());
            }
        }
        let t = match &o.ref_text {
            Some(r) => PathBuf::from(full(r)?),
            None => ref_audio.with_extension("txt"),
        };
        // A file in the install folder may still be in the earlier folder that moves into it
        let moving = |p: &Path| {
            p.strip_prefix(&dir)
                .is_ok_and(|rel| earlier.iter().any(|e| Path::new(e).join(rel).is_file()))
        };
        if t.is_file() || moving(&t) {
            ref_text = Some(t);
        } else {
            console::warn(&format!(
                "no transcript for the reference clip ({}): only the voice is cloned, not the delivery",
                t.display()
            ));
        }
        console::line(&format!("voice:        {checkpoint} cloning {}", ref_audio.display()));
    } else {
        console::line(&format!(
            "voice:        {checkpoint} (fine-tuned speaker '{}')",
            o.speaker
        ));
    }

    // ---- 2. Files -------------------------------------------------------------------------------------
    if watched::asks_to_cancel() {
        return Ok(EXIT_CANCELLED);
    }
    watched::changes();
    console::step(
        2,
        7,
        "CLEAN REINSTALL // REMOVING EARLIER KITS, DEPLOYING THE APP, BRIDGE & PIPER",
    );
    (course.app_was_open, course.app_closed) = procs::keep_app_closed();
    procs::updater_gone();
    procs::stop_tray();
    // The DLL still in use (WoW or another program speaking with the voice): checked while nothing has been removed
    for candidate in course.dirs.iter().map(|d| d.join(BRIDGE)) {
        if candidate.is_file() && dll_in_use(&candidate) {
            return Err("kafka_sapi.dll is in use (WoW, or another program speaking with the voice, is still running?): close it and run the install again. Nothing was removed.".to_string().into());
        }
    }
    e(steps::stop_all())?;
    course.began = true;
    // The app's logon task goes until step 6: whether it was there is kept meanwhile
    e(steps::save_start_with_windows(!no_task))?;
    let task_dirs = e(steps::take_over(install_dir, earlier))?;
    // Locked, and held where it is until the install ends, before anything in it is deleted
    let (protected, _pin) = e(steps::protect_install_folder(install_dir))?;
    // (asked while the environment that tells whose the Python is is there)
    let theirs = steps::theirs(&dir);
    e(steps::make_room(&dir, theirs))?;
    e(steps::mark_unfinished(&dir, Some(version_text)))?;
    e(steps::known_here(install_dir))?;
    // The app first, in the Start menu and in the tray at logon: whatever stops the rest (an error, this window closed,
    // the power gone), there is one to open. The old entries go only then
    let app_exe = e(steps::install_app_exe(kit, &dir))?;
    let mut entry = None;
    if let Some(exe) = &app_exe {
        entry = steps::new_app_shortcut(&dir, exe).ok();
        if !no_task {
            let _ = steps::register_tray_task(user, exe);
        }
    }
    let python_comes = !o.skip_python && o.python.is_none() && kit.join(r"python\python.exe").is_file();
    e(steps::clean(
        install_dir,
        user,
        earlier,
        &task_dirs,
        &pins,
        entry.as_deref(),
        python_comes,
    ))?;
    // A checkpoint or reference clip given inside a folder that just moved is followed to where it is now
    let follow = |p: &str| -> String {
        if Path::new(p).exists() {
            return p.to_string();
        }
        earlier
            .iter()
            .find_map(|e| rules::under_dir(p, e).map(|rest| format!("{install_dir}{rest}")))
            .filter(|moved| Path::new(moved).exists())
            .unwrap_or_else(|| p.to_string())
    };
    if !is_repo {
        checkpoint = follow(&checkpoint);
    }
    ref_audio = PathBuf::from(follow(&ref_audio.display().to_string()));
    ref_text = ref_text.map(|t| PathBuf::from(follow(&t.display().to_string())));
    match protected {
        steps::Protected::Made => console::line(&format!(
            "{install_dir} now has Program Files' permissions (administrators change it, users read and run it)"
        )),
        steps::Protected::Changed => console::line(&format!(
            "{install_dir} now has Program Files' permissions; the Python environment is made again (users could change it before)"
        )),
        _ => {}
    }
    e(std::fs::create_dir_all(dir.join("server")))?;
    // Beside the old one until it is signed: WoW loads none that is not, so a stop in between would leave it silent
    let dll_target = dir.join(BRIDGE);
    let dll_new = dir.join(BRIDGE_NEW);
    e(sys::copy_file(&kit.join(KIT_BRIDGE), &dll_new))?;
    for f in ["kafka_server.py", "requirements.txt", "requirements-fast.txt"] {
        e(sys::copy_file(&kit.join("server").join(f), &dir.join("server").join(f)))?;
    }
    e(sys::copy_tree_files(
        &kit.join(r"server\kafkatts"),
        &dir.join(r"server\kafkatts"),
    ))?;
    remove_pycache(&dir.join(r"server\kafkatts"));
    let lexicon = dir.join(r"server\lexicon.txt");
    let lexicon_default = dir.join(r"server\lexicon.default.txt");
    let kit_lexicon = kit.join(r"server\lexicon.txt");
    // (this kit's own is no edit either: an install may have stopped between the two files)
    let same = [&lexicon_default, &kit_lexicon]
        .iter()
        .any(|its| folder::same_file(&lexicon, its));
    match rules::lexicon_action(lexicon.is_file(), same) {
        Lexicon::Update => {
            e(sys::copy_file(&kit_lexicon, &lexicon))?;
            console::line("updated lexicon.txt with new pronunciations");
        }
        Lexicon::KeepEdited => console::line("keeping your edited lexicon.txt (the kit's is lexicon.default.txt)"),
        Lexicon::Copy => e(sys::copy_file(&kit_lexicon, &lexicon))?,
    }
    e(sys::copy_file(&kit_lexicon, &lexicon_default))?;
    for f in KIT_TOOL_FILES {
        let from = kit.join("install").join(f);
        if from.is_file() {
            e(sys::copy_file(&from, &dir.join(f)))?;
            steps::strip_zone(&dir.join(f));
        }
    }
    steps::install_runtime(kit, &dir);
    let kit_assets = kit.join(r"install\assets");
    if kit_assets.is_dir() {
        e(sys::copy_tree_files(&kit_assets, &dir.join("assets")))?;
    }
    let mut piper_voice = Some(dir.join("piper").join(PIPER_VOICE));
    let kit_piper = kit.join("piper");
    if kit_piper.join(PIPER_VOICE).is_file() {
        e(std::fs::create_dir_all(dir.join("piper")))?;
        for entry in e(std::fs::read_dir(&kit_piper))?.flatten() {
            let n = entry.file_name().to_string_lossy().to_string();
            if n.starts_with(PIPER_VOICE) {
                e(steps::copy_voice_file(&entry.path(), &dir, &format!(r"piper\{n}")))?;
            }
        }
    } else if piper_voice.as_ref().is_some_and(|p| p.is_file()) {
        console::line("keeping the existing Piper voice");
    } else {
        console::warn("the kit has no Piper voice (piper\\): while Kafka's model loads, lines go to the backup voice");
        piper_voice = None;
    }
    if clone {
        let place = |from: &Path| -> R<PathBuf> {
            let rel = format!(r"refs\{}", from.file_name().unwrap_or_default().to_string_lossy());
            e(steps::copy_voice_file(from, &dir, &rel))?;
            Ok(ours::under(&dir, &rel))
        };
        ref_audio = place(&ref_audio)?;
        ref_text = ref_text.as_deref().map(place).transpose()?;
        for name in ["kafka_ref_short.wav", "kafka_ref_short.txt"] {
            let short = kit.join("refs").join(name);
            if short.is_file() {
                place(&short)?;
            }
        }
    }
    // Signing writes in the file itself: the app and the scripts are signed in a folder of the installer's own, and put in
    // their places whole
    let signing = e(setup::setup_dir())?;
    let app = app_exe.as_deref().map(|_| APP_EXE);
    let beside: Vec<&str> = (SIGNED_SCRIPTS.into_iter().chain(app))
        .filter(|name| dir.join(name).is_file())
        .collect();
    let mut to_sign: Vec<PathBuf> = vec![dll_new.clone()];
    for name in &beside {
        e(sys::copy_file(&dir.join(name), &signing.join(name)))?;
        to_sign.push(signing.join(name));
    }
    let sign_refs: Vec<&Path> = to_sign.iter().map(PathBuf::as_path).collect();
    let thumbprint = e(sign::sign_and_trust(&sign_refs))?;
    close_again(course)?; // (a program that runs cannot be replaced)
    for name in &beside {
        e(sys::copy_file(&signing.join(name), &dir.join(name)))?;
        let _ = sys::flush_file(&dir.join(name));
    }
    let _ = sys::flush_file(&dll_new);
    let _ = sys::remove_tree(&signing);
    sys::replace_file(&dll_new, &dll_target).map_err(|err| {
        format!("cannot replace {} (is WoW, or another program speaking with the voice, still running? close it and run the install again): {err}", dll_target.display())
    })?;
    sign::remove_certificates_but(&thumbprint); // one at a time: the last install's goes, nothing needs it now
    console::line(&format!("bridge: {}", dll_target.display()));
    console::line(&format!(
        "signed kafka_sapi.dll and {} more files (the app and the scripts), and trusted the signature on this PC only (certificate {thumbprint}, private key deleted)",
        to_sign.len() - 1
    ));

    // ---- 3. Python, PyTorch and qwen-tts --------------------------------------------------------------
    let venv = dir.join("venv");
    let venv_python = venv.join(r"Scripts\python.exe");
    let venv_pythonw = venv.join(r"Scripts\pythonw.exe");
    let kit_wheels = kit.join("wheels");
    let offline = has_torch_wheel(&kit_wheels) && !o.standard;
    let marker = venv.join(ours::VENV_OK);
    let remove_venv = || {
        e(sys::remove_tree_in_order(
            &venv,
            &ours::VENV_MARKS,
            sys::InUse::KeepsAll,
        ))
    };
    let mut restart_needed = false;
    // A venv the installer did not make in a locked folder is never run as administrator: it is made again. A fast update
    // cannot make one (`kept_python_problem` has asked before anything changed)
    if venv_python.is_file() && !python::trusted_venv(&venv, Some(&dir)) {
        console::line("the Python environment could be changed by users: making it again");
        remove_venv()?;
    }
    if o.skip_python && !venv_python.is_file() {
        let stayed = earlier
            .iter()
            .find(|from| Path::new(from).join(r"venv\Scripts\python.exe").is_file());
        return Err(Stopped {
            code: EXIT_FAILED,
            why: match stayed {
                Some(from) => format!(
                    "the Python environment could not move out of {from}: something in it is in use. Restart the PC, then update again"
                ),
                None => format!(
                    "the Python environment in {install_dir} is gone, and a fast update brings none. Get the full kit, in PowerShell: $env:KAFKA_FULL_KIT = '1'; {ONE_LINER}"
                ),
            },
        });
    }
    if !o.skip_python {
        console::step(
            3,
            7,
            if offline {
                "PYTHON & PYTORCH RUNTIME (OFFLINE KIT, NO DOWNLOAD)"
            } else {
                "PYTHON & PYTORCH CUDA 12.8 RUNTIME (~3 GB DOWNLOAD FIRST TIME)"
            },
        );
        restart_needed = setup::install_vc_runtime(kit);
        // The kit's Python is whole before it has its name, and the one that is there stays until then. (The next install may
        // have an earlier folder's environment go on with what is here by that name)
        let (private, coming) = (dir.join("python"), dir.join(format!("python{}", ours::COPYING)));
        if python_comes {
            console::line(&format!("copying the kit's Python to {}", private.display()));
            e(sys::remove_tree(&coming))?;
            e(sys::copy_tree_files(&kit.join("python"), &coming))?;
        }
        close_again(course)?; // a server runs from the Python that goes now
        // Not whole while its Python is replaced and pip works on it: a stop in between must not pass for a finished one at
        // the next update
        let finished = marker.is_file();
        if venv.is_dir() {
            e(sys::write_file(&venv.join(ours::VENV_MADE), b""))?; // (it stays known as the kit's)
        }
        let _ = std::fs::remove_file(&marker);
        let mut py: Option<PathBuf> = o.python.clone().map(PathBuf::from);
        if python_comes {
            if private.exists() && theirs.python {
                let why = "it may be another program's, and this kit brings a Python by that name";
                e(steps::set_aside(&private, &dir, why))?;
            } else {
                e(sys::remove_tree_in_order(&private, &[], sys::InUse::KeepsAll))?;
            }
            if sys::patiently(|| std::fs::rename(&coming, &private)).is_err() {
                e(sys::copy_tree_files(&coming, &private))?; // (an antivirus still looks at something in it)
                let _ = sys::remove_tree(&coming);
            }
            py = Some(private.join("python.exe"));
        } else if py.is_none() && *full_kit {
            return Err(
                "the kit's Python (python\\python.exe) is missing: extract the zip again and run the install again"
                    .to_string()
                    .into(),
            );
        }
        let kept_python = dir.join(r"python\python.exe");
        if py.is_none() && kept_python.is_file() {
            py = Some(kept_python);
        }
        let py = match py {
            Some(p) => p,
            None => e(python::find_python(!o.yes))?,
        };
        if !python::trusted_interpreter(&py, Some(&dir)) {
            return Err(format!(
                "{} is a Python a program you run could change; the installer runs as administrator and will not run it",
                py.display()
            )
            .into());
        }
        console::line(&format!("python: {}", py.display()));
        if venv_python.is_file() && !python::venv_base_ok(&venv, &py) {
            console::line("the old virtual environment was made with another Python: making it again");
            remove_venv()?;
        } else if venv_python.is_file() && !finished {
            console::line(
                "an earlier install stopped part way (or was an older version): making the virtual environment again",
            );
            remove_venv()?;
        }
        if !venv_python.is_file() {
            e(python::make_venv(&py, &venv))?;
        }
        let wheels_s = kit_wheels.display().to_string();
        let mut from: Vec<&str> = Vec::new();
        if offline {
            from.extend(["--no-index", "--find-links", &wheels_s]);
        }
        let pip = |args: &[&str], what: &str| -> R<()> {
            let mut a = vec!["-I", "-m", "pip"];
            a.extend_from_slice(args);
            e(setup::run_shown(&venv_python, &a, what))
        };
        let mut a = vec!["install", "--upgrade", "pip", "--quiet", "--disable-pip-version-check"];
        a.extend(&from);
        pip(&a, "updating pip")?;
        let lock = kit_wheels.join("requirements-lock.txt");
        let lock_s = lock.display().to_string();
        if offline && lock.is_file() {
            console::line(
                "installing PyTorch and the voice's packages from the kit (5 to 10 minutes; the window may look still)",
            );
            let _ = setup::capture(&venv_python, &["-I", "-m", "pip", "uninstall", "-y", "qwen-tts"]);
            let mut a = vec!["install"];
            a.extend(&from);
            a.extend(["--no-cache-dir", "--disable-pip-version-check", "-r", &lock_s]);
            pip(&a, "installing the packages from the kit")?;
        } else {
            let torch = "torch==2.10.0";
            let torchaudio = "torchaudio==2.10.0";
            if offline {
                let mut a = vec!["install"];
                a.extend(&from);
                a.extend([torch, torchaudio]);
                pip(&a, "installing PyTorch from the kit")?;
            } else {
                pip(
                    &[
                        "install",
                        torch,
                        torchaudio,
                        "--index-url",
                        "https://download.pytorch.org/whl/cu128",
                    ],
                    "installing PyTorch (check the internet connection and run the install again)",
                )?;
            }
            let fast = dir.join(r"server\requirements-fast.txt").display().to_string();
            let standard = dir.join(r"server\requirements.txt").display().to_string();
            if !o.standard {
                let _ = setup::capture(&venv_python, &["-I", "-m", "pip", "uninstall", "-y", "qwen-tts"]);
                let mut a = vec!["install"];
                a.extend(&from);
                a.extend(["-r", &fast]);
                pip(&a, "installing faster-qwen3-tts")?;
            } else {
                let _ = setup::capture(
                    &venv_python,
                    &["-I", "-m", "pip", "uninstall", "-y", "faster-qwen3-tts", "qwen-tts-hf"],
                );
                pip(&["install", "-r", &standard], "installing qwen-tts")?;
            }
            let mut a = vec!["install"];
            a.extend(&from);
            a.push("piper-tts==1.9.0");
            pip(&a, "installing piper-tts")?;
        }
        // It says that all of it is there: on the disk too, after a power cut
        let _ = sys::flush_disk(&dir);
        let text = format!("installed {}, kit {kit_version}\r\n", crate::paths::log_stamp());
        e(sys::write_file(&marker, text.as_bytes()))?;
    }
    if !skip_torch_probe() {
        let probe = setup::ran(&venv_python, &["-I", "-c", rules::TORCH_PROBE]);
        if probe.code != 0 {
            // Why is in what Python says on its error stream
            let said = format!("{}\n{}", probe.out, probe.err);
            for line in rules::last_lines(&said, 8) {
                console::say(Tone::Red, &format!("    {line}"));
            }
            let _ = std::fs::remove_file(&marker);
            if rules::torch_too_old(&said) {
                return Err("this graphics card is too old for the voice's PyTorch: it needs an NVIDIA RTX 20-series / GTX 16-series or newer".to_string().into());
            }
            return Err(
                "PyTorch does not load (the red lines above say why). Run the install again; if it stops here again, attach a photo of this window to a new issue: https://github.com/T-J-X/Koaxia-TTS/issues"
                    .to_string()
                    .into(),
            );
        }
        let gpu = probe.out.lines().rfind(|l| l.contains(" | ")).unwrap_or("").to_string();
        if gpu.ends_with("| none") {
            console::warn(&format!(
                "PyTorch ({gpu}) sees no CUDA GPU: the voice would run on the CPU, far too slowly for chat. Update the NVIDIA driver (nvidia.com/drivers) and restart the PC."
            ));
        } else {
            console::line(&format!("PyTorch {gpu}"));
        }
    }
    if is_repo {
        if let Some(why) = own_model_in_the_way(&dir, o) {
            return Err(why.into()); // (it came with an earlier folder)
        }
        let rel = model_place(&checkpoint);
        let (model_dir, bundled) = (ours::under(&dir, &rel), ours::under(kit, &rel));
        let half = rel.eq_ignore_ascii_case(ours::KIT_MODEL) && ours::half_model(&dir);
        let whole = !half && checkpoint_problem(&model_dir, &o.speaker).is_none();
        let comes = checkpoint_problem(&bundled, &o.speaker).is_none(); // (a full kit has it)
        let installed = whole && (!comes || sys::tree_sizes(&model_dir) == sys::tree_sizes(&bundled));
        if !installed {
            steps::say_model_is_read(&dir);
        }
        // Weights that no kit brought are the player's, also when something else that a voice needs is missing
        let own = !installed && ours::own_model(&dir, &rel);
        let kept = own && steps::stays_behind_a_link(&model_dir);
        if own && !kept {
            let why = "it is not the kit's own, which goes there now";
            e(steps::set_aside(&model_dir, &dir, why))?;
        }
        if installed || kept {
            console::line("The voice model is already installed");
        } else if comes {
            console::line(
                "Copying the model that came with the kit (4.5 GB, a few minutes; the window may look still)",
            );
            if ours::own_new(&model_dir) {
                let why = "the kit's own is copied under that name first";
                e(steps::set_aside(&model_dir.join(ours::WEIGHTS_NEW), &dir, why))?;
            }
            e(sys::copy_tree_files(&bundled, &model_dir))?;
            if let Some(why) = checkpoint_problem(&model_dir, &o.speaker) {
                return Err(format!("copying the model to {} failed: {why}", model_dir.display()).into());
            }
            // Its size is all a later install compares: after a power cut it would be right with nothing in the file
            let _ = sys::flush_disk(&model_dir);
        } else {
            console::line(&format!("Downloading {checkpoint} (about 4.5 GB the first time)"));
            let md = model_dir.display().to_string();
            e(setup::run_shown(
                &venv_python,
                &[
                    "-I",
                    "-c",
                    "import sys; from huggingface_hub import snapshot_download; snapshot_download(sys.argv[1], local_dir=sys.argv[2])",
                    &checkpoint,
                    &md,
                ],
                &format!("downloading {checkpoint}"),
            ))?;
        }
        checkpoint = model_dir.display().to_string();
    }

    // ---- 4. The server's scheduled task ---------------------------------------------------------------
    close_again(course)?; // a server started since would be one in an environment that was not whole
    let server_dir = dir.join("server");
    let spec = ServerSpec {
        server_py: server_dir.join("kafka_server.py").display().to_string(),
        checkpoint: checkpoint.clone(),
        port: o.port,
        voice: if clone {
            VoiceSpec::Clone {
                ref_audio: ref_audio.display().to_string(),
                ref_text: ref_text.as_ref().map(|t| t.display().to_string()),
            }
        } else {
            VoiceSpec::Speaker(o.speaker.clone())
        },
        piper: piper_voice.as_ref().map(|p| p.display().to_string()),
    };
    let args = spec.args();
    let start_cmd = dir.join("start-server.cmd");
    let pythonw_s = venv_pythonw.display().to_string();
    let base = python::base_pythonw(&venv_pythonw).map(|b| b.display().to_string());
    let lines = rules::start_server_cmd(
        SERVER_TASK,
        &pythonw_s,
        &args,
        &server_dir.display().to_string(),
        o.port,
        base.as_deref(),
    );
    e(write_oem(&start_cmd, &lines))?;
    let w = |name: &str, value: &str| {
        crate::win::settings::write_string(sys::HKLM, SETTINGS_KEY, name, value).map_err(|e| e.to_string())
    };
    w("ServerPythonw", &pythonw_s)?;
    w("ServerArgs", &args.join(" "))?;
    w("ServerDir", &server_dir.display().to_string())?;
    steps::clear_quit_flag_and_tries(user);
    console::step(4, 7, "REGISTERING THE TTS SERVER TASK");
    e(steps::register_server_task(
        user,
        &pythonw_s,
        &args,
        &server_dir.display().to_string(),
    ))?;
    finish(
        o,
        course,
        &plan,
        Ready {
            app_exe,
            restart_needed,
            checkpoint,
            voice: spec.voice_label(),
            thumbprint,
        },
    )
}

struct Ready {
    app_exe: Option<PathBuf>,
    restart_needed: bool,
    checkpoint: String,
    voice: String,
    thumbprint: String,
}

/// Shared end of setup. Both layouts must register the same COM class,
/// token, shortcuts and tray, and exercise the actual Windows voice.
fn finish(o: &InstallOptions, course: &mut Course, plan: &Plan, ready: Ready) -> Result<i32, Stopped> {
    let Plan {
        kit,
        install_dir,
        user,
        player_name,
        ..
    } = plan;
    let Ready {
        app_exe,
        restart_needed,
        checkpoint,
        voice,
        thumbprint,
    } = ready;
    let no_task = course.no_task;
    let native = plan.native.is_some();
    let dir = PathBuf::from(install_dir);
    let start_cmd = dir.join("start-server.cmd");
    let dll_target = dir.join(BRIDGE);
    let lexicon = dir.join("server").join("lexicon.txt");
    let w = |name: &str, value: &str| {
        crate::win::settings::write_string(sys::HKLM, SETTINGS_KEY, name, value).map_err(|e| e.to_string())
    };
    if !no_task {
        match com::run_task(SERVER_TASK) {
            Ok(()) => console::line(&format!("task '{SERVER_TASK}' registered and started")),
            Err(why) => console::warn(&format!("task '{SERVER_TASK}' is registered but did not start: {why}")),
        }
    } else {
        console::line(&format!("task '{SERVER_TASK}' registered (on demand only)"));
    }

    // ---- 5. The COM class and the voice token --------------------------------------------------------
    console::step(5, 7, &format!("REGISTERING 64-BIT SAPI VOICE '{}'", o.voice_name));
    steps::remove_kit_voice_registration();
    let class_key = format!(r"SOFTWARE\Classes\CLSID\{CLSID}");
    let ws = |key: &str, name: &str, value: &str| {
        crate::win::settings::write_string(sys::HKLM, key, name, value).map_err(|e| e.to_string())
    };
    ws(&class_key, "", "Kafka TTS SAPI bridge")?;
    ws(
        &format!(r"{class_key}\InprocServer32"),
        "",
        &dll_target.display().to_string(),
    )?;
    ws(&format!(r"{class_key}\InprocServer32"), "ThreadingModel", "Both")?;
    let token_key = rules::token_key_name(&o.voice_name);
    let token = format!(r"{VOICE_TOKENS}\{token_key}");
    let backup = format!(r"{BACKUP_TOKENS}\{token_key}");
    // The voicepack's own Kafka, before this voice takes its place
    if let Some(other) = e(steps::save_other_voice(&token_key))? {
        console::line(&format!(
            "kept the previous '{}' ({other}) as the backup voice",
            o.voice_name
        ));
    }
    ws(&token, "", &o.voice_name)?;
    ws(&token, "409", &o.voice_name)?;
    ws(&token, "CLSID", CLSID)?;
    ws(&token, "ServerHost", "127.0.0.1")?;
    e(crate::win::settings::write_dword(
        sys::HKLM,
        &token,
        "ServerPort",
        u32::from(o.port),
    ))?;
    e(crate::win::settings::write_dword(
        sys::HKLM,
        &token,
        "FirstAudioMs",
        6000,
    ))?;
    ws(
        &token,
        "StartCommand",
        &rules::start_command(&sys::windows_dir(), &start_cmd.display().to_string()),
    )?;
    let voices: Vec<(String, String, String)> = sys::subkeys(sys::HKLM, VOICE_TOKENS)
        .into_iter()
        .map(|k| {
            let p = format!(r"{VOICE_TOKENS}\{k}");
            let c = crate::win::settings::read_string(sys::HKLM, &p, "CLSID").unwrap_or_default();
            let l = crate::win::settings::read_string(sys::HKLM, &format!(r"{p}\Attributes"), "Language")
                .unwrap_or_default();
            (k, c, l)
        })
        .collect();
    let backup_full = format!(r"HKEY_LOCAL_MACHINE\{backup}");
    match rules::fallback_token(steps::voice_can_speak(&backup), &backup_full, &voices, CLSID) {
        Some(f) => {
            ws(&token, "FallbackToken", &f)?;
            console::line(&format!("backup voice (it speaks while the TTS server is off): {f}"));
        }
        None => {
            let _ = sys::delete_value(sys::HKLM, &token, "FallbackToken");
            console::warn("no backup voice found: lines are silent while the TTS server is off");
        }
    }
    for (k, v) in [
        ("Name", o.voice_name.as_str()),
        ("Gender", "Female"),
        ("Age", "Adult"),
        ("Language", "409"),
        ("Vendor", "Spoken Players"),
    ] {
        ws(&format!(r"{token}\Attributes"), k, v)?;
    }
    w("InstallDir", install_dir)?;
    w("Checkpoint", &checkpoint)?;
    w("Voice", &voice)?;
    w("TokenKey", &token_key)?;
    w("User", user)?;
    w("PlayerName", player_name)?;
    w("Certificate", &thumbprint)?;

    let mut webview2 = "not needed (no app)".to_string();
    if app_exe.is_some() {
        webview2 = if webview2_installed() {
            "installed".into()
        } else {
            let get = o.yes
                || console::ask(
                    "Koaxia TTS needs the Microsoft Edge WebView2 Runtime (a free Microsoft download). Install it now? (Y/N)",
                    &["Y", "N"],
                    "Y",
                ) == "Y";
            let why = if get { install_webview2() } else { Err("skipped".into()) };
            match why {
                Ok(()) => "installed now".into(),
                Err(w) => {
                    console::warn(&format!(
                        "Koaxia TTS cannot open its window without the Microsoft Edge WebView2 Runtime ({w}). The voice in WoW works without it. Install it from {WEBVIEW2_BOOTSTRAPPER}, then open Koaxia TTS from the Start menu."
                    ));
                    "MISSING".into()
                }
            }
        };
        console::line(&format!("WebView2 Runtime: {webview2}"));
    }

    // ---- 6. Prove it: what WoW needs, checked where WoW looks ------------------------------------------
    console::step(6, 7, "VERIFYING WOW SAPI REGISTRATION, SIGNATURE & LAUNCHING THE APP");
    let sid = steps::user_sid(user);
    let wine_key = sid.as_ref().map(|s| format!(r"{s}\Software\Wine"));
    if !native
        && let Some(wk) = &wine_key
        && wine_key_exists(wk)
    {
        backup_and_remove_wine_key(wk);
    }
    let mut facts = crate::win::checks::facts();
    facts.wine_key = wine_key.as_ref().is_some_and(|wk| wine_key_exists(wk));
    let mut checks = crate::checks::evaluate(&facts);
    // Windows SAPI itself is available with this key present. Only the
    // game's list is affected. Defer that one check and fix until the
    // signed native voice has spoken and all required writes succeeded.
    let pending_wine = sid.as_deref().filter(|_| native && facts.wine_key);
    if pending_wine.is_some() {
        checks.retain(|c| c.label != crate::checks::WINE);
        console::line("Checking WoW's voice list setting after the Windows voice test.");
    }
    for c in &checks {
        let (tone, label) = match c.level {
            crate::checks::Level::Ok => (Tone::Green, "OK      "),
            crate::checks::Level::Problem => (Tone::Red, "PROBLEM "),
        };
        console::say(tone, &format!("  {label} {}: {}", c.label, c.detail));
        if !c.passed() && !c.fix.is_empty() {
            console::say(Tone::Yellow, &format!("           -> {}", c.fix));
        }
    }
    if let Some(first) = checks.iter().find(|c| c.level == crate::checks::Level::Problem) {
        return Err(format!(
            "The voice is installed but WoW could not use it: {}: {}. Do this: {}. If it stops here again, double-click 'Kafka Doctor' on the desktop: it says what to do next.",
            first.label, first.detail, first.fix
        )
        .into());
    }
    if !no_task && let Some(exe) = &app_exe {
        e(steps::register_tray_task(user, exe))?;
    }
    let _ = sys::delete_value(sys::HKLM, SETTINGS_KEY, steps::START_VALUE); // (the task, or that there is none, says it now)
    // Verify a native upgrade before opening the app or giving up the
    // previous files. A fallback or an uncounted SAPI call proves nothing.
    let mut tested = None;
    if native {
        console::step(7, 7, "TESTING THE WINDOWS VOICE WITH THE INSTALLED MODEL");
        let result = voice_test(
            user,
            app_exe.as_deref(),
            &o.voice_name,
            player_name,
            o.port,
            Some(o.unattended),
        );
        match result {
            VoiceTest::Real(_) => tested = Some(result),
            VoiceTest::NotReady(why) | VoiceTest::Not(why) | VoiceTest::Failed(why) => {
                return Err(format!("The new voice did not pass its Windows test. {why}").into());
            }
        }
    }
    // The final version is the last required file write.
    let _ = sys::flush_disk(&dir);
    if native {
        e(sys::write_file(&dir.join(native::STAMP), plan.version_text.as_bytes()))?;
        if let Some(sid) = pending_wine
            && wine_key.as_ref().is_some_and(|wk| wine_key_exists(wk))
        {
            // The last fallible step. Never delete an unrelated registry
            // tree or overwrite an earlier recovery file during an update.
            let kept = sys::set_aside_wine(sid).map_err(|why| {
                format!(r"WoW cannot list Windows voices with HKEY_CURRENT_USER\Software\Wine present. Could not preserve that key under a new name ({why}).")
            })?;
            console::say(
                Tone::Yellow,
                &format!(
                    r"WoW can now list voices. Your Wine settings are kept in HKEY_CURRENT_USER\Software\{kept}. Rename that key to Wine to restore them."
                ),
            );
        }
    } else {
        e(sys::copy_file(
            &kit.join("kit-version.txt"),
            &dir.join("kit-version.txt"),
        ))?;
    }
    // Do not retarget an earlier installation's shortcuts or change player
    // preferences before the native voice and version have been committed.
    let _ = crate::win::settings::set_player_name(player_name);
    // Desktop icons for everyone, and the Start menu
    let ico = dir.join(r"assets\kafka_app.ico");
    let ico_s = ico.display().to_string();
    if let Ok(desktop) = sys::known_folder(&FOLDERID_PublicDesktop) {
        for (name, desc) in DESKTOP_ICONS {
            let (program, arguments) = match (native, name) {
                (true, "Test Kafka Voice") => (dir.join(APP_EXE), "--test-voice"),
                (true, "Kafka Doctor") => (dir.join(APP_EXE), "--doctor"),
                _ => (dir.join(format!("{name}.cmd")), ""),
            };
            let target = program.display().to_string();
            let r = com::save_shortcut(
                &Path::new(&desktop).join(format!("{name}.lnk")),
                &com::Shortcut {
                    target: &target,
                    arguments,
                    working_dir: install_dir,
                    description: desc,
                    icon: ico.is_file().then_some((ico_s.as_str(), 0)),
                    ..Default::default()
                },
            );
            if let Err(err) = r {
                console::warn(&format!(
                    "could not put '{name}' on the desktop ({err}): it is in {install_dir}"
                ));
            }
        }
    }
    match steps::start_menu_dir() {
        Ok(d) => {
            let _ = std::fs::create_dir_all(&d);
            if let Some(exe) = &app_exe
                && let Err(err) = steps::new_app_shortcut(&dir, exe)
            {
                console::warn(&format!("could not add 'Koaxia TTS' to the Start menu: {err}"));
            }
            let guide = dir.join("tutorial.html");
            if guide.is_file() {
                let g = guide.display().to_string();
                let _ = com::save_shortcut(
                    &d.join(GUIDE_SHORTCUT),
                    &com::Shortcut {
                        target: &g,
                        working_dir: install_dir,
                        description: "How to use Koaxia TTS with Spoken Players - Chat TTS and how the Rust SAPI bridge works",
                        icon: ico.is_file().then_some((ico_s.as_str(), 0)),
                        ..Default::default()
                    },
                );
            }
            steps::update_desktop_shortcuts(user, &dir);
        }
        Err(err) => {
            console::warn(&format!("could not add 'Koaxia TTS' to the Start menu: {err}"));
        }
    }
    // Nothing below needs the kit again, and this window may be closed during the voice test
    fetch::forget();
    course.app_closed = None;
    let mut tray_state = "it does not start with Windows".to_string();
    if app_exe.is_none() {
        tray_state = "not in this kit".into();
    } else if !no_task {
        let _ = com::run_task(TRAY_TASK);
        let until = Instant::now() + Duration::from_secs(30);
        while procs::app_processes().is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_secs(1));
        }
        std::thread::sleep(Duration::from_secs(3));
        tray_state = if procs::app_processes().is_empty() {
            console::warn(
                "Koaxia TTS did not start in the tray (the voice works without it). app.log in %LOCALAPPDATA%\\KafkaTTS says:",
            );
            course.look_at(Note::AppNotStarted);
            for line in steps::app_log_end(user, 8) {
                console::line(&format!("  {line}"));
            }
            "did not start".into()
        } else {
            "running in the tray (bottom right of the taskbar; click ^ if it is hidden)".into()
        };
        console::line(&format!("Koaxia TTS: {tray_state}"));
    }

    // ---- 7. Prove it: start the server, wait, and speak through the real voice ---------------------------
    if !native && !o.no_voice_test {
        console::step(7, 7, "LIVE VOICE TEST // WARMING MODEL & SPEAKING PERSONAL STATUS LINE");
        console::say(
            Tone::Cyan,
            "  The server loads Kafka's model (1 to 8 minutes the first time), then she speaks (turn your speakers up).",
        );
        tested = Some(voice_test(
            user,
            app_exe.as_deref(),
            &o.voice_name,
            player_name,
            o.port,
            None,
        ));
    }

    console::boxed(
        "KOAXIA TTS // INSTALLATION COMPLETE",
        &[
            format!("Project    : {} by {}", crate::PRODUCT_NAME, crate::AUTHOR),
            format!("Voice      : {} (64-bit SAPI 5, signed & trusted Valid)", o.voice_name),
            format!("App        : Koaxia TTS, {tray_state} (WebView2 Runtime {webview2})"),
            format!("WoW Setup  : Close & restart WoW, type /sp, pick '{}'", o.voice_name),
            r"Logs       : %LOCALAPPDATA%\KafkaTTS (server.log, qwen.log, bridge.log, app.log)".into(),
            format!("Lexicon    : {} (live reload on next line)", lexicon.display()),
        ],
        Tone::Green,
    );
    if restart_needed {
        course.notes.push(Note::Restart); // (`look`: the console has never waited for it)
        console::say(
            Tone::Yellow,
            "  Restart the PC once to finish installing the Visual C++ runtime.",
        );
    }
    note(
        true,
        &format!(
            "Checked: the voice engine is signed (Valid) and trusted, '{}' is registered where WoW looks, and Windows lists it.",
            o.voice_name
        ),
    );
    if !native && let Some(engines) = steps::engines_note(&dir) {
        console::line(&format!("Your voice engines: {engines}"));
    }
    if let Some(left) = steps::earlier_note() {
        note(false, &format!("Earlier folder: {left}"));
        course.look_at(Note::FilesKept);
    }
    if let Some((aside, now)) = steps::aside_note(&dir) {
        note(false, &format!("Set aside: {aside}"));
        if now {
            course.look_at(Note::FilesKept); // (one from an earlier install has been read)
        }
    }
    if let Some(lost) = steps::lost_voice_note(&token_key) {
        note(false, &format!("Backup voice: {lost}"));
    }
    match tested {
        Some(VoiceTest::NotReady(_)) => course.look_at(Note::NotReady),
        Some(VoiceTest::Not(_) | VoiceTest::Failed(_)) => course.look_at(Note::NotHeard),
        Some(VoiceTest::Real(_)) | None => {}
    }
    match tested {
        Some(VoiceTest::Real(how)) => note(
            true,
            &format!("Test: KAFKA spoke the test line through the real Windows voice ({how}). Everything works."),
        ),
        Some(VoiceTest::NotReady(why) | VoiceTest::Not(why)) => note(false, &format!("Test: {why}")),
        Some(VoiceTest::Failed(why)) => console::say(
            Tone::Red,
            &format!("  Test: Kafka did not speak the test line ({why}). Run 'Kafka Doctor' from the desktop."),
        ),
        None => {}
    }
    console::line(&format!(
        "In WoW: start the game AFTER this install (it reads the voice list when it starts), type /sp and pick '{}'.",
        o.voice_name
    ));
    if course.app_was_open {
        open_again(o, no_task, std::slice::from_ref(&dir));
    }
    Ok(EXIT_OK)
}

/// `Test-KitManifest`: what is missing or cut short.
pub fn kit_manifest_missing(kit: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(kit.join("kit-manifest.txt")) else {
        return vec!["kit-manifest.txt".into()];
    };
    rules::manifest_entries(&text)
        .into_iter()
        .filter_map(|(size, path)| {
            let p = kit.join(path.replace('/', "\\"));
            match std::fs::metadata(&p) {
                Err(_) => Some(format!("{path} is missing")),
                Ok(m) if m.len() != size => Some(format!("{path} is cut short")),
                Ok(_) => None,
            }
        })
        .collect()
}

/// The install folder's checks (install.ps1's `$checkInstallDir`), for a `fast` update or the full kit.
fn check_install_dir(install_dir: &str, kit: &str, earlier: &[String], fast: bool, native_gb: Option<u64>) -> R<()> {
    if let Some(problem) = steps::install_folder_problem(install_dir) {
        return Err(format!("The install folder {install_dir} {problem}"));
    }
    if let Some(parent) = sys::open_parent(install_dir) {
        let better = if steps::in_program_files(install_dir) {
            "someone changed its owner or its permissions"
        } else {
            "Program Files is a safer place (uninstall, then install again, to move there)"
        };
        console::warn(&format!(
            "any program you run could rename {parent}, and so change what WoW loads from {install_dir}: {better}"
        ));
    }
    // It is held where it is while the installer works in it (steps::protect_install_folder): tried now, on the folder or on
    // the one it will be made in, while nothing has changed yet. Some disks do not know how
    let there = std::iter::once(install_dir.to_string())
        .chain(folder::ancestors(install_dir))
        .find(|d| Path::new(d).is_dir());
    if let Some(there) = there {
        sys::pin_dir(Path::new(&there)).map_err(|why| {
            format!("the install folder {install_dir} cannot be held in place while the installer works in it ({why}): uninstall, then install again, to move to Program Files")
        })?;
    }
    if folder::is_within(kit, install_dir) || folder::is_within(install_dir, kit) {
        return Err(format!(
            "The kit was unzipped into {install_dir}. Unzip it somewhere else (Downloads is fine) and run the install from there."
        ));
    }
    let root = folder::path_root(install_dir);
    let (comes_free, need_gb) = match native_gb {
        Some(gb) => (0, gb),
        None => {
            let room = steps::room_for(install_dir, earlier, fast);
            (room.comes_free, room.needs_gb)
        }
    };
    let free = crate::win::hardware::disk_free(Path::new(&root))
        .map_err(|why| format!("{root} cannot be read ({why}): is the disk there?"))?;
    let free_gb = (free + comes_free) >> 30;
    if free_gb < need_gb {
        return Err(format!(
            "Kafka needs about {need_gb} GB free on {root} and there is {free_gb} GB. Empty the Recycle Bin and delete the downloaded zip (the unzipped folder is enough), then run the install again."
        ));
    }
    console::line(&format!("disk: {free_gb} GB free on {root}"));
    Ok(())
}

/// `Get-NvidiaGpus` and the card checks.
fn check_gpu() -> R<()> {
    let smi = [
        sys::system32("nvidia-smi.exe"),
        PathBuf::from(sys::program_files()).join(r"NVIDIA Corporation\NVSMI\nvidia-smi.exe"),
    ]
    .into_iter()
    .find(|p| p.is_file());
    let said = smi.map(|smi| {
        setup::capture(
            &smi,
            &[
                "--query-gpu=name,driver_version,memory.total",
                "--format=csv,noheader,nounits",
            ],
        )
        .1
    });
    let gpus: Vec<_> = said
        .iter()
        .flat_map(|s| s.lines())
        .filter_map(rules::parse_gpu_line)
        .collect();
    if gpus.is_empty() {
        // The cards Windows lists (install.ps1 asks Win32_VideoController; DXGI lists the same)
        let cards: Vec<String> = crate::win::sysstats::adapters()
            .unwrap_or_default()
            .into_iter()
            .map(|a| a.name)
            .collect();
        console::warn(&rules::no_gpu_line(&cards)?);
    }
    for (name, driver, mib) in gpus {
        let gb = (mib / 1024.0 * 10.0).round() / 10.0;
        console::line(&format!("GPU: {name}, driver {driver}, {gb} GB"));
        if mib > 0.0 && mib < 6000.0 {
            console::warn(&format!(
                "{name} has {gb} GB of memory: the voice needs about 5 GB next to WoW, so it may not fit"
            ));
        }
    }
    Ok(())
}

/// Where a voice model of Hugging Face's is, by its path in an install folder.
fn model_place(repo: &str) -> String {
    format!(r"models\{}", repo.replace('/', "--"))
}

/// Why the voice model in an install folder stops the install: it is the player's own and lacks something this voice needs, and
/// it is behind a link, so it cannot be set aside for the kit's.
fn own_model_in_the_way(dir: &Path, o: &InstallOptions) -> Option<String> {
    let repo = o.checkpoint.as_deref().unwrap_or(BASE_MODEL);
    let rel = model_place(repo);
    let model = ours::under(dir, &rel);
    let stops = rules::is_repo_id(repo)
        && checkpoint_problem(&model, &o.speaker).is_some()
        && !sys::no_link_on_way(&model)
        && ours::own_model(dir, &rel);
    stops.then(|| {
        format!(
            "the voice model in {} is no whole one for this voice. Move it away, then run the install again",
            model.display()
        )
    })
}

fn checkpoint_problem(folder: &Path, speaker: &str) -> Option<String> {
    let config = std::fs::read_to_string(folder.join("config.json")).ok();
    let weights = std::fs::read_dir(folder).is_ok_and(|d| {
        d.flatten().any(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("safetensors"))
        })
    });
    rules::checkpoint_problem(
        config.as_deref(),
        weights,
        folder.join(r"speech_tokenizer\config.json").is_file(),
        speaker,
    )
}

fn has_torch_wheel(wheels: &Path) -> bool {
    std::fs::read_dir(wheels).is_ok_and(|d| {
        d.flatten().any(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            n.starts_with("torch-") && n.ends_with(".whl")
        })
    })
}

fn remove_pycache(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() && sys::reparse_tag(&p) == 0 {
            if e.file_name() == "__pycache__" {
                let _ = sys::remove_tree(&p);
            } else {
                remove_pycache(&p);
            }
        }
    }
}

/// Whether a DLL is loaded by a program (it cannot be opened for writing with no sharing).
fn dll_in_use(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(path)
        .is_err()
}

/// `start-server.cmd` in the console's OEM code page (cmd reads it so).
fn write_oem(path: &Path, lines: &[String]) -> io::Result<()> {
    sys::write_file(path, &sys::in_code_page(&(lines.join("\r\n") + "\r\n"), sys::OEM))
}

fn webview2_installed() -> bool {
    crate::win::webview::runtime_version().is_some()
}

/// `Install-WebView2Runtime`: Microsoft's Evergreen bootstrapper, downloaded into an admin-only folder, checked
/// (signed by Microsoft, Valid), held against writes while it runs silently.
fn install_webview2() -> R<()> {
    console::line("Installing the Microsoft Edge WebView2 Runtime (the app window needs it)");
    let setup = e(setup::download_signed(
        WEBVIEW2_BOOTSTRAPPER,
        "MicrosoftEdgeWebview2Setup.exe",
        "Microsoft Corporation",
    ))?;
    let code = e(setup::run_held(&setup, &["/silent", "/install"]))?;
    if let Some(d) = setup.parent() {
        let _ = sys::remove_tree(d);
    }
    if webview2_installed() {
        Ok(())
    } else {
        Err(format!("its setup ended with code {code}"))
    }
}

fn wine_key_exists(path_under_users: &str) -> bool {
    sys::key_exists(windows::Win32::System::Registry::HKEY_USERS, path_under_users)
}

/// Blizzard's own fix (support article 354390): while `Software\Wine` exists, WoW shows no Windows voice. Kept as a
/// `.reg` file in `%ProgramData%\KafkaTTS` (admin-only), then removed.
fn backup_and_remove_wine_key(path_under_users: &str) {
    let dir = PathBuf::from(sys::program_data()).join("KafkaTTS");
    let backup = dir.join("wine-key-backup.reg");
    let mut exported = false;
    if sys::admin_data_folder(&dir) {
        let _ = std::fs::remove_file(&backup);
        if !backup.exists() && sys::no_link_on_way(&backup) {
            let (code, _) = setup::capture(
                &sys::system32("reg.exe"),
                &[
                    "export",
                    &format!(r"HKU\{path_under_users}"),
                    &backup.display().to_string(),
                    "/y",
                ],
            );
            exported = code == 0;
        }
    }
    if exported && sys::delete_tree(windows::Win32::System::Registry::HKEY_USERS, path_under_users).is_ok() {
        console::say(
            Tone::Yellow,
            &format!(
                "  removed HKEY_USERS\\{path_under_users} (WoW hides Windows voices while it exists; saved to {})",
                backup.display()
            ),
        );
    } else {
        console::warn(&format!(
            "could not save a copy of HKEY_USERS\\{path_under_users}, so it was left in place (the check below names it)"
        ));
    }
}

enum VoiceTest {
    /// Kafka spoke: how fast.
    Real(String),
    /// Her voice was not ready in time.
    NotReady(String),
    /// She did not, and it is no fault: why.
    Not(String),
    Failed(String),
}

/// test-voice.ps1 `-StartServer -WaitSeconds 600`: the server is started (its task, as the player), its health is
/// read until the voice is ready, then the test line is spoken through the real Windows voice by the app's speak
/// mode, run as the player through a short-lived task (never elevated: nothing of this writes into the player's
/// folders as administrator).
fn voice_test(user: &str, exe: Option<&Path>, voice: &str, player: &str, port: u16, native: Option<bool>) -> VoiceTest {
    let _ = com::run_task(SERVER_TASK);
    let client = crate::server_api::Client::new(port);
    let started = Instant::now();
    let mut told = started;
    let (how, before) = loop {
        let health = client.health();
        let word = |key: &str| health.as_ref()?.get(key)?.as_str().map(str::to_string);
        match word("state").as_deref() {
            Some("ready") => {
                let speed = health.as_ref().and_then(|h| h.get("speed")?.as_f64()).unwrap_or(0.0);
                if native.is_none() && speed > 0.0 && speed < 1.3 {
                    console::warn(&format!(
                        "the graphics card makes speech at only {speed:.2}x real time: lines may stutter or start late in game. Update the NVIDIA driver, and lower WoW's graphics settings."
                    ));
                }
                let backend = word("backend").unwrap_or_else(|| "?".into());
                break (format!("{backend}, {speed:.2}x real time"), health);
            }
            // It let its model go to free the memory: the test line wakes it
            Some("idle") => break ("resting, woken by the line".to_string(), health),
            Some("error") if health.as_ref().is_none_or(rules::gave_up) => {
                return VoiceTest::Failed(format!(
                    "the server says: {}",
                    word("error").unwrap_or_else(|| "error".into())
                ));
            }
            _ => {}
        }
        let waited = started.elapsed();
        if waited >= voice_test_wait() {
            return VoiceTest::NotReady(format!(
                "her real voice was not ready in time ({}); she speaks once the model has loaded.",
                rules::waiting_for(health.as_ref(), waited.as_secs())
            ));
        }
        if told.elapsed() >= Duration::from_secs(15) {
            told = Instant::now();
            console::line(&format!(
                "... {}",
                rules::waiting_for(health.as_ref(), waited.as_secs())
            ));
        }
        std::thread::sleep(Duration::from_secs(2));
    };
    let Some(exe) = exe else {
        return VoiceTest::Not(format!(
            "the TTS server is ready ({how}); this kit has no app to speak a line with."
        ));
    };
    if native.is_some() && !before.as_ref().is_some_and(crate::health::speaks_with_sovits) {
        return VoiceTest::Failed("The server did not load the installed SoVITS voice.".into());
    }
    let line = if player.is_empty() {
        "Hi there. Kafka is ready.".to_string()
    } else {
        format!("Hi {player}. Kafka is ready.")
    };
    let flag = if native == Some(true) {
        crate::speech::CHECK_VOICE_FLAG
    } else {
        crate::speech::SPEAK_FLAG
    };
    let args = format!(
        "{flag} --voice \"{}\" --text \"{}\"",
        voice.replace('"', ""),
        line.replace('"', "")
    );
    let spec = crate::install::rules::TaskSpec {
        description: "Koaxia TTS: the install's voice test (removed after it runs).".into(),
        user: user.into(),
        command: exe.display().to_string(),
        arguments: args,
        working_dir: exe.parent().map(|p| p.display().to_string()).unwrap_or_default(),
        at_logon: false,
        priority: 4,
        restart_on_failure: false,
    };
    if com::register_task(VOICE_TEST_TASK, &spec.xml(), user).is_err() || com::run_task(VOICE_TEST_TASK).is_err() {
        let _ = com::delete_task(VOICE_TEST_TASK);
        return VoiceTest::Failed("the test could not be started as you".into());
    }
    let until = Instant::now() + Duration::from_secs(90);
    let code = loop {
        std::thread::sleep(Duration::from_millis(500));
        let ended = com::task_ended(VOICE_TEST_TASK);
        if ended.is_some() || Instant::now() >= until {
            break ended;
        }
    };
    let _ = com::delete_task(VOICE_TEST_TASK);
    // One answer can be missed: asked again for a moment
    let answer = || {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            let health = client.health();
            if health.is_some() || Instant::now() >= until {
                return health;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    };
    if let (Some(memory), Some(before)) = (native, before.as_ref()) {
        let after = answer();
        let exit = code.and_then(crate::speech::SpeakExit::from_code);
        let (result, message) = crate::tools::diagnostics::result(exit, before, after.as_ref());
        if result == 0 && after.as_ref().is_some_and(crate::health::speaks_with_sovits) {
            let method = if memory { "SAPI memory stream" } else { "SAPI playback" };
            return VoiceTest::Real(format!("{how}, {method}"));
        }
        // A PC with no playback device can still render through SAPI. Never
        // treat a backup response or another voice's successful call as proof.
        if !memory && result == 4 && code == Some(crate::speech::SpeakExit::Failed.code()) {
            console::warn("Windows could not play the test. Checking the audio through SAPI without the speakers.");
            return voice_test(user, Some(exe), voice, player, port, Some(true));
        }
        return VoiceTest::Failed(message.into());
    }
    match code {
        Some(0) => match rules::who_spoke(before.as_ref(), answer().as_ref()) {
            rules::Spoke::Kafka => VoiceTest::Real(how),
            rules::Spoke::Piper => VoiceTest::Not(
                "her Piper voice spoke the line, not her real one: say another in Koaxia TTS in a minute.".into(),
            ),
            rules::Spoke::NotTheServer => {
                VoiceTest::Failed("the TTS server never got the line: the backup voice spoke it, or nobody did".into())
            }
            rules::Spoke::Unknown => VoiceTest::Not(
                "the TTS server did not answer after the line, so who spoke it is not known: say one in Koaxia TTS."
                    .into(),
            ),
        },
        // Windows could not start it at all: its own reason
        Some(c) if (c as u32) >> 16 == 0x8007 => {
            VoiceTest::Failed(io::Error::from_raw_os_error(c & 0xFFFF).to_string())
        }
        Some(c) => VoiceTest::Failed(format!("the speak test ended with code {c}")),
        None => VoiceTest::Failed("the speak test did not finish within 90 s".into()),
    }
}

/// The app was open when this began: it opens again, and ends up in front. The installer's window does that when one
/// follows this install and the app is where the window looks for it: the window has the foreground and can give it to
/// the app, which this process, an administrator's, cannot (and a window that is to be read stays in front alone until
/// the player closes it). Else through Explorer, which is allowed in front where Windows lets this process say so. A
/// game in front keeps its place: the app is by the clock, where the tray task starts it; with no such task it stays
/// closed, and the line says so.
fn open_again(o: &InstallOptions, no_task: bool, dirs: &[PathBuf]) {
    if o.no_launch {
        return;
    }
    let by_window =
        o.window.as_deref().is_some_and(procs::window_follows) && crate::win::setup::installed_app().is_some();
    if by_window {
        console::line("Koaxia TTS was open when this began: the installer's window opens it again.");
        watched::reopen();
    } else if front::game_in_front() {
        if !procs::app_processes().is_empty() {
            console::line("Koaxia TTS was open when this began. World of Warcraft is in front: it is by the clock.");
        } else if !no_task && com::run_task(TRAY_TASK).is_ok() {
            console::line(
                "Koaxia TTS was open when this began. World of Warcraft is in front: it starts by the clock.",
            );
        } else {
            console::line(
                "Koaxia TTS was open when this began. World of Warcraft is in front, so it stays closed: open it from the \
                 Start menu when you are done.",
            );
        }
    } else {
        console::line("Opening Koaxia TTS again (it was open when this began).");
        let _ = front::let_others_forward();
        reopen_app(dirs);
    }
}

/// `Start-VoiceStudio`: through Explorer, so from an elevated installer it still opens as the signed-in user: the Start
/// menu entry, else the exe in the first of `dirs` that has one, by today's name or an earlier kit's (an install that
/// stopped before it moved).
fn reopen_app(dirs: &[PathBuf]) {
    let entry = steps::start_menu_dir().map(|d| d.join(APP_SHORTCUT)).ok();
    let exes = dirs.iter().flat_map(|d| {
        std::iter::once(APP_EXE)
            .chain(LEGACY_APP_EXES)
            .map(move |name| d.join(name))
    });
    let opened = match entry.into_iter().chain(exes).find(|p| p.is_file()) {
        Some(target) => com::open_as_user(&target.display().to_string()).map_err(|e| e.to_string()),
        None => Err("it was not found".into()),
    };
    if let Err(why) = opened {
        console::warn(&format!(
            "could not open Koaxia TTS again ({why}): open it from the Start menu"
        ));
    }
}

/// A test build may set the pins a kept venv must have (`KAFKA_APP_TEST_VENV_PINS=name=ver;...`), as
/// reinstall_checks.ps1 sets `$VenvPins`. The exe players get never reads it.
fn test_pins() -> Option<Vec<(String, String)>> {
    #[cfg(feature = "test-hooks")]
    {
        let v = std::env::var("KAFKA_APP_TEST_VENV_PINS").ok()?;
        return Some(rules::parse_pins(&v).into_iter().collect());
    }
    #[allow(unreachable_code)]
    None
}

/// How long the voice test waits for the voice. A test build may wait less: `KAFKA_APP_TEST_VOICE_WAIT=<seconds>`.
fn voice_test_wait() -> Duration {
    #[cfg(feature = "test-hooks")]
    if let Some(s) = std::env::var("KAFKA_APP_TEST_VOICE_WAIT")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return Duration::from_secs(s);
    }
    Duration::from_secs(600)
}

/// A test build may skip the graphics card check (CI's runners have no NVIDIA card): `KAFKA_APP_TEST_SKIP_GPU=1`.
fn skip_gpu_check() -> bool {
    #[cfg(feature = "test-hooks")]
    {
        return std::env::var_os("KAFKA_APP_TEST_SKIP_GPU").is_some_and(|v| v == "1");
    }
    #[allow(unreachable_code)]
    false
}

/// A test build may skip the PyTorch probe (CI's venv has no PyTorch): `KAFKA_APP_TEST_SKIP_TORCH=1`.
fn skip_torch_probe() -> bool {
    #[cfg(feature = "test-hooks")]
    {
        return std::env::var_os("KAFKA_APP_TEST_SKIP_TORCH").is_some_and(|v| v == "1");
    }
    #[allow(unreachable_code)]
    false
}

// ---- Uninstall --------------------------------------------------------------------------------------

/// `--uninstall` (uninstall.ps1): the app, both tasks, the old tray and the server stopped; the shortcuts and
/// Start menu folders gone; the voice removed (the voicepack's put back); the certificate and the settings key
/// removed; the exe removed (even with `--keep-files`); and unless `--keep-files`, what the kit put in the install folder, and
/// with nothing else in it the folder too. What is the player's (edits to the lexicon, voice engines, clips and voice models of
/// their own) or another program's stays where it is, and is named. The same goes for earlier folders that an update had to
/// leave.
pub fn uninstall(o: &UninstallOptions) -> i32 {
    procs::may_end_any_program();
    console::open("Koaxia TTS by TJX - uninstalling");
    // Never while an installer puts in place what this takes away
    let r = InstallMutex::take().and_then(|_mutex| {
        console::start_log();
        uninstall_inner(o)
    });
    let code = match r {
        Ok(()) => {
            console::say(Tone::Green, "  Done.");
            EXIT_OK
        }
        Err(why) => {
            console::say(Tone::Red, &format!("  STOPPED: {why}"));
            EXIT_FAILED
        }
    };
    if !o.yes {
        console::pause("Press Enter to close this window");
    }
    code
}

fn uninstall_inner(o: &UninstallOptions) -> R<()> {
    if !is_admin() {
        return Err("Run this as administrator.".into());
    }
    let rs = |n: &str| crate::win::settings::read_string(sys::HKLM, SETTINGS_KEY, n).filter(|v| !v.trim().is_empty());
    let token_key = rs("TokenKey").unwrap_or_else(|| "SpokenPlayers_kafka".into());
    let user = rs("User").unwrap_or_else(steps::playing_user);
    // Where the kit is: the folder it registered (an install that stopped early registered none); and where an update may have
    // left something of an earlier one
    let usual = |name: &str| format!(r"{}\{name}", sys::program_files());
    let there = |d: &String| steps::kit_folder(Path::new(d));
    let main = steps::registered_dir().or_else(|| Some(usual(INSTALL_DIR_NAME)).filter(there));
    let mut dirs: Vec<String> = main.clone().into_iter().collect();
    let earlier = [usual(INSTALL_DIR_NAME), usual(LEGACY_INSTALL_DIR_NAME)];
    let moved_from = steps::moved_from(); // where an update left something
    for away in main.iter().chain(&moved_from) {
        if !sys::drive_there(&folder::path_root(away)) {
            let then = match o.keep_files {
                true => "",
                false => {
                    " Once the drive is back, copy what is yours out of that folder (voice models, clips, voice engines, \
                     lexicon edits), then delete it by hand."
                }
            };
            console::warn(&format!(
                "Koaxia TTS is in {away}, on a drive that is not there now.{then}"
            ));
        }
    }
    for d in earlier.into_iter().chain(moved_from.clone()).filter(there) {
        if !dirs.iter().any(|known| folder::same_dir(known, &d)) {
            dirs.push(d);
        }
    }
    // Nothing has been stopped, unregistered or deleted if the current
    // Beta needs repair. Unknown earlier folders are always left alone.
    let mut plans = Vec::with_capacity(dirs.len());
    for d in &dirs {
        let current = main.as_ref() == Some(d);
        let plan = match native_install::plan_removal(Path::new(d), current) {
            Ok(plan) => plan,
            Err(why) if current => return Err(why),
            Err(why) => {
                console::warn(&format!("Leaving {d}. {why}"));
                native_install::Removal::Leave
            }
        };
        plans.push(plan);
    }
    console::line("Stopping Koaxia TTS and the server");
    e(steps::stop_all())?;
    for dll in dirs.iter().map(|d| Path::new(d).join(BRIDGE)) {
        if dll.is_file() && dll_in_use(&dll) {
            return Err("kafka_sapi.dll is in use (WoW, or another program speaking with the voice, is still running?): close it and uninstall again. Nothing was removed.".into());
        }
    }
    steps::remove_kit_tasks("");
    procs::stop_server();
    steps::clear_quit_flag_and_tries(&user);
    steps::remove_kit_shortcuts(&user, None, false);
    console::line("Removing the voice");
    let token = format!(r"{VOICE_TOKENS}\{token_key}");
    let backup = format!(r"{BACKUP_TOKENS}\{token_key}");
    let owner = crate::win::settings::read_string(sys::HKLM, &token, "CLSID").filter(|c| !c.is_empty());
    let ours = owner.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(CLSID));
    if owner.is_some() && !ours {
        // The voicepack's setup has put its own voice back since: newer than the copy kept here
        console::line(&format!(
            "left {token_key} as it is: it is another voice engine's again"
        ));
    } else {
        if ours {
            let _ = sys::delete_tree(sys::HKLM, &token);
            console::line(&format!("removed {token_key}"));
        }
        if steps::voice_can_speak(&backup) {
            e(sys::copy_tree(sys::HKLM, &backup, &token))?;
            console::line(&format!("put back the previous voice under {token_key}"));
        }
    }
    let _ = sys::delete_tree(sys::HKLM, &format!(r"SOFTWARE\Classes\CLSID\{CLSID}"));
    sign::remove_certificates();
    console::line("removed the certificate the voice was signed with");
    let mut left = Vec::new();
    let mut failed = false;
    for (d, plan) in dirs.iter().zip(plans) {
        let whose = match main.as_ref() {
            Some(install) if install == d => Whose::ThisInstall,
            install => Whose::Earlier {
                left_by_an_update: moved_from.iter().any(|m| folder::same_dir(m, d)),
                install: install.map_or("", String::as_str),
            },
        };
        let done = match plan {
            native_install::Removal::Leave => continue,
            native_install::Removal::Alpha => remove_install(d, !o.keep_files, whose),
            native_install::Removal::Native { pin, owned } => {
                let done = native_install::uninstall(Path::new(d), pin, owned, !o.keep_files);
                failed |= !done;
                done
            }
        };
        if !done {
            left.push(d);
        }
    }
    fetch::remove_all();
    setup::clear_temp();
    let _ = sys::delete_tree(sys::HKLM, SETTINGS_KEY); // (last: closed before this, it can run again)
    // (the one-line installer's note of what is installed)
    if let Some(profile) = steps::profile_dir(&user) {
        let _ = sys::remove_user_file(&profile.join(r"AppData\Local\KafkaKit\installed.txt"));
    }
    // Where something of the kit's is left stays known, but for no whole kit: the next install takes this install's folder
    // again, and looks into an earlier one
    for d in left {
        if Path::new(d).join("kit-version.txt").is_file() {
            let _ = steps::mark_unfinished(Path::new(d), None);
        }
        let _ = match main.as_ref() == Some(d) {
            true => crate::win::settings::write_string(sys::HKLM, SETTINGS_KEY, "InstallDir", d),
            false => steps::set_moved_from(d, true),
        };
    }
    if failed {
        return Err(
            "Some Beta files could not be removed. Close programs using the voice and retry from the full kit.".into(),
        );
    }
    Ok(())
}

/// Which install folder an uninstall is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Whose<'a> {
    ThisInstall,
    /// One an earlier kit was in. `left_by_an_update`: HKLM `MovedFrom` has it. `install`: this install's folder, which may be
    /// in there.
    Earlier {
        left_by_an_update: bool,
        install: &'a str,
    },
}

/// Takes a kit out of its folder: the app, and with `all` the rest: the folder whole when nothing in it is the player's or
/// another program's, else only the kit's own things, and what stays is named. The folder is held where it is first and only
/// then looked at, so what goes is what was looked at, whoever may rename a folder above it, and no link in it is followed.
/// False when something of the kit's stays in it (a file in use). One that is not the kit's, or that cannot be held, is done
/// with too: no install could use it again.
fn remove_install(d: &str, all: bool, whose: Whose) -> bool {
    let dir = Path::new(d);
    if !dir.exists() {
        return true;
    }
    let held = sys::pin_dir(dir).map_err(|e| e.to_string()).and_then(|pin| {
        // A folder this has emptied in part before has no mark of the kit's left, but still its permissions
        let ours = steps::kit_folder(dir) || (whose == Whose::ThisInstall && steps::code_is_kept(d));
        if ours {
            Ok(pin)
        } else {
            Err("it does not look like the kit's any more".into())
        }
    });
    let pin = match held {
        Ok(pin) => pin,
        Err(why) => {
            steps::say_left(
                &format!("leaving {d}: {why}. Delete it by hand once you no longer need this in it:"),
                &ours::contents(dir, &sys::is_link),
            );
            return true;
        }
    };
    let me = std::env::current_exe().unwrap_or_default();
    for name in std::iter::once(APP_EXE).chain(LEGACY_APP_EXES) {
        let exe = dir.join(name);
        if !exe.is_file() {
            continue;
        }
        let gone = if folder::same_dir(&me.display().to_string(), &exe.display().to_string()) {
            set_aside(&exe)
        } else {
            std::fs::remove_file(&exe).is_ok()
        };
        if gone {
            console::line(&format!("removed {name}"));
        } else {
            console::warn(&format!(
                "{name} is in use: quit Koaxia TTS from its tray icon and delete {} by hand",
                exe.display()
            ));
        }
    }
    // (what only the app uses)
    for name in RUNTIME_DLLS.into_iter().chain([RUNTIME_LICENSES]) {
        let part = dir.join(name);
        if !part.is_file() || !ours::kits_file(dir, name) {
            continue;
        }
        match std::fs::remove_file(&part) {
            Ok(()) => console::line(&format!("removed {name}")),
            Err(_) => console::warn(&format!("{name} is in use: delete {} by hand", part.display())),
        }
    }
    if !all {
        return true;
    }
    let (keep, but, may_be) = match whose {
        Whose::ThisInstall => (None, "", "is, or may be, yours or another program's"),
        // (a voice model in one that an update left may be the reason why: it stays, by the kit's name too)
        Whose::Earlier {
            left_by_an_update,
            install,
        } => {
            let models = std::fs::read_dir(dir.join("models")).is_ok_and(|mut inside| inside.next().is_some());
            (
                (left_by_an_update && models).then_some("models"),
                install,
                "may be yours",
            )
        }
    };
    if keep.is_none() {
        steps::say_model_is_read(dir);
    }
    let theirs = steps::theirs(dir); // (while the environment, and HKLM, still say so)
    let whole = keep.is_none()
        && !theirs.venv
        && ours::players_things(dir, &sys::is_link).is_empty()
        && !folder::is_drive_root(d);
    if !whole {
        console::line(&format!("Removing Koaxia TTS from {d}"));
        let all = steps::remove_kit_parts(dir, keep, theirs, Some(pin), sys::InUse::KeepsItself);
        let stays = steps::what_stays(dir, keep, theirs, but);
        if !stays.is_empty() {
            steps::say_left(
                &format!("{d} stays, because this in it {may_be}. Delete what you no longer need by hand:"),
                &stays,
            );
        }
        return all;
    }
    console::line(&format!("Removing {d}"));
    match sys::remove_pinned(dir, pin, &ours::LAST, sys::InUse::KeepsItself) {
        Ok(()) => true,
        Err(why) => {
            console::warn(&format!("{why}. Close what uses it, then delete {d} by hand"));
            false
        }
    }
}

/// Takes this program's own exe out of its folder, so that the folder can go: a running exe cannot be deleted, but it can be
/// renamed on its disk. It goes to the installer's own data folder, or from another disk beside the folder it was in, under
/// a name nothing else has, and Windows deletes that at its next start. By its own name, a kit installed before that start
/// would lose its new exe with it.
pub fn set_aside(exe: &Path) -> bool {
    use windows::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let name = format!("{}{}-{stamp}.exe", ours::REMOVED, std::process::id());
    let ours = Some(setup::kit_data())
        .filter(|d| sys::admin_data_folder(d))
        .map(|d| d.join(&name));
    let folder = exe.parent();
    let beside = folder
        .and_then(Path::parent)
        .map(|d| d.join(format!("{INSTALL_DIR_NAME} {name}")));
    let there = folder.map(|d| d.join(&name));
    for aside in [ours, beside, there].into_iter().flatten() {
        if std::fs::rename(exe, &aside).is_ok() {
            // SAFETY: the string outlives the call.
            unsafe {
                let _ = MoveFileExW(&HSTRING::from(aside.as_os_str()), None, MOVEFILE_DELAY_UNTIL_REBOOT);
            }
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::install::sys::tests::junction;

    /// A voice model of the player's that lacks something and is behind a link is asked for before anything changes. One that can
    /// be set aside stops nothing, nor does a whole one, nor what is left of the kit's.
    #[test]
    fn only_a_model_that_can_go_nowhere_stops_the_install() {
        let root = sys::long_path(&std::env::temp_dir()).join(format!("kafka-own-model-{}", std::process::id()));
        let _ = sys::remove_tree(&root);
        let (plain, linked, far) = (root.join("plain"), root.join("linked"), root.join("far"));
        let write = |models: &Path, file: &str, text: &str| {
            let to = models.join("Qwen--Qwen3-TTS-12Hz-1.7B-Base").join(file);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(to, text).unwrap();
        };
        let whole = r#"{"tts_model_type":"base"}"#;
        for models in [&plain.join("models"), &far] {
            write(models, "model.safetensors", "mine");
            write(models, "config.json", whole);
        }
        std::fs::create_dir_all(&linked).unwrap();
        if junction(&linked.join("models"), &far) {
            let o = InstallOptions::default();
            let why = own_model_in_the_way(&linked, &o).expect("it has no speech_tokenizer");
            assert!(why.contains(&linked.display().to_string()), "{why}");
            assert_eq!(own_model_in_the_way(&plain, &o), None);
            write(&far, r"speech_tokenizer\config.json", "{}");
            assert_eq!(own_model_in_the_way(&linked, &o), None);
            write(&far, "config.json", "");
            assert!(own_model_in_the_way(&linked, &o).is_some());
            write(&far, "model.safetensors", "the kit's");
            assert_eq!(own_model_in_the_way(&linked, &o), None);
        }
        sys::remove_tree(&root).unwrap();
    }
}

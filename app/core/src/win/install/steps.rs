//! The clean reinstall and the install's file and registry steps, one function per PowerShell function they
//! port (`docs/R3_INSTALLER.md` lists them): `Remove-EarlierKits` with the Koaxia rename's move of an earlier
//! kit's folder, `Remove-KitCode`, `Remove-KitShortcuts`, `Remove-KitTasks`, `Remove-KitVoiceRegistration`,
//! `Protect-InstallFolder`, `Install-AppExe`, `New-AppShortcut`, `Register-ServerTask`,
//! `Register-StudioTrayTask`, `Clear-AppQuitFlag`, `Clear-LoadTries`.

use std::io;
use std::path::{Path, PathBuf};

use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_Programs, FOLDERID_PublicDesktop,
};

use super::console::{self, Tone};
use super::{com, procs, python, sys};
use crate::install::folder::{self, FolderFacts, Move, MoveFacts};
use crate::install::names::*;
use crate::install::rules::{self, TaskSpec};

// ---- Who plays ---------------------------------------------------------------------------------------

/// `Get-PlayingUser`: the user at the console (who plays), even when this runs elevated as another account.
pub fn playing_user() -> String {
    use windows::Win32::System::RemoteDesktop::{
        WTS_CURRENT_SERVER_HANDLE, WTSDomainName, WTSFreeMemory, WTSGetActiveConsoleSessionId,
        WTSQuerySessionInformationW, WTSUserName,
    };
    let query = |session: u32, class| -> Option<String> {
        let mut buf = windows::core::PWSTR::null();
        let mut len = 0u32;
        // SAFETY: the buffer is allocated by the call and freed with WTSFreeMemory.
        unsafe {
            WTSQuerySessionInformationW(Some(WTS_CURRENT_SERVER_HANDLE), session, class, &mut buf, &mut len).ok()?;
            let s = buf.to_string().ok();
            WTSFreeMemory(buf.0.cast());
            s.filter(|s| !s.is_empty())
        }
    };
    // SAFETY: a plain query.
    let session = unsafe { WTSGetActiveConsoleSessionId() };
    if session != u32::MAX
        && let (Some(user), Some(domain)) = (query(session, WTSUserName), query(session, WTSDomainName))
    {
        return format!(r"{domain}\{user}");
    }
    let domain = std::env::var("USERDOMAIN").unwrap_or_default();
    let user = std::env::var("USERNAME").unwrap_or_default();
    format!(r"{domain}\{user}")
}

/// A user's SID as text (`DOMAIN\name`), or `None`.
pub fn user_sid(user: &str) -> Option<String> {
    use windows::Win32::Security::{LookupAccountNameW, PSID, SID_NAME_USE};
    let name = windows::core::HSTRING::from(user);
    let mut sid_len = 0u32;
    let mut dom_len = 0u32;
    let mut kind = SID_NAME_USE::default();
    // SAFETY: the buffers are sized by the first call.
    unsafe {
        let _ = LookupAccountNameW(None, &name, None, &mut sid_len, None, &mut dom_len, &mut kind);
        if sid_len == 0 {
            return None;
        }
        let mut sid = vec![0u8; sid_len as usize];
        let mut dom = vec![0u16; dom_len as usize];
        LookupAccountNameW(
            None,
            &name,
            Some(PSID(sid.as_mut_ptr().cast())),
            &mut sid_len,
            Some(windows::core::PWSTR(dom.as_mut_ptr())),
            &mut dom_len,
            &mut kind,
        )
        .ok()?;
        let mut s = windows::core::PWSTR::null();
        windows::Win32::Security::Authorization::ConvertSidToStringSidW(PSID(sid.as_mut_ptr().cast()), &mut s).ok()?;
        let out = s.to_string().ok();
        let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(s.0.cast())));
        out
    }
}

/// `Get-UserProfileDir`: a user's profile folder, from the PC's profile list.
pub fn profile_dir(user: &str) -> Option<PathBuf> {
    let sid = user_sid(user)?;
    let raw = crate::win::settings::read_string(
        sys::HKLM,
        &format!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\{sid}"),
        "ProfileImagePath",
    )?;
    let drive = folder::path_root(&sys::windows_dir());
    Some(PathBuf::from(
        raw.replace("%SystemDrive%", drive.trim_end_matches('\\')),
    ))
}

/// The server's state folders the installer may clean: this account's and the player's `%LOCALAPPDATA%\KafkaTTS`.
fn data_dirs(user: &str) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(mine) = sys::known_folder(&FOLDERID_LocalAppData) {
        v.push(PathBuf::from(mine).join("KafkaTTS"));
    }
    if let Some(p) = profile_dir(user) {
        let theirs = p.join(r"AppData\Local\KafkaTTS");
        if !v
            .iter()
            .any(|d| folder::same_dir(&d.display().to_string(), &theirs.display().to_string()))
        {
            v.push(theirs);
        }
    }
    v
}

/// `Clear-AppQuitFlag` and `Clear-LoadTries`: the quit flag and the restarts record, deleted only where no link
/// is on the way (the player can write that folder).
pub fn clear_quit_flag_and_tries(user: &str) {
    for d in data_dirs(user) {
        sys::remove_user_file(&d.join(crate::paths::QUIT_FLAG));
        sys::remove_user_file(&d.join(crate::paths::RESTARTS_FILE));
    }
}

// ---- Shortcuts -------------------------------------------------------------------------------------

/// `Get-KitShortcutFolders`: the Start menu and desktop folders a kit's shortcuts can be in (the PC's, this
/// account's and the player's), each also with the kit's Start menu folder, new and old names.
pub fn shortcut_folders(user: &str) -> Vec<PathBuf> {
    let mut base: Vec<PathBuf> = [
        FOLDERID_CommonPrograms,
        FOLDERID_PublicDesktop,
        FOLDERID_Programs,
        FOLDERID_Desktop,
    ]
    .iter()
    .filter_map(|id| sys::known_folder(id).ok().map(PathBuf::from))
    .collect();
    if let Some(p) = profile_dir(user) {
        base.push(p.join("Desktop"));
        base.push(p.join(r"AppData\Roaming\Microsoft\Windows\Start Menu\Programs"));
    }
    let mut all: Vec<PathBuf> = Vec::new();
    for b in base {
        all.push(b.clone());
        all.push(b.join(START_MENU_FOLDER));
        for l in LEGACY_START_MENU_FOLDERS {
            all.push(b.join(l));
        }
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for f in all {
        if !out
            .iter()
            .any(|o| folder::same_dir(&o.display().to_string(), &f.display().to_string()))
        {
            out.push(f);
        }
    }
    out
}

/// `Remove-KitShortcuts`: every shortcut any kit made, by name, then the kit's Start menu folders (new and old)
/// when nothing else is in them. Returns how many went.
pub fn remove_kit_shortcuts(user: &str) -> usize {
    let mut removed = 0;
    for f in shortcut_folders(user) {
        for name in KIT_SHORTCUTS {
            let lnk = f.join(name);
            if lnk.is_file() && sys::no_link_on_way(&lnk) && std::fs::remove_file(&lnk).is_ok() {
                removed += 1;
            }
        }
        let leaf = f
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let kit_folder = leaf.eq_ignore_ascii_case(START_MENU_FOLDER)
            || LEGACY_START_MENU_FOLDERS.iter().any(|l| l.eq_ignore_ascii_case(&leaf));
        if kit_folder
            && f.is_dir()
            && sys::no_link_on_way(&f)
            && std::fs::read_dir(&f).is_ok_and(|mut d| d.next().is_none())
        {
            let _ = std::fs::remove_dir(&f);
        }
    }
    removed
}

/// The Start menu folder for everyone (`Start menu > Koaxia TTS`).
pub fn start_menu_dir() -> io::Result<PathBuf> {
    Ok(PathBuf::from(sys::known_folder(&FOLDERID_CommonPrograms)?).join(START_MENU_FOLDER))
}

/// `New-AppShortcut`: `Start menu > Koaxia TTS > Koaxia TTS`, the exe with the app's AppUserModelID. Its path.
pub fn new_app_shortcut(install_dir: &Path, exe: &Path) -> io::Result<PathBuf> {
    let dir = start_menu_dir()?;
    std::fs::create_dir_all(&dir)?;
    let lnk = dir.join(APP_SHORTCUT);
    let exe_s = exe.display().to_string();
    com::save_shortcut(
        &lnk,
        &com::Shortcut {
            target: &exe_s,
            arguments: "",
            working_dir: &install_dir.display().to_string(),
            description: "Koaxia TTS: test lines live, WoW setup, voice health and models; lives in the tray",
            icon: Some((&exe_s, 0)),
            app_id: Some(APP_USER_MODEL_ID),
        },
    )?;
    Ok(lnk)
}

// ---- Tasks ---------------------------------------------------------------------------------------

/// `Remove-KitTasks`: the kit's two tasks by name, whatever their triggers and actions: stopped, then removed.
/// Returns the folders their actions ran from.
pub fn remove_kit_tasks(note: &str) -> Vec<String> {
    let mut from = Vec::new();
    for name in [SERVER_TASK, TRAY_TASK] {
        let Some(xml) = com::task_xml(name) else { continue };
        for d in com::xml_values(&xml, "WorkingDirectory") {
            let d = d.trim_matches('"').to_string();
            if !d.is_empty() && !from.iter().any(|f: &String| folder::same_dir(f, &d)) {
                from.push(d);
            }
        }
        com::stop_task(name);
        let _ = com::delete_task(name);
        console::line(&format!("removed the scheduled task '{name}'{note}"));
    }
    from
}

/// `Register-ServerTask`.
pub fn register_server_task(user: &str, pythonw: &str, args: &[String], dir: &str) -> io::Result<()> {
    com::register_task(SERVER_TASK, &TaskSpec::server(user, pythonw, args, dir).xml(), user)
}

/// `Register-StudioTrayTask`: the app at logon, hidden in the tray.
pub fn register_tray_task(user: &str, exe: &Path) -> io::Result<()> {
    com::register_task(TRAY_TASK, &TaskSpec::tray(user, &exe.display().to_string()).xml(), user)
}

// ---- The voice's registration ----------------------------------------------------------------------

/// `Remove-KitVoiceRegistration`: the bridge's COM class and every voice token that names it, in both registry
/// views; a voice this kit's token had taken over (the voicepack's Kafka) is put back meanwhile.
pub fn remove_kit_voice_registration() {
    for root in [VOICE_TOKENS, VOICE_TOKENS_32] {
        for key in sys::subkeys(sys::HKLM, root) {
            let path = format!(r"{root}\{key}");
            let clsid = crate::win::settings::read_string(sys::HKLM, &path, "CLSID").unwrap_or_default();
            if !clsid.eq_ignore_ascii_case(CLSID) {
                continue;
            }
            let _ = sys::delete_tree(sys::HKLM, &path);
            let backup = format!(r"{BACKUP_TOKENS}\{key}");
            if root == VOICE_TOKENS && sys::key_exists(sys::HKLM, &backup) {
                let _ = sys::copy_tree(sys::HKLM, &backup, &path);
            }
        }
    }
    for key in [
        format!(r"SOFTWARE\Classes\CLSID\{CLSID}"),
        format!(r"SOFTWARE\Classes\WOW6432Node\CLSID\{CLSID}"),
    ] {
        let _ = sys::delete_tree(sys::HKLM, &key);
    }
}

/// The DLL the bridge's COM class points at, when registered.
pub fn registered_dll() -> Option<String> {
    crate::win::settings::read_string(
        sys::HKLM,
        &format!(r"SOFTWARE\Classes\CLSID\{CLSID}\InprocServer32"),
        "",
    )
}

// ---- The install folder ------------------------------------------------------------------------------

fn kit_marks(dir: &Path) -> bool {
    [
        "kafka_sapi.dll",
        "kit-version.txt",
        r"server\kafka_server.py",
        r"install\install.ps1",
    ]
    .iter()
    .any(|m| dir.join(m).is_file())
}

/// The facts `Get-InstallFolderProblem` decides from.
pub fn folder_facts(full: &str) -> FolderFacts {
    let p = Path::new(full);
    let pf = sys::program_files();
    let x86 = sys::known_folder(&windows::Win32::UI::Shell::FOLDERID_ProgramFilesX86).unwrap_or_default();
    let in_pf = folder::is_within(full, &pf) || (!x86.is_empty() && folder::is_within(full, &x86));
    let exists = p.is_dir();
    let mut f = FolderFacts {
        link_on_way: !sys::no_link_on_way(p),
        in_program_files: in_pf,
        drive_format: sys::drive_format(full),
        is_file: p.is_file(),
        exists,
        ..Default::default()
    };
    if in_pf {
        return f;
    }
    f.open_parent = sys::open_parent(full);
    if exists {
        f.admin_owned = sys::admin_owned(p);
        f.kit_marks = kit_marks(p);
        f.has_entries = std::fs::read_dir(p).is_ok_and(|mut d| d.next().is_some());
        f.admin_only_acl = sys::admin_only_acl(p);
        if !f.admin_only_acl {
            f.links_inside = sys::links_inside(p, &["venv"]);
        }
    }
    f
}

/// `Get-InstallFolderProblem`.
pub fn install_folder_problem(full: &str) -> Option<String> {
    folder::install_folder_problem(full, &folder_facts(full))
}

/// What `Protect-InstallFolder` did: left Program Files as it is, made the folder, found it protected already,
/// or changed it (anyone could change what was in it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protected {
    ProgramFiles,
    Made,
    Already,
    Changed,
}

/// `Protect-InstallFolder`: a folder of the player's choosing outside Program Files gets Program Files' kind of
/// permissions. When it had to be changed, its `venv\` and `python\` go (anyone could have changed them; the
/// PowerShell kept `python\`, a deferred item of the 0.13.1 review) and links made since the check go as links.
pub fn protect_install_folder(full: &str) -> io::Result<Protected> {
    if let Some(problem) = install_folder_problem(full) {
        return Err(io::Error::other(format!("{full} {problem}")));
    }
    let p = Path::new(full);
    if folder::is_within(full, &sys::program_files()) {
        std::fs::create_dir_all(p)?;
        return Ok(Protected::ProgramFiles);
    }
    if !p.exists() {
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        sys::create_admin_only_dir(p)?;
        if !sys::admin_owned(p) || !sys::no_link_on_way(p) {
            return Err(io::Error::other(format!(
                "{full} was made by another account while the installer ran: choose a new folder"
            )));
        }
        if sys::admin_only_acl(p) {
            return Ok(Protected::Made);
        }
    }
    if sys::admin_only_acl(p) {
        return Ok(Protected::Already);
    }
    sys::set_admin_only(p)?;
    for d in ["venv", "python"] {
        let sub = p.join(d);
        if sub.exists() {
            sys::remove_tree(&sub)?;
        }
    }
    for link in sys::links_inside(p, &[]) {
        console::warn(&format!(
            "removing {link}: a link made while anyone could change the folder"
        ));
        let l = Path::new(&link);
        if std::fs::remove_dir(l).is_err() {
            let _ = std::fs::remove_file(l);
        }
    }
    // What is in it already: owned by administrators, then the folder's permissions (/L: a link is changed, not
    // followed)
    let icacls = sys::system32("icacls.exe");
    let _ = python::capture(&icacls, &[full, "/setowner", "*S-1-5-32-544", "/T", "/C", "/L", "/Q"]);
    if std::fs::read_dir(p).is_ok_and(|mut d| d.next().is_some()) {
        let _ = python::capture(&icacls, &[&format!(r"{full}\*"), "/reset", "/T", "/C", "/L", "/Q"]);
    }
    Ok(Protected::Changed)
}

/// `Remove-KitCode`: the code of earlier kits in the install folder, each only when it is the kit's: `install\`,
/// `server\` (all but the lexicon), a `venv\` that is not kept (`kept_venv`), `start-server.cmd`, and the app's
/// exe under its earlier names (no second copy after the rename). Never `models\`, `piper\`, `refs\`, `python\`.
pub fn remove_kit_code(install_dir: &str, pins: &[(&str, &str)]) -> io::Result<()> {
    let full = folder::trim_dir(install_dir);
    let p = Path::new(&full);
    if !p.is_dir() {
        return Ok(());
    }
    if folder::is_drive_root(&full) {
        return Err(io::Error::other(format!(
            r"{full} is a drive's root: install Kafka into a folder of its own (for example {full}\{INSTALL_DIR_NAME})"
        )));
    }
    let server = p.join("server");
    let kit_here = p.join("kafka_sapi.dll").is_file()
        || p.join("kit-version.txt").is_file()
        || (server.join("kafka_server.py").is_file() && sys::no_link_on_way(&server));
    for (dir, marks) in [
        ("install", &["install.ps1", "common.ps1"][..]),
        ("venv", &["pyvenv.cfg"][..]),
        ("server", &["kafka_server.py"][..]),
    ] {
        let path = p.join(dir);
        if !path.is_dir() {
            continue;
        }
        if !sys::no_link_on_way(&path) {
            console::warn(&format!("leaving {}: it is a link to another folder", path.display()));
            continue;
        }
        let mut marked = marks.iter().any(|m| path.join(m).is_file());
        if dir == "venv" && !(kit_here || path.join(".kafka-ok").is_file()) {
            marked = false;
        }
        if !marked {
            console::warn(&format!("leaving {}: it does not look like the kit's", path.display()));
            continue;
        }
        if dir == "venv" && python::kept_venv(&path, pins) {
            console::line("keeping the Python environment (complete; nothing runs from it now)");
            continue;
        }
        if dir == "server" {
            for child in std::fs::read_dir(&path)?.flatten() {
                let name = child.file_name().to_string_lossy().to_string();
                if name.eq_ignore_ascii_case("lexicon.txt") || name.eq_ignore_ascii_case("lexicon.default.txt") {
                    continue;
                }
                sys::remove_tree(&child.path())?;
            }
            console::line(&format!("removed {} (lexicon.txt kept)", path.display()));
        } else {
            sys::remove_tree(&path)?;
            console::line(&format!("removed {}", path.display()));
        }
    }
    let _ = std::fs::remove_file(p.join("start-server.cmd"));
    for old in LEGACY_APP_EXES {
        let exe = p.join(old);
        if exe.is_file() {
            std::fs::remove_file(&exe).map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!("cannot remove {} (still running?): {e}", exe.display()),
                )
            })?;
            console::line(&format!("removed the earlier app {old}"));
        }
    }
    Ok(())
}

/// The kept items present in a folder (relative names).
fn present_items(dir: &Path) -> Vec<String> {
    folder::kept_items()
        .into_iter()
        .filter(|i| dir.join(i).exists())
        .map(str::to_string)
        .collect()
}

/// The Koaxia rename's migration: an earlier kit's folder (`C:\Program Files\KafkaTTS`, or the folder it was
/// registered in) becomes the install folder, keeping the voice models, Piper, the reference clips, the kit's
/// Python and venv and the lexicon. Renamed whole when the new folder is not there yet; else each kept item the
/// new folder lacks moves and what is left of the old one goes. The venv's `pyvenv.cfg` and the voice's COM
/// class follow the move at once, so the venv is kept (no 3 GB rebuild) and WoW's voice works even if the install
/// stops later. Runs after every process and task of earlier kits is ended. Never throws for what it cannot move:
/// that stays, with a warning, and the install carries on.
pub fn move_earlier_folder(from: &str, to: &str) -> Move {
    let fp = Path::new(from);
    let tp = Path::new(to);
    let facts = MoveFacts {
        from_exists: fp.is_dir(),
        from_kit: kit_marks(fp),
        from_link_on_way: !sys::no_link_on_way(fp),
        to_exists: tp.exists(),
        from_items: present_items(fp),
        to_items: present_items(tp),
    };
    let plan = folder::plan_move(from, to, &facts);
    match &plan {
        Move::Nothing(why) => {
            if facts.from_exists {
                console::line(why);
            }
        }
        Move::Rename => match std::fs::rename(fp, tp) {
            Ok(()) => {
                console::line(&format!(
                    "moved {from} to {to} (the voice models, Python and lexicon come along)"
                ));
                after_move(from, to);
            }
            Err(e) => {
                console::warn(&format!(
                    "could not move {from} to {to} ({e}): moving what is kept, item by item"
                ));
                return move_items(from, to, &present_items(fp));
            }
        },
        Move::Items(items) => return move_items(from, to, items),
    }
    plan
}

fn move_items(from: &str, to: &str, items: &[String]) -> Move {
    let fp = Path::new(from);
    let tp = Path::new(to);
    let _ = std::fs::create_dir_all(tp.join("server"));
    let mut moved = Vec::new();
    for i in items {
        let (src, dst) = (fp.join(i), tp.join(i));
        if dst.exists() {
            continue;
        }
        match std::fs::rename(&src, &dst) {
            Ok(()) => moved.push(i.clone()),
            Err(e) => console::warn(&format!("could not move {} ({e}): it stays where it is", src.display())),
        }
    }
    if !moved.is_empty() {
        console::line(&format!("moved {} from {from} to {to}", moved.join(", ")));
        after_move(from, to);
    }
    // What is left of the old default folder is the earlier kit's code: it goes (never following a link in it). A
    // folder the player chose is only told about: it may hold their own files.
    let legacy_default = format!(r"{}\{LEGACY_INSTALL_DIR_NAME}", sys::program_files());
    if !folder::same_dir(from, &legacy_default) {
        console::warn(&format!(
            "the earlier kit's folder {from} stays (it may hold your own files): delete it by hand if you no longer need it"
        ));
    } else if kit_marks(fp) && sys::no_link_on_way(fp) {
        match sys::remove_tree(fp) {
            Ok(()) => console::line(&format!("removed the earlier kit's folder {from}")),
            Err(e) => console::warn(&format!(
                "could not remove {from} ({e}): delete it by hand once nothing uses it"
            )),
        }
    }
    Move::Items(moved)
}

/// The venv's `pyvenv.cfg` and the voice's COM class follow a moved folder.
fn after_move(from: &str, to: &str) {
    let cfg = Path::new(to).join(r"venv\pyvenv.cfg");
    if let Ok(text) = std::fs::read_to_string(&cfg)
        && let Some(new) = rules::rewrite_venv_cfg(&text, from, to)
    {
        match std::fs::write(&cfg, new) {
            Ok(()) => console::line("the Python environment now points at the new folder"),
            Err(e) => console::warn(&format!(
                "could not update {} ({e}): the environment is made again",
                cfg.display()
            )),
        }
    }
    if let Some(dll) = registered_dll()
        && folder::is_within(&dll, from)
    {
        let moved = format!("{}{}", folder::trim_dir(to), &dll[folder::trim_dir(from).len()..]);
        let key = format!(r"SOFTWARE\Classes\CLSID\{CLSID}\InprocServer32");
        if crate::win::settings::write_string(sys::HKLM, &key, "", &moved).is_ok() {
            console::line(&format!("the voice engine now loads from {moved}"));
        }
    }
}

/// `Remove-EarlierKits`: the clean reinstall's first half. The app (asked to close first), the tasks, the old
/// tray and the server are ended; an earlier kit's folder moves into `install_dir`; every kit shortcut, the quit
/// flag and the restarts record go; then the earlier kits' code in the install folder. Returns whether the app
/// was open (the installer opens it again at the end).
pub fn remove_earlier_kits(
    install_dir: &str,
    user: &str,
    earlier: &[String],
    pins: &[(&str, &str)],
) -> io::Result<bool> {
    let app_was_open = procs::stop_app();
    let task_dirs = remove_kit_tasks(" (it is made again below)");
    procs::stop_tray();
    procs::stop_server();
    let left = procs::leftovers();
    if !left.is_empty() {
        return Err(io::Error::other(format!(
            "an earlier Koaxia TTS is still running ({}) and could not be ended: restart the PC, then run the install again.",
            left.join(", ")
        )));
    }
    for from in earlier {
        move_earlier_folder(from, install_dir);
    }
    let shortcuts = remove_kit_shortcuts(user);
    if shortcuts > 0 {
        console::line(&format!("removed {shortcuts} shortcut(s) of earlier kits"));
    }
    clear_quit_flag_and_tries(user);
    remove_kit_code(install_dir, pins)?;
    for d in task_dirs {
        let top = folder::trim_dir(&d);
        let ours = folder::is_within(&top, install_dir) || earlier.iter().any(|e| folder::is_within(&top, e));
        if !top.is_empty() && !ours && Path::new(&top).exists() {
            console::warn(&format!(
                "an earlier kit ran from {top}: nothing runs it now, and its voice models stay there. Delete that folder by hand if you no longer need it."
            ));
        }
    }
    Ok(app_was_open)
}

/// `Install-AppExe`: the app from the kit's `app\` folder into the install folder; its path, or `None` for a kit
/// without it (the voice works; there is no window).
pub fn install_app_exe(kit: &Path, install_dir: &Path) -> io::Result<Option<PathBuf>> {
    let from = kit.join("app").join(APP_EXE);
    let to = install_dir.join(APP_EXE);
    if !from.is_file() {
        if to.is_file() {
            console::warn(&format!(
                "this kit has no app ({APP_EXE} in its app folder): keeping the installed one"
            ));
            return Ok(Some(to));
        }
        console::warn(&format!(
            "this kit has no app ({APP_EXE} in its app folder): the voice works, but there is no Koaxia TTS window or tray icon"
        ));
        return Ok(None);
    }
    // The exe running this install may be the kit's own: never copied onto itself
    if folder::same_dir(&from.display().to_string(), &to.display().to_string()) {
        return Ok(Some(to));
    }
    sys::copy_file(&from, &to).map_err(|e| {
        io::Error::new(e.kind(), format!("cannot replace {} (is Koaxia TTS still open? Quit it from its tray icon and run the install again): {e}", to.display()))
    })?;
    strip_zone(&to);
    Ok(Some(to))
}

/// Takes away the "downloaded from the internet" mark a copy keeps (Windows would ask before running it).
pub fn strip_zone(path: &Path) {
    let mut s = path.as_os_str().to_owned();
    s.push(":Zone.Identifier");
    let _ = std::fs::remove_file(PathBuf::from(s));
}

/// Speaks a line in the console's colours for the outcome of a step (Write-Host -ForegroundColor).
pub fn note(ok: bool, text: &str) {
    console::say(if ok { Tone::Green } else { Tone::Yellow }, &format!("  {text}"));
}

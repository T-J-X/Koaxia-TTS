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
use crate::install::folder::{self, FolderFacts};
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
        clear_user_files(&d);
    }
}

/// The two files in one of the server's state folders. One that stays is said: a quit flag left behind keeps the
/// voice from starting the server.
pub fn clear_user_files(data_dir: &Path) {
    for name in [crate::paths::QUIT_FLAG, crate::paths::RESTARTS_FILE] {
        let file = data_dir.join(name);
        if let Err(e) = sys::remove_user_file(&file) {
            console::warn(&format!("could not remove {}: {e}", file.display()));
        }
    }
}

/// The last lines of the player's `app.log`, for an app that did not start.
pub fn app_log_end(user: &str, lines: usize) -> Vec<String> {
    profile_dir(user)
        .map(|p| crate::paths::app_log(&p.join(r"AppData\Local\KafkaTTS")))
        .and_then(|log| sys::read_user_file(&log, 64 * 1024))
        .map(|raw| rules::last_lines(&String::from_utf8_lossy(&raw), lines))
        .unwrap_or_default()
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

/// `Remove-KitShortcuts`: every shortcut any kit made, by name, but `keep` (the app's new Start menu entry), then the
/// kit's Start menu folders (new and old) when nothing else is in them. Returns how many went.
pub fn remove_kit_shortcuts(user: &str, keep: Option<&Path>) -> usize {
    let keep = keep.map(|k| k.display().to_string());
    let mut removed = 0;
    for f in shortcut_folders(user) {
        for name in KIT_SHORTCUTS {
            let lnk = f.join(name);
            if keep
                .as_deref()
                .is_some_and(|k| folder::same_dir(k, &lnk.display().to_string()))
            {
                continue;
            }
            match sys::remove_user_file(&lnk) {
                Ok(true) => removed += 1,
                Ok(false) => {}
                Err(e) => console::warn(&format!("could not remove the old shortcut {}: {e}", lnk.display())),
            }
        }
        let leaf = f
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let kit_folder = leaf.eq_ignore_ascii_case(START_MENU_FOLDER)
            || LEGACY_START_MENU_FOLDERS.iter().any(|l| l.eq_ignore_ascii_case(&leaf));
        if kit_folder && std::fs::read_dir(&f).is_ok_and(|mut d| d.next().is_none()) {
            let _ = sys::remove_user_file(&f); // a folder goes only while it is empty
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
/// Returns the folders of this PC their actions ran from (any account can make a task by that name, with a folder on
/// another PC in it, where this administrator would then sign in).
pub fn remove_kit_tasks(note: &str) -> Vec<String> {
    let mut from = Vec::new();
    for name in [SERVER_TASK, TRAY_TASK, VOICE_TEST_TASK] {
        let Some(xml) = com::task_xml(name) else { continue };
        for d in com::xml_values(&xml, "WorkingDirectory") {
            let d = d.trim_matches('"').to_string();
            let on_this_pc = folder::path_root(&d).ends_with(r":\");
            if on_this_pc && !from.iter().any(|f: &String| folder::same_dir(f, &d)) {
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
            if root == VOICE_TOKENS && voice_can_speak(&backup) {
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

/// Whether the voice under this key (of HKLM) can still speak (`Test-VoiceEngine`): its engine is registered, for
/// everyone or for a user who is logged on, and the engine's file is there. False once its program was uninstalled,
/// and for no voice at all.
pub fn voice_can_speak(token: &str) -> bool {
    use crate::win::settings::read_string;
    use windows::Win32::System::Registry::HKEY_USERS;
    let class = read_string(sys::HKLM, token, "CLSID").unwrap_or_default();
    if !rules::is_clsid(&class) {
        return false;
    }
    let users = sys::subkeys(HKEY_USERS, "")
        .into_iter()
        .filter(|user| user.ends_with("_Classes"))
        .map(|user| (HKEY_USERS, format!(r"{user}\CLSID\{class}")));
    std::iter::once((sys::HKLM, format!(r"SOFTWARE\Classes\CLSID\{class}")))
        .chain(users)
        .filter(|(hive, key)| sys::key_exists(*hive, key))
        .any(|(hive, key)| {
            let server = read_string(hive, &format!(r"{key}\InprocServer32"), "").unwrap_or_default();
            rules::engine_file(&server).is_none_or(|file| Path::new(file).exists())
        })
}

/// `Save-OtherVoice`: another engine's voice under the name this kit's voice takes (the voicepack's own Kafka), kept
/// whole, as the backup voice and to put back on uninstall. What is registered now is the newest: the copy an earlier
/// install kept ([`remove_kit_voice_registration`] has just put that back), or what the voicepack's setup has written
/// since. Its CLSID, or `None` when there is no such voice.
pub fn save_other_voice(token_key: &str) -> io::Result<Option<String>> {
    let token = format!(r"{VOICE_TOKENS}\{token_key}");
    let owner = crate::win::settings::read_string(sys::HKLM, &token, "CLSID");
    let Some(owner) = owner.filter(|c| !c.is_empty() && !c.eq_ignore_ascii_case(CLSID)) else {
        return Ok(None);
    };
    let backup = format!(r"{BACKUP_TOKENS}\{token_key}");
    sys::delete_tree(sys::HKLM, &backup)?; // the copy below would only add to it
    sys::copy_tree(sys::HKLM, &token, &backup)?;
    Ok(Some(owner))
}

/// `Get-LostVoiceNote`.
pub fn lost_voice_note(token_key: &str) -> Option<&'static str> {
    use crate::win::settings::read_string;
    let voices: Vec<(String, String, String)> = sys::subkeys(sys::HKLM, VOICE_TOKENS)
        .into_iter()
        .map(|key| {
            let at = format!(r"{VOICE_TOKENS}\{key}");
            let text = |name: &str| read_string(sys::HKLM, &at, name).unwrap_or_default();
            (key, text(""), text("CLSID"))
        })
        .collect();
    rules::lost_voice_note(
        token_key,
        voice_can_speak(&format!(r"{BACKUP_TOKENS}\{token_key}")),
        &voices,
    )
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

/// The folder an earlier kit installed into (HKLM `InstallDir`), full.
pub fn registered_dir() -> Option<String> {
    crate::win::settings::read_string(sys::HKLM, SETTINGS_KEY, "InstallDir").and_then(|r| sys::full_path(&r).ok())
}

/// The facts `Get-InstallFolderProblem` decides from.
pub fn folder_facts(full: &str) -> FolderFacts {
    let p = Path::new(full);
    // The nearest folder there is, when it is still to be made
    let there = std::iter::once(full.to_string())
        .chain(folder::ancestors(full))
        .find(|d| Path::new(d).exists());
    let in_pf = in_program_files(full) && there.is_some_and(|d| sys::only_admins_change(Path::new(&d)));
    let exists = p.is_dir();
    let mut f = FolderFacts {
        link_on_way: !sys::no_link_on_way(p),
        in_program_files: in_pf,
        known: registered_dir()
            .into_iter()
            .chain([folder::resolve_install_dir(None, None, &sys::program_files())])
            .any(|d| folder::same_dir(&d, full)),
        remote: sys::is_remote(full),
        open_parent: sys::open_parent(full),
        drive_format: sys::drive_format(full),
        is_file: p.is_file(),
        exists,
        ..Default::default()
    };
    if exists && !in_pf {
        f.admin_owned = sys::admin_owned(p);
        f.kit_marks = kit_marks(p);
        f.has_entries = std::fs::read_dir(p).is_ok_and(|mut d| d.next().is_some());
        f.admin_only_acl = sys::admin_only_acl(p);
        if !f.admin_only_acl {
            f.links_inside = sys::links_inside(p, &["venv", "python"]); // (those two are made again)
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

/// While [`protect_install_folder`] has locked a folder and not yet dealt with what is in it, HKLM has this value
/// (`Get-LockingName`: both installers write and read it). When it stops part way (a file in use, the window closed), the
/// next run then does all of it, and does not take the locked folder for a safe one.
fn locking(full: &str) -> String {
    format!("Locking {}", folder::trim_dir(full))
}

fn lock_unfinished(full: &str) -> bool {
    crate::win::settings::read_dword(sys::HKLM, SETTINGS_KEY, &locking(full)).is_some_and(|v| v != 0)
}

/// `Protect-InstallFolder`: a folder of the player's choosing outside Program Files gets Program Files' kind of
/// permissions (one in Program Files keeps its own, unless users could change it). The folder is held in place
/// ([`sys::pin_dir`]) while the returned value lives: nobody can put another in its place, nor rename a folder above it,
/// so what the checks said about it stays true while the installer works in it. When it had to be changed, anyone could
/// have changed what is in it: its `venv\` and `python\` go (the PowerShell kept `python\`, a deferred item of the
/// 0.13.1 review), links in it go as links ([`sys::lock_tree`]), code goes whatever its name ([`remove_open_code`]), and
/// engines added by hand are turned off. Nothing else in it is deleted before this has run. An error leaves the
/// [`locking`] value: the next run starts again.
pub fn protect_install_folder(full: &str) -> io::Result<(Protected, Option<sys::Held>)> {
    let refuse = || match install_folder_problem(full) {
        Some(problem) => Err(io::Error::other(format!("{full} {problem}"))),
        None => Ok(()),
    };
    refuse()?;
    let p = Path::new(full);
    let in_pf = in_program_files(full);
    let made = !p.exists();
    if made && in_pf {
        std::fs::create_dir_all(p)?;
    } else if made {
        // The folders above it that are not there yet are made admin-only too
        sys::create_parents_admin_only(full)?;
        sys::create_admin_only_dir(p)?;
    }
    let pin = sys::pin_dir(p)?;
    // Asked again now that it cannot be another folder any more
    refuse()?;
    if made {
        sys::delete_value(sys::HKLM, SETTINGS_KEY, &locking(full))?; // of an earlier folder by this name
    }
    if code_is_kept(full) {
        let what = match (made, sys::admin_only_acl(p)) {
            (_, false) => Protected::ProgramFiles,
            (true, true) => Protected::Made,
            (false, true) => Protected::Already,
        };
        return Ok((what, Some(pin)));
    }
    crate::win::settings::write_dword(sys::HKLM, SETTINGS_KEY, &locking(full), 1)?;
    let _all = sys::EveryFile::open();
    sys::lock_folder(p)?;
    // Its Python goes now: no whole kit any more. And with a file in it that nobody else can delete, it stays a folder: an
    // empty one can be turned into a link by who has it open from before
    mark_unfinished(p, None)?;
    sys::is_in_place(&p.join("kit-version.txt"))?;
    for d in ["venv", "python"] {
        let sub = p.join(d);
        if sub.exists() {
            sys::remove_tree(&sub)?;
        }
    }
    sys::lock_tree(p, &mut |link| {
        console::warn(&format!(
            "removed {}: a link made while anyone could change the folder",
            link.display()
        ));
    })
    .map_err(|e| {
        let what = "the install folder could not be locked for everyone but administrators";
        io::Error::other(format!("{what} ({e}): close what uses it and run the install again"))
    })?;
    remove_open_code(p)?;
    turn_off_engines(p)?; // last, when nobody else can turn one on again
    sys::delete_value(sys::HKLM, SETTINGS_KEY, &locking(full))?;
    Ok((Protected::Changed, Some(pin)))
}

/// From here on no whole kit is in the folder: whatever stops the install leaves this, and the app offers `kit` again, or a
/// newer one (`version::UNFINISHED`). Put in the old one's place, never written through a link others may have left there.
pub fn mark_unfinished(install_dir: &Path, kit: Option<&str>) -> io::Result<()> {
    let version = install_dir.join("kit-version.txt");
    let new = install_dir.join("kit-version.txt.new");
    sys::remove_tree(&new)?;
    let of = kit.and_then(|tag| tag.lines().next()).unwrap_or_default().trim();
    std::fs::write(&new, format!("{}\r\n{of}\r\n", crate::version::UNFINISHED))?;
    sys::replace_file(&new, &version)
}

/// Code in a folder anyone could change until now: beside the app, and beside the server (which imports from its own
/// folder first). The kit's own is copied again.
fn remove_open_code(p: &Path) -> io::Result<()> {
    let beside_app = entries(p)
        .filter(|e| !e.file_type().is_ok_and(|t| t.is_dir()) && folder::open_code(&e.file_name().to_string_lossy()));
    let server = p.join("server");
    let beside_server = entries(&server).filter(|e| !folder::kept_in_server(&e.file_name().to_string_lossy()));
    for found in beside_app.chain(beside_server) {
        sys::remove_user_tree(&found.path())?;
    }
    if std::fs::read_dir(&server).is_ok_and(|mut d| d.next().is_none()) {
        sys::remove_user_file(&server)?; // (made again with the kit's: see sys::lock_tree)
    }
    Ok(())
}

// ---- Voice engines added by hand ----------------------------------------------------------------------

/// The engines added by hand in an install, by name: those turned off ([`turn_off_engines`]), and all others.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Engines {
    pub kept: Vec<String>,
    pub off: Vec<String>,
}

/// `Get-AddedEngines`: the folders in an install's `server\engines`. Never looks behind a link: an engine that is one has
/// only its name, and a `server\engines` that is one gives nothing.
pub fn engines(install_dir: &Path) -> Engines {
    let root = install_dir.join(folder::ENGINES);
    let mut found = Engines::default();
    if !sys::no_link_on_way(&root) {
        return found;
    }
    for entry in entries(&root) {
        let dir = entry.path();
        let link = sys::is_link(&dir);
        if !link && !dir.is_dir() {
            continue;
        }
        let has = |name: &str| !link && dir.join(name).is_file();
        let off = !has(folder::ENGINE_FILE) && has(&folder::engine_off_name(|_| false));
        let list = if off { &mut found.off } else { &mut found.kept };
        list.push(entry.file_name().to_string_lossy().into_owned());
    }
    found.kept.sort();
    found.off.sort();
    found
}

fn entries(dir: &Path) -> impl Iterator<Item = std::fs::DirEntry> {
    std::fs::read_dir(dir).into_iter().flatten().flatten()
}

/// `Disable-AddedEngines`: turns off the engines in a folder other programs could change until now, and removes nothing:
/// neither supervisor runs one without its `engine.json`. An engine's code runs with the server, so the player looks at
/// it first, and gives the file its name back. An error when one cannot be turned off.
fn turn_off_engines(install_dir: &Path) -> io::Result<()> {
    let root = install_dir.join(folder::ENGINES);
    let mut off = Vec::new();
    for name in engines(install_dir).kept {
        let dir = root.join(&name);
        let file = dir.join(folder::ENGINE_FILE);
        if sys::is_link(&dir) || !file.is_file() {
            continue;
        }
        let to = folder::engine_off_name(|n| std::fs::symlink_metadata(dir.join(n)).is_ok());
        std::fs::rename(&file, dir.join(to)).map_err(|e| {
            io::Error::other(format!(
                "could not turn off the voice engine in {} ({e}): close what uses it and run the install again",
                dir.display()
            ))
        })?;
        off.push(name);
    }
    if !off.is_empty() {
        console::warn(&format!(
            "voice engines kept but turned off: {} in {}. Other people or programs could change that folder, and a voice engine's code runs with the TTS server. To use one, look through its files, rename engine.json.off in it to engine.json (as administrator), then restart the TTS server.",
            off.join(", "),
            root.display()
        ));
    }
    Ok(())
}

/// The engines [`move_earlier_folder`] left in an earlier install folder, by path, for the note at the end.
static ENGINES_LEFT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn engine_stays(path: &Path) {
    if let Ok(mut left) = ENGINES_LEFT.lock() {
        left.push(path.display().to_string());
    }
}

/// `Get-AddedEnginesNote`: what became of the player's voice engines, for the end of the install.
pub fn engines_note(install_dir: &Path) -> Option<String> {
    let here = engines(install_dir);
    let left = ENGINES_LEFT.lock().map(|l| l.clone()).unwrap_or_default();
    rules::engines_note(&here.kept, &here.off, &left)
}

/// Whether [`protect_install_folder`] leaves the code (the venv, the kit's Python) in this install folder: only
/// administrators could change it.
pub fn code_is_kept(full: &str) -> bool {
    let p = Path::new(full);
    !lock_unfinished(full) && (sys::admin_only_acl(p) || (in_program_files(full) && sys::only_admins_change(p)))
}

/// `Remove-KitCode`: the code of earlier kits in the install folder, each only when it is the kit's: `install\`,
/// `server\` (all but the lexicon and the engines added by hand, which are not looked into), a `venv\` that is not kept
/// (`kept_venv`), `start-server.cmd`, and the app's exe under its earlier names (no second copy after the rename; the
/// only one keeps today's name, so a stop before the kit's exe is in leaves an app). Never `models\`, `piper\`,
/// `refs\`, `python\`.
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
    // First: with it, a line spoken by any program starts the server from what goes below
    let _ = std::fs::remove_file(p.join("start-server.cmd"));
    // No kit's, and the kit's Python would read it (`python::trusted_interpreter`)
    let planted = p.join(folder::PYTHON_HOME_FILE);
    if sys::is_file_or_link(&planted) {
        sys::remove_user_tree(&planted)?;
        console::warn(&format!(
            "removed {}: no kit puts one there, and it would send the kit's Python to another folder's code",
            planted.display()
        ));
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
            // (a server\ that has only the player's own things left is no news)
            let only_yours = |e: std::fs::DirEntry| folder::kept_in_server(&e.file_name().to_string_lossy());
            if dir != "server" || !entries(&path).all(only_yours) {
                console::warn(&format!("leaving {}: it does not look like the kit's", path.display()));
            }
            continue;
        }
        if dir == "venv" && python::kept_venv(&path, pins) {
            console::line("keeping the Python environment (complete; nothing runs from it now)");
            continue;
        }
        if dir == "server" {
            for child in std::fs::read_dir(&path)?.flatten() {
                if !folder::kept_in_server(&child.file_name().to_string_lossy()) {
                    sys::remove_user_tree(&child.path())?;
                }
            }
            let yours = engines(p);
            let names: Vec<String> = yours.kept.into_iter().chain(yours.off).collect();
            console::line(&match names.is_empty() {
                true => format!("removed {} (lexicon.txt kept)", path.display()),
                false => format!(
                    "removed {} (lexicon.txt and your own voice engines kept: {})",
                    path.display(),
                    names.join(", ")
                ),
            });
        } else {
            sys::remove_tree(&path)?;
            console::line(&format!("removed {}", path.display()));
        }
    }
    for old in LEGACY_APP_EXES {
        let exe = p.join(old);
        if exe.is_file() && !p.join(APP_EXE).exists() && std::fs::rename(&exe, p.join(APP_EXE)).is_ok() {
            continue;
        }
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

/// `Test-KitFolder`: an install of the kit (the bridge DLL, the installed version, or the server in a `server\` that
/// is no link).
pub fn kit_folder(dir: &Path) -> bool {
    let server = dir.join("server");
    dir.is_dir()
        && (dir.join("kafka_sapi.dll").is_file()
            || dir.join("kit-version.txt").is_file()
            || (server.join("kafka_server.py").is_file() && sys::no_link_on_way(&server)))
}

pub fn in_program_files(full: &str) -> bool {
    let x86 = sys::known_folder(&windows::Win32::UI::Shell::FOLDERID_ProgramFilesX86).unwrap_or_default();
    folder::is_within(full, &sys::program_files()) || (!x86.is_empty() && folder::is_within(full, &x86))
}

/// `Test-KitItemLinked`: a junction or link, or a folder with one inside.
fn item_linked(p: &Path) -> bool {
    sys::is_link(p) || (p.is_dir() && !sys::links_inside(p, &[]).is_empty())
}

/// `Copy-FolderWhole`: a folder copied to another drive with everything in it, or an error (the caller deletes `from`
/// next). robocopy's exit code alone does not say so: one that is ended part way (Task Manager) gives 1, as a finished copy
/// does, and the file it was at has its whole size already. So it runs twice, and only a second run that found nothing left
/// to copy (0) counts. `/XJ`: a junction made meanwhile is left out, and then missed below.
fn copy_whole(from: &Path, to: &Path) -> io::Result<()> {
    let (src, dst) = (from.display().to_string(), to.display().to_string());
    let how = "/E /XJ /COPY:DAT /R:1 /W:1 /NFL /NDL /NJH /NJS /NP";
    let args: Vec<&str> = [src.as_str(), dst.as_str()].into_iter().chain(how.split(' ')).collect();
    let mut code = 0;
    for _ in 0..2 {
        code = python::capture(&sys::system32("robocopy.exe"), &args).0;
        if !(0..8).contains(&code) {
            return Err(io::Error::other(format!(
                "robocopy stopped (exit code {code}): is the disk full?"
            )));
        }
    }
    if code != 0 || sys::tree_sizes(from) != sys::tree_sizes(to) {
        return Err(io::Error::other("the copy was stopped part way"));
    }
    Ok(())
}

/// `Move-KitItem`: one file or folder of an earlier install into this one: renamed on the same drive (a link moves as
/// a link, never followed). To another drive it is copied under another name first ([`copy_whole`]) and gets its own only
/// when all of it is there, then the old one goes: a move cut short (a full disk, the PC switched off) leaves the old one
/// whole, and nothing that passes for the new one. Never throws: false when it did not move.
fn move_item(item: &Path, target: &Path) -> bool {
    let r = (|| -> io::Result<()> {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if same_drive(item, target) {
            return std::fs::rename(item, target);
        }
        if item_linked(item) {
            return Err(io::Error::other(
                "it is, or holds, a link to another folder, which cannot go to another drive",
            ));
        }
        // An engine where no server looks for one: half of it there would be started
        let engines = target.parent().filter(|p| p.ends_with(folder::ENGINES));
        let aside = engines.map(|e| e.with_file_name("engines-copying"));
        let part = match (&aside, target.file_name()) {
            (Some(aside), Some(name)) => aside.join(name),
            _ => PathBuf::from(format!("{}.copying", target.display())),
        };
        if let Some(aside) = &aside {
            std::fs::create_dir_all(aside)?;
        }
        sys::remove_tree(&part)?;
        if item.is_dir() {
            if let Err(why) = copy_whole(item, &part) {
                let _ = sys::remove_tree(&part);
                return Err(why);
            }
        } else {
            sys::copy_file(item, &part)?;
        }
        std::fs::rename(&part, target)?;
        if let Some(aside) = &aside {
            let _ = std::fs::remove_dir(aside); // (only when it is empty)
        }
        let _ = sys::remove_tree(item); // what is in use there stays until the old folder goes
        Ok(())
    })();
    match r {
        Ok(()) => true,
        Err(e) => {
            console::warn(&format!(
                "could not move {} to {}: {e} (it stays where it is; the install carries on)",
                item.display(),
                target.display()
            ));
            false
        }
    }
}

/// The new folder has this item of an earlier one too: what of the player's would be lost with the old one all the same (a
/// model an earlier update moved in part, a clip of theirs, lexicon edits). The kit's code does not count.
fn lost_with_old(rel: &str, from: &Path, to: &Path) -> Option<PathBuf> {
    let old = from.join(rel);
    let model = rel.starts_with(r"models\");
    if (model || rel == "piper" || rel == "refs") && old.is_dir() {
        if model {
            console::line(&format!("comparing the two copies of {rel}")); // (gigabytes, both read to their ends)
        }
        return folder::lost_with(&old, &to.join(rel), &sys::is_link);
    }
    (rel == r"server\lexicon.txt" && folder::lexicon_lost(from, to)).then_some(old)
}

fn same_drive(a: &Path, b: &Path) -> bool {
    let root = |p: &Path| folder::path_root(&p.display().to_string());
    root(a).eq_ignore_ascii_case(&root(b))
}

/// Whether only administrators could have changed an earlier kit's folder: then its code moves too, and what is in it
/// cannot be swapped while it moves.
pub fn trusted_folder(full: &str) -> bool {
    !lock_unfinished(full)
        && sys::only_admins_change(Path::new(full))
        && (in_program_files(full) || sys::open_parent(full).is_none())
}

/// The Koaxia rename's migration (`Move-EarlierKitFolder`): an earlier install folder (the registered one, or
/// `Program Files\KafkaTTS`) into this install's. Only a folder that is the kit's with no link on the way, that only
/// administrators could change, into a folder the installer may install into. (install.ps1 also takes the models out of
/// a folder users could change. This installer leaves such a folder alone and says so: only an `--install-dir` typed by
/// hand gets here with one, and a program of the player's could swap what is in it while it moves.) Renamed whole (5
/// tries: the app's WebView2 helpers can hold it a moment) when the new one is not there and both are in Program Files
/// on one drive; else what the new one lacks of the kept items moves (models and engines added by hand one by one),
/// then what is left goes, unless something could not move or the player's own things are in it. The venv's
/// `pyvenv.cfg`, the voice's COM class (only to a DLL that is there) and HKLM `InstallDir` then name the new folder, so
/// WoW's voice works even if the install stops later. Never throws; true when something moved.
pub fn move_earlier_folder(from: &str, to: &str) -> bool {
    let src = folder::trim_dir(from);
    let dst = folder::trim_dir(to);
    let (sp, dp) = (PathBuf::from(&src), PathBuf::from(&dst));
    if !sp.is_dir() || folder::is_within(&src, &dst) || folder::is_within(&dst, &src) {
        return false;
    }
    if !kit_folder(&sp) {
        console::warn(&format!("leaving {src}: it does not look like the kit's"));
        return false;
    }
    if !sys::no_link_on_way(&sp) {
        console::warn(&format!("leaving {src}: it is, or is inside, a link to another folder"));
        return false;
    }
    if !trusted_folder(&src) {
        console::warn(&format!(
            "leaving {src}: other programs could change it, so nothing in it is used. Copy what you need from it before you delete it by hand (look through a voice engine's files first: its code runs with the TTS server)"
        ));
        if names_in(&sp.join(folder::ENGINES)).next().is_some() {
            engine_stays(&sp.join(folder::ENGINES));
        }
        return false;
    }
    if let Some(problem) = install_folder_problem(&dst) {
        console::warn(&format!("leaving {src}: the new folder {dst} {problem}"));
        return false;
    }
    console::line(&format!(
        "moving the earlier install {src} to {dst} (voice models, Python and lexicon kept)"
    ));
    let mut whole = false;
    if folder::whole_move_allowed(
        dp.exists(),
        true,
        in_program_files(&src),
        in_program_files(&dst),
        &src,
        &dst,
    ) {
        if let Some(parent) = dp.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut why = String::new();
        for _ in 0..5 {
            match std::fs::rename(&sp, &dp) {
                Ok(()) => {
                    whole = true;
                    break;
                }
                Err(e) => {
                    why = e.to_string();
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            }
        }
        if whole {
            console::line(&format!("moved {src} to {dst} in one go"));
        } else {
            console::line(&format!(
                "{src} cannot move in one go ({why}): moving what is kept, one by one"
            ));
        }
    }
    let mut moved: Vec<String> = Vec::new();
    let mut not_moved: Vec<String> = Vec::new();
    if !whole {
        // The new folder is locked, and held where it is, before anything moves into it
        let _new = match protect_install_folder(&dst) {
            Ok((_, pin)) => pin,
            Err(e) => {
                console::warn(&format!("leaving {src}: {e}"));
                return false;
            }
        };
        // The models and the engines added by hand each by itself, the rest as it is; what the new folder has stays
        let mut items: Vec<String> = Vec::new();
        for rel in folder::kept_items() {
            if rel == "models" && dp.join(rel).is_dir() && !sys::is_link(&sp.join(rel)) {
                items.extend(names_in(&sp.join(rel)).map(|name| format!(r"{rel}\{name}")));
            } else {
                items.push(rel.to_string());
            }
        }
        let engines = folder::ENGINES;
        items.extend(names_in(&sp.join(engines)).map(|name| format!(r"{engines}\{name}")));
        for rel in items {
            let (item, target) = (sp.join(&rel), dp.join(&rel));
            if std::fs::symlink_metadata(&item).is_err() {
                continue;
            }
            let engine = rel.starts_with(engines);
            if target.exists() {
                if engine {
                    console::warn(&format!(
                        "not moving the voice engine {}: {dst} has one of that name already, and neither replaces the other",
                        item.display()
                    ));
                    engine_stays(&item);
                    not_moved.push(item.display().to_string());
                } else if let Some(lost) = lost_with_old(&rel, &sp, &dp) {
                    not_moved.push(lost.display().to_string());
                }
                continue;
            }
            let through = |p: &Path| p.parent().is_some_and(|up| !sys::no_link_on_way(up));
            if through(&item) || through(&target) {
                console::warn(&format!("not moving {}: a folder on the way is a link", item.display()));
                not_moved.push(item.display().to_string());
            } else if move_item(&item, &target) {
                moved.push(rel);
                continue;
            } else {
                not_moved.push(item.display().to_string());
            }
            if engine {
                engine_stays(&item);
            }
        }
        if !moved.is_empty() {
            console::line(&format!("moved {} from {src} to {dst}", moved.join(", ")));
        }
        let left: Vec<(String, bool)> = entries(&sp)
            .map(|e| {
                (
                    e.file_name().to_string_lossy().to_string(),
                    e.file_type().is_ok_and(|t| t.is_dir()),
                )
            })
            .collect();
        let foreign = folder::foreign_entries(&left);
        if !not_moved.is_empty() {
            console::warn(&format!(
                "{src} stays, with what did not move: {}. Copy what you need from it before you delete it by hand.",
                not_moved.join(", ")
            ));
        } else if !foreign.is_empty() {
            console::warn(&format!(
                "{src} stays: it holds things that are not the kit's ({}). Delete it by hand if you no longer need it.",
                foreign.join(", ")
            ));
        } else if folder::may_remove_old(&not_moved, &foreign) {
            match sys::remove_tree(&sp) {
                Ok(()) => console::line(&format!("removed what was left of {src}")),
                Err(e) => console::warn(&format!(
                    "could not remove what is left of {src}: {e}. Delete it by hand once the install has finished."
                )),
            }
        }
    }
    if !whole && moved.is_empty() {
        return false;
    }
    // The venv names the folder it was made in, and the kit's Python it was made from (only a venv that moved)
    if whole || moved.iter().any(|m| m == "venv") {
        let cfg = dp.join(r"venv\pyvenv.cfg");
        if let Ok(text) = std::fs::read_to_string(&cfg)
            && let Some(new) = rules::rewrite_venv_cfg(&text, &src, &dst)
        {
            match std::fs::write(&cfg, new) {
                Ok(()) => console::line(&format!(
                    "the Python environment now names {dst} (it is kept, not made again)"
                )),
                Err(e) => console::warn(&format!(
                    "could not update {} ({e}): the Python environment may be made again",
                    cfg.display()
                )),
            }
        }
    }
    // An engine.json may give a full path into the folder that moved (its weights): said, never changed
    for name in engines(&dp).kept {
        let file = dp.join(folder::ENGINES).join(&name).join(folder::ENGINE_FILE);
        if std::fs::read_to_string(&file).is_ok_and(|text| rules::names_folder(&text, &src)) {
            console::warn(&format!(
                "the voice engine {name} names the folder that moved: in {}, change {src} to {dst}",
                file.display()
            ));
        }
    }
    // The voice's COM class at the bridge DLL in the new folder, now (step 5 writes it again)
    if let Some(dll) = registered_dll() {
        let new_exists = rules::under_dir(&dll, &src).is_some_and(|rest| Path::new(&format!("{dst}{rest}")).is_file());
        if let Some(new_dll) = folder::com_repoint(&dll, &src, &dst, new_exists, Path::new(&dll).is_file()) {
            let key = format!(r"SOFTWARE\Classes\CLSID\{CLSID}\InprocServer32");
            if crate::win::settings::write_string(sys::HKLM, &key, "", &new_dll).is_ok() {
                console::line(&format!("the voice's engine is now {new_dll}"));
            }
        }
    }
    // Where the kit is installed, now (step 5 writes it again)
    if sys::key_exists(sys::HKLM, SETTINGS_KEY) {
        let _ = crate::win::settings::write_string(sys::HKLM, SETTINGS_KEY, "InstallDir", &dst);
    }
    true
}

/// The names in a folder that is there and is no link.
fn names_in(dir: &Path) -> impl Iterator<Item = String> {
    let real = !sys::is_link(dir);
    entries(dir)
        .filter(move |_| real)
        .map(|e| e.file_name().to_string_lossy().into_owned())
}

/// `Remove-EarlierKits` whole, as reinstall_checks.ps1 drives it. The installer itself locks the install folder between
/// the last two ([`protect_install_folder`]).
#[cfg(feature = "test-hooks")]
pub fn remove_earlier_kits(
    install_dir: &str,
    user: &str,
    earlier: &[String],
    pins: &[(&str, &str)],
) -> io::Result<bool> {
    let app_was_open = procs::stop_app();
    stop_all()?;
    let task_dirs = take_over(install_dir, earlier)?;
    clean(install_dir, user, earlier, &task_dirs, pins, None)?;
    Ok(app_was_open)
}

/// The app (asked to close first), the old tray and the server are ended. An error when something stays: then nothing
/// has been changed yet, and the tasks still start it all at the next logon.
pub fn stop_all() -> io::Result<()> {
    procs::stop_app();
    procs::stop_tray();
    procs::stop_server();
    let left = procs::leftovers();
    if left.is_empty() {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "an earlier Koaxia TTS is still running ({}) and could not be ended: restart the PC, then run the install again.",
        left.join(", ")
    )))
}

/// The clean reinstall's first change: the kit's tasks go, and an earlier kit's folder moves into `install_dir`. The
/// folders the old tasks ran from.
pub fn take_over(install_dir: &str, earlier: &[String]) -> io::Result<Vec<String>> {
    let task_dirs = remove_kit_tasks(" (it is made again below)");
    // An old kit's task started its server every five minutes: once more, now that nothing can
    stop_all()?;
    for from in earlier {
        move_earlier_folder(from, install_dir);
    }
    Ok(task_dirs)
}

/// Its second step: every kit shortcut but `entry` (the new app's, in the Start menu already), the quit flag and the
/// restarts record go, then the earlier kits' code in the install folder.
pub fn clean(
    install_dir: &str,
    user: &str,
    earlier: &[String],
    task_dirs: &[String],
    pins: &[(&str, &str)],
    entry: Option<&Path>,
) -> io::Result<()> {
    let shortcuts = remove_kit_shortcuts(user, entry);
    if shortcuts > 0 {
        console::line(&format!("removed {shortcuts} shortcut(s) of earlier kits"));
    }
    clear_quit_flag_and_tries(user);
    remove_kit_code(install_dir, pins)?;
    for d in task_dirs {
        let top = folder::trim_dir(d);
        let ours = folder::is_within(&top, install_dir) || earlier.iter().any(|e| folder::is_within(&top, e));
        if !top.is_empty() && !ours && Path::new(&top).exists() {
            console::warn(&format!(
                "an earlier kit ran from {top}: nothing runs it now, and its voice models stay there. Delete that folder by hand if you no longer need it."
            ));
        }
    }
    Ok(())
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
    let _ = sys::flush_file(&to); // after a power cut it is the one there is to open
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

#[cfg(test)]
mod tests {
    use super::*;

    /// `Protect-InstallFolder` once the folder is locked: what others may have put there is gone, what is the player's is
    /// not, and WoW keeps its voice.
    #[test]
    fn code_others_left_goes_and_what_is_the_players_stays() {
        let dir = std::env::temp_dir().join(format!("kafka-open-code-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let stays = [
            r"kafka_sapi.dll",
            r"kit-version.txt",
            r"models\one\weights.bin",
            r"models\one\tool.py",
            r"server\engines\mine\backend.py",
            r"server\engines\mine\engine.json",
            r"server\lexicon.txt",
        ];
        let goes = [
            r"Koaxia TTS.exe",
            r"version.dll",
            r"doctor.ps1",
            r"pyvenv.cfg",
            r"server\argparse.py",
            r"server\kafka_server.py",
            r"server\kafkatts\httpd.py",
            r"server\notes.txt",
        ];
        for file in stays.iter().chain(&goes) {
            let file = dir.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "x").unwrap();
        }
        remove_open_code(&dir).unwrap();
        for file in stays {
            assert!(dir.join(file).is_file(), "{file} is gone");
        }
        for file in goes {
            assert!(!dir.join(file).exists(), "{file} is still there");
        }
        assert!(!dir.join(r"server\kafkatts").exists());
        // With nothing of the player's in it, an empty server folder goes too
        std::fs::remove_dir_all(dir.join("server")).unwrap();
        std::fs::create_dir(dir.join("server")).unwrap();
        remove_open_code(&dir).unwrap();
        assert!(!dir.join("server").exists());
        remove_open_code(&dir.join("nothing here")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A folder that was locked long ago can still hold what somebody put there before that.
    #[test]
    fn a_pyvenv_cfg_above_the_kits_python_goes_at_every_install() {
        let dir = sys::long_path(&std::env::temp_dir()).join(format!("kafka-planted-cfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for file in ["pyvenv.cfg", "kit-version.txt", r"models\pyvenv.cfg"] {
            std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            std::fs::write(dir.join(file), "x").unwrap();
        }
        remove_kit_code(&dir.display().to_string(), &[]).unwrap();
        assert!(!dir.join("pyvenv.cfg").exists());
        assert!(dir.join("kit-version.txt").is_file() && dir.join(r"models\pyvenv.cfg").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The move to another drive deletes what it copied. Ended part way, robocopy says what it says after a whole copy.
    #[test]
    fn a_copy_that_was_ended_part_way_does_not_count() {
        use crate::win::process;
        use std::io::Write as _;
        use std::sync::atomic::{AtomicBool, Ordering};
        let root = std::env::temp_dir().join(format!("kafka-copy-whole-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (from, to) = (root.join("from"), root.join("to"));
        let weights = r"sub\weights.bin";
        std::fs::create_dir_all(from.join("sub")).unwrap();
        std::fs::write(from.join("config.json"), "{}").unwrap();
        // 512 MB, not zeros: long enough on its way to be ended in the middle
        let mut x = 7u32;
        let mut some = || {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            x.to_le_bytes()
        };
        let block: Vec<u8> = (0..(4 << 20)).flat_map(|_| some()).collect();
        let mut file = std::fs::File::create(from.join(weights)).unwrap();
        for _ in 0..32 {
            file.write_all(&block).unwrap();
        }
        drop(file);
        let whole =
            || std::fs::read(from.join(weights)).unwrap() == std::fs::read(to.join(weights)).unwrap_or_default();
        // This test's own robocopy: another test may have one at the same time
        let target = to.display().to_string();
        let mine = |p: &process::ProcessEntry| {
            p.name.eq_ignore_ascii_case("robocopy.exe")
                && process::command_line(p.pid).is_some_and(|line| line.contains(&target))
        };
        // Too fast for that once, or ended only after its last byte (then the copy is whole, and counts): again
        let ended_part_way = (0..5).any(|_| {
            let _ = std::fs::remove_dir_all(&to);
            let done = AtomicBool::new(false);
            std::thread::scope(|s| {
                let ender = s.spawn(|| {
                    while !done.load(Ordering::Relaxed) {
                        let copying = to.join(weights).exists();
                        if copying && let Some(p) = process::list().into_iter().find(mine) {
                            return process::terminate(p.pid);
                        }
                    }
                    false
                });
                let said = copy_whole(&from, &to);
                done.store(true, Ordering::Relaxed);
                let ended = ender.join().unwrap();
                assert!(said.is_err() || whole(), "a copy that is not whole counts as whole");
                ended && said.is_err()
            })
        });
        assert!(ended_part_way, "robocopy was never ended part way");
        let _ = std::fs::remove_dir_all(&to);
        copy_whole(&from, &to).unwrap();
        assert!(whole());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn what_goes_to_another_drive_is_whole_there_and_gone_here() {
        let root = std::env::temp_dir().join(format!("kafka-other-drive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (old, new) = (root.join("old"), root.join("new"));
        let files = [
            r"server\engines\mine\engine.json",
            r"server\engines\mine\deps\pkg\a.py",
            r"models\m\sub\weights.bin",
            r"server\lexicon.txt",
        ];
        for file in files {
            std::fs::create_dir_all(old.join(file).parent().unwrap()).unwrap();
            std::fs::write(old.join(file), file).unwrap();
        }
        std::fs::create_dir_all(&new).unwrap();
        // A letter that stands for a folder is another drive to every program
        let subst = |args: &[&str]| {
            std::process::Command::new(sys::system32("subst.exe"))
                .args(args)
                .status()
                .is_ok_and(|s| s.success())
        };
        let letter = ('G'..='Z')
            .rev()
            .map(|c| format!("{c}:"))
            .find(|d| {
                let there = || Path::new(&format!(r"{d}\")).exists();
                !there() && subst(&[d, &new.display().to_string()]) && there()
            })
            .expect("a free drive letter");
        let there = PathBuf::from(format!(r"{letter}\"));
        let items = [r"server\engines\mine", r"models\m", r"server\lexicon.txt"];
        let moved = items.map(|item| move_item(&old.join(item), &there.join(item)));
        let whole = files.map(|file| std::fs::read_to_string(there.join(file)).unwrap_or_default() == file);
        subst(&[&letter, "/d"]);
        assert_eq!((moved, whole), ([true; 3], [true; 4]));
        assert!(items.iter().all(|item| !old.join(item).exists()));
        let names = |dir: &str| names_in(&new.join(dir)).collect::<Vec<_>>();
        assert_eq!(names("models"), ["m"]);
        assert_eq!(names(r"server\engines"), ["mine"]);
        assert!(!names("server").contains(&"engines-copying".to_string()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_old_folder_stays_for_what_only_it_has() {
        let root = std::env::temp_dir().join(format!("kafka-lost-with-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (old, new) = (root.join("old"), root.join("new"));
        let put = |file: PathBuf, text: &str| {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        };
        for dir in [&old, &new] {
            put(dir.join(r"models\m\weights.bin"), "whole");
            put(dir.join(r"refs\kafka_ref_clean.wav"), "the kit's");
            put(dir.join(r"python\python.exe"), "the kit's");
            put(dir.join(r"server\lexicon.txt"), "mine");
        }
        let items = [r"models\m", "refs", "python", r"server\lexicon.txt"];
        let lost = |rel: &str| lost_with_old(rel, &old, &new);
        assert_eq!(items.map(lost), [None, None, None, None]);
        put(new.join(r"models\m\weights.bin"), "wh\0\0\0"); // cut short, but as large as it will be
        put(old.join(r"refs\my clip.wav"), "mine");
        put(old.join(r"python\extra.py"), "code is the kit's");
        put(old.join(r"server\lexicon.txt"), "edited since");
        assert_eq!(
            items.map(lost),
            [
                Some(old.join(r"models\m\weights.bin")),
                Some(old.join(r"refs\my clip.wav")),
                None,
                Some(old.join(r"server\lexicon.txt"))
            ]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

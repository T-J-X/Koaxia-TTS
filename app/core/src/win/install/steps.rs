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
use crate::install::ours;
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

/// `Get-DesktopFolders`: the PC's desktop folder, this account's and the player's.
fn desktop_folders(user: &str) -> Vec<PathBuf> {
    let known = [FOLDERID_PublicDesktop, FOLDERID_Desktop]
        .iter()
        .filter_map(|id| sys::known_folder(id).ok().map(PathBuf::from));
    one_of_each(known.chain(profile_dir(user).map(|p| p.join("Desktop"))))
}

fn one_of_each(folders: impl Iterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for f in folders {
        let is = |o: &PathBuf| folder::same_dir(&o.display().to_string(), &f.display().to_string());
        if !out.iter().any(is) {
            out.push(f);
        }
    }
    out
}

/// `Get-KitShortcutFolders`: the Start menu and desktop folders a kit's shortcuts can be in (the PC's, this
/// account's and the player's), each also with the kit's Start menu folder, new and old names.
pub fn shortcut_folders(user: &str) -> Vec<PathBuf> {
    let menus = [FOLDERID_CommonPrograms, FOLDERID_Programs]
        .iter()
        .filter_map(|id| sys::known_folder(id).ok().map(PathBuf::from));
    let theirs = profile_dir(user).map(|p| p.join(r"AppData\Roaming\Microsoft\Windows\Start Menu\Programs"));
    let base = menus.chain(desktop_folders(user)).chain(theirs);
    let kits = [""]
        .into_iter()
        .chain([START_MENU_FOLDER])
        .chain(LEGACY_START_MENU_FOLDERS);
    one_of_each(base.flat_map(|b| {
        kits.clone()
            .map(move |kit| if kit.is_empty() { b.clone() } else { b.join(kit) })
    }))
}

/// `Remove-KitShortcuts`: every shortcut any kit made, by name, but `keep` (the app's new Start menu entry), then the
/// kit's Start menu folders (new and old) when nothing else is in them. `update`: on a desktop only those a kit makes there;
/// any other is the player's own ([`update_desktop_shortcuts`]). Returns how many went.
pub fn remove_kit_shortcuts(user: &str, keep: Option<&Path>, update: bool) -> usize {
    let keep = keep.map(|k| k.display().to_string());
    let desktops = desktop_folders(user);
    let mut removed = 0;
    for f in shortcut_folders(user) {
        let theirs = update && desktops.contains(&f);
        for name in KIT_SHORTCUTS {
            let lnk = f.join(name);
            let stays = theirs && !DESKTOP_ICONS.iter().any(|(icon, _)| name == format!("{icon}.lnk"));
            if stays
                || keep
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

/// `Update-DesktopShortcuts`: the player's own shortcuts to the app and to the guide on a desktop, once the new ones are in
/// the Start menu: one that has an earlier name, or leads to another folder than `install_dir`, becomes a copy of the new
/// one. Any other stays as it is.
pub fn update_desktop_shortcuts(user: &str, install_dir: &Path) {
    let Ok(start) = start_menu_dir() else { return };
    for desktop in desktop_folders(user) {
        for name in KIT_SHORTCUTS {
            let icon = DESKTOP_ICONS.iter().any(|(icon, _)| name == format!("{icon}.lnk"));
            let lnk = desktop.join(name);
            if icon || !lnk.is_file() {
                continue;
            }
            let (today, target) = match name.ends_with(" guide.lnk") {
                true => (GUIDE_SHORTCUT, install_dir.join("tutorial.html")),
                false => (APP_SHORTCUT, install_dir.join(APP_EXE)),
            };
            let Ok(new) = std::fs::read(start.join(today)) else {
                continue;
            };
            let place = desktop.join(today);
            let target = target.display().to_string();
            let said = sys::read_user_file(&place, 64 * 1024).unwrap_or_default();
            let right = rules::shortcut_names(&said, &target, &sys::in_code_page(&target, sys::ANSI));
            if !right && let Err(e) = sys::write_user_file(&place, &new) {
                console::warn(&format!(
                    "could not update your desktop shortcut {}: {e}",
                    place.display()
                ));
                continue;
            }
            if !name.eq_ignore_ascii_case(today) {
                let _ = sys::remove_user_file(&lnk);
            }
            console::line(&format!("kept your desktop shortcut: {}", place.display()));
        }
    }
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

/// HKLM's value for [`start_with_windows`] while an install runs.
pub const START_VALUE: &str = "StartWithWindows";

/// Whether the app starts with Windows on this PC, as the player last had it ([`rules::start_with_windows`]).
pub fn start_with_windows() -> Option<bool> {
    let said = crate::win::settings::read_string(sys::HKLM, SETTINGS_KEY, START_VALUE);
    rules::start_with_windows(
        com::task_enabled(TRAY_TASK),
        said.as_deref(),
        com::task_exists(SERVER_TASK),
    )
}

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

/// `Get-LinkedInstall`: the install behind `folder` when that is a link: a player with little room on C: may have moved the
/// kit's folder to another drive and left a link to it. `None` when it is no link, when no install is behind it, or when
/// others than administrators could have made it: they could send the installer to a folder of theirs.
pub fn linked_install(folder: &str) -> Option<String> {
    let link = Path::new(folder);
    let real = (sys::is_link(link) && sys::only_admins_link(link)).then(|| sys::real_path(folder))?;
    let on_a_drive = !folder::path_root(&real).starts_with('\\') && !folder::is_drive_root(&real);
    (on_a_drive && kit_folder(Path::new(&real))).then_some(real)
}

/// Where an install folder really is, when it is a link to one ([`linked_install`]).
fn past_the_link(folder: String) -> String {
    linked_install(&folder).unwrap_or(folder)
}

/// Where the installer goes on with the folder `registered` ([`folder::resolve_install_dir`]): where that one leads when it
/// is a link, and the installer may install there.
pub fn registered_really(registered: String) -> String {
    match linked_install(&registered) {
        Some(real) if install_folder_problem(&real).is_none() => real,
        _ => registered,
    }
}

/// Earlier install folders that still have something to move (HKLM `MovedFrom`, which both installers write): a move to
/// another drive was stopped, or something in one was in use.
pub fn moved_from() -> Vec<String> {
    let on_a_drive = |f: &String| f.get(1..3) == Some(r":\") && f.len() > 3;
    let folders = crate::win::settings::read_strings(sys::HKLM, SETTINGS_KEY, "MovedFrom");
    folders.into_iter().filter(on_a_drive).collect()
}

fn set_moved_from(folder: &str, something_left: bool) -> io::Result<()> {
    let before = moved_from();
    let mut folders: Vec<String> = before
        .iter()
        .filter(|f| !folder::same_dir(f, folder))
        .cloned()
        .collect();
    if something_left {
        folders.push(folder::trim_dir(folder));
    }
    if folders.is_empty() {
        return sys::delete_value(sys::HKLM, SETTINGS_KEY, "MovedFrom");
    }
    if folders == before {
        return Ok(());
    }
    crate::win::settings::write_strings(sys::HKLM, SETTINGS_KEY, "MovedFrom", &folders)
}

/// `Get-EarlierKitFolders`: the installs that move into `install_dir`, where they really are.
pub fn earlier_kit_folders(install_dir: &str, registered: Option<&str>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for named in folder::earlier_folders(install_dir, registered, &moved_from(), &sys::program_files()) {
        let real = past_the_link(named);
        let new = !folder::same_dir(&real, install_dir) && !found.iter().any(|f| folder::same_dir(f, &real));
        if new && kit_folder(Path::new(&real)) {
            found.push(real);
        }
    }
    found
}

/// The facts `Get-InstallFolderProblem` decides from, but for the links in its tree ([`install_folder_problem`]).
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
            .flat_map(|d| [past_the_link(d.clone()), d])
            .chain([folder::resolve_install_dir(None, None, &sys::program_files())])
            .chain(moved_from()) // (one that was, until things began to move out of it)
            .any(|d| folder::same_dir(&d, full)),
        remote: sys::is_remote(full),
        open_parent: sys::open_parent(full),
        drive_format: sys::drive_format(full),
        is_file: p.is_file(),
        inside_install: folder::inside_an_install(full, |d| kit_folder(Path::new(d))),
        exists,
        ..Default::default()
    };
    if exists {
        f.kit_marks = kit_marks(p);
        if !f.kit_marks {
            f.not_kept = ours::not_kept(p);
        }
    }
    if exists && !in_pf {
        f.admin_owned = sys::admin_owned(p);
        f.admin_only_acl = sys::admin_only_acl(p);
        if !f.admin_only_acl {
            f.other_folders = ours::other_folders(p);
        }
    }
    f
}

/// `Get-InstallFolderProblem`. The whole tree is looked through only when nothing else speaks against the folder: all of a
/// drive, or a game's folder, takes minutes.
pub fn install_folder_problem(full: &str) -> Option<String> {
    let mut facts = folder_facts(full);
    if let Some(problem) = folder::install_folder_problem(full, &facts) {
        return Some(problem);
    }
    if facts.exists && !facts.in_program_files && !facts.admin_only_acl {
        facts.links_inside = sys::links_inside(Path::new(full), &["venv", "python"]); // (those two are made again)
    }
    folder::install_folder_problem(full, &facts)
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
/// 0.13.1 review), links in it go as links ([`sys::lock_tree`]), code that has the name of the kit's own goes, any other is
/// set aside ([`clear_open_code`]), and engines added by hand are turned off. Nothing else in it is deleted before this has
/// run. An error leaves the [`locking`] value: the next run starts again.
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
    clear_open_code(p)?;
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
/// folder first). What has the name of the kit's own goes, and is copied again. Anything else is the player's or another
/// program's: it is set aside, where nothing runs it.
fn clear_open_code(p: &Path) -> io::Result<()> {
    let named = |e: &std::fs::DirEntry| e.file_name().to_string_lossy().into_owned();
    let beside_app = entries(p)
        .filter(|e| !e.file_type().is_ok_and(|t| t.is_dir()) && folder::open_code(&named(e)))
        .map(|e| (ours::kit_file(&named(&e)), e.path()));
    let server = p.join("server");
    let beside_server = entries(&server)
        .filter(|e| !ours::server_kept(&named(e)))
        .map(|e| (ours::kit_server(&named(&e)), e.path()));
    let mut aside = Vec::new();
    for (kits, found) in beside_app.chain(beside_server) {
        if kits {
            sys::remove_user_tree(&found)?;
        } else {
            aside.push(set_aside(&found, p)?.display().to_string());
        }
    }
    if !aside.is_empty() {
        console::warn(&format!(
            "moved what is not the kit's where nothing runs it, because anyone could change this folder until now: {}. Look at it before you use it again.",
            ours::join_names(&aside, 20)
        ));
        left().aside.extend(aside);
    }
    if std::fs::read_dir(&server).is_ok_and(|mut d| d.next().is_none()) {
        sys::remove_user_file(&server)?; // (made again with the kit's: see sys::lock_tree)
    }
    Ok(())
}

/// `Move-Aside`: a file or folder in the install folder that is not the kit's, into its `set aside` folder by the same path
/// (with a number behind its name when that one is taken). Where it is now. The folder is locked, but a program may still
/// have something in it open from before: what moves is held, and where it goes is kept in place.
fn set_aside(item: &Path, install_dir: &Path) -> io::Result<PathBuf> {
    let named = |e: io::Error| {
        io::Error::new(
            e.kind(),
            format!("could not set {} aside (is it in use?): {e}", item.display()),
        )
    };
    let rel = item.strip_prefix(install_dir).map_err(io::Error::other)?;
    let to = install_dir.join(ours::SET_ASIDE).join(rel);
    let folder = to.parent().unwrap_or(install_dir);
    std::fs::create_dir_all(folder).map_err(named)?;
    let _in_place = sys::anchor(folder).map_err(named)?;
    let free = (1..)
        .map(|n| match n {
            1 => to.clone(),
            n => PathBuf::from(format!("{} ({n})", to.display())),
        })
        .find(|p| std::fs::symlink_metadata(p).is_err())
        .unwrap_or(to);
    sys::move_user_file(item, &free).map_err(named)?;
    Ok(free)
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

/// What the end of the install says of the player's things, by path: voice engines and folders that stayed behind in an
/// earlier install, and what was set aside.
struct Left {
    engines: Vec<String>,
    folders: Vec<String>,
    aside: Vec<String>,
}

static LEFT: std::sync::Mutex<Left> = std::sync::Mutex::new(Left {
    engines: Vec::new(),
    folders: Vec::new(),
    aside: Vec::new(),
});

fn left() -> std::sync::MutexGuard<'static, Left> {
    LEFT.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn engine_stays(path: &Path) {
    left().engines.push(path.display().to_string());
}

/// `Get-AddedEnginesNote`: what became of the player's voice engines, for the end of the install.
pub fn engines_note(install_dir: &Path) -> Option<String> {
    let here = engines(install_dir);
    rules::engines_note(&here.kept, &here.off, &left().engines)
}

/// `Get-EarlierLeftNote`: which earlier folders still have something of the player's.
pub fn earlier_note() -> Option<String> {
    rules::earlier_note(&left().folders)
}

/// `Get-MovedAsideNote`: what [`clear_open_code`] set aside, and where that is.
pub fn aside_note() -> Option<String> {
    rules::aside_note(&left().aside)
}

/// Whether [`protect_install_folder`] leaves the code (the venv, the kit's Python) in this install folder: only
/// administrators could change it.
pub fn code_is_kept(full: &str) -> bool {
    let p = Path::new(full);
    !lock_unfinished(full) && (sys::admin_only_acl(p) || (in_program_files(full) && sys::only_admins_change(p)))
}

/// `Remove-KitCode`: the code of earlier kits in the install folder, each only when it is the kit's: `install\`,
/// `server\` (only what a kit put there, by name: lexicon edits stay, the engines added by hand, not looked into, and any
/// other file, such as a copy of the lexicon), a `venv\` that is not kept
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
        let now = set_aside(&planted, p)?;
        console::warn(&format!(
            "moved {} to {}: it is not the kit's, and the Python in {full} would have followed it to another one",
            folder::PYTHON_HOME_FILE,
            now.display()
        ));
        left().aside.push(now.display().to_string());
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
            // (a server\ without it holds only what stays: a lock, or a run that stopped, has cleared it already)
            if dir != "server" {
                console::warn(&format!("leaving {}: it does not look like the kit's", path.display()));
            }
            continue;
        }
        if dir == "venv" && python::kept_venv(&path, pins) {
            console::line("keeping the Python environment (complete; nothing runs from it now)");
            continue;
        }
        if dir == "server" {
            let mut kept = Vec::new();
            for child in std::fs::read_dir(&path)?.flatten() {
                let name = child.file_name().to_string_lossy().into_owned();
                if ours::kit_server(&name) {
                    sys::remove_user_tree(&child.path())?;
                } else if !ours::server_kept(&name) {
                    kept.push(name);
                }
            }
            if !kept.is_empty() {
                console::line(&format!(
                    "keeping what is not the kit's in {}: {}",
                    path.display(),
                    kept.join(", ")
                ));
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
    #[cfg(feature = "test-hooks")]
    window_closed_at_the_second();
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

/// The keep-files checks close the window while the second thing moves (`KAFKA_APP_TEST_STOP_MOVE`).
#[cfg(feature = "test-hooks")]
fn window_closed_at_the_second() {
    static MOVES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let second = MOVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 1;
    if second && std::env::var_os("KAFKA_APP_TEST_STOP_MOVE").is_some() {
        std::process::exit(1);
    }
}

/// The new folder has this item of an earlier one too: what of the player's would be lost with the old one all the same (a
/// model an earlier update moved in part, a clip of theirs, lexicon edits). The kit's code does not count.
fn lost_with_old(rel: &str, from: &Path, to: &Path) -> Vec<PathBuf> {
    let (old, new) = (from.join(rel), to.join(rel));
    let folder = rel.starts_with(r"models\") || ["models", "piper", "refs", ours::SET_ASIDE].contains(&rel);
    if folder && old.is_dir() {
        return folder::lost_with(&old, &new, &sys::is_link);
    }
    let lost = match rel {
        r"server\lexicon.txt" => folder::lexicon_lost(from, to),
        // (any other file of theirs in server\, or one among the models)
        _ if folder || !folder::kept_items().contains(&rel) => !folder::same_file(&old, &new),
        _ => false,
    };
    if lost { vec![old] } else { Vec::new() }
}

fn same_drive(a: &Path, b: &Path) -> bool {
    let root = |p: &Path| folder::path_root(&p.display().to_string());
    root(a).eq_ignore_ascii_case(&root(b))
}

/// Whether an earlier install's things come along into `to` without a second copy: they are on the same disk.
pub fn moves_by_name(from: &str, to: &str) -> bool {
    folder::path_root(from).eq_ignore_ascii_case(&folder::path_root(to))
}

/// The Koaxia rename's migration (`Move-EarlierKitFolder`): an earlier install folder (one of [`earlier_kit_folders`]) into
/// this install's. Only a folder that is the kit's with no link on the way, into one the installer may install into.
///
/// - The new folder is not there: the whole folder is renamed (5 tries: the app's WebView2 helpers can hold it a moment),
///   when both are in Program Files on one drive. Not one with other things in it, unless it has the kit's own name.
/// - It is there: what it lacks of the kept items moves, the models and the engines added by hand one by one, and other
///   files in `server\`. Then what is left of the old folder goes: whole, or only the kit's own ([`remove_kit_parts`]) when
///   something in it is not the kit's. When something of the player's could not move, or the new folder has another one by
///   the same name, the old folder stays as it is, all of it is named, and the next install tries again ([`moved_from`]).
///
/// A folder that others could change is locked first, as an install folder is ([`protect_install_folder`]): its Python and
/// other code go, its engines are turned off, and nobody can put a link on the way while things move out. One that cannot
/// be locked stays whole. On a drive without permissions (exFAT) nothing can be locked, but no link can be made there
/// either: code stays there, the models come along.
///
/// The venv's `pyvenv.cfg`, the voice's COM class (only to a DLL that is there) and HKLM `InstallDir` then name the new
/// folder, so WoW's voice works even if the install stops later. Never throws; true when something moved.
pub fn move_earlier_folder(from: &str, to: &str) -> bool {
    match move_earlier(&folder::trim_dir(from), &folder::trim_dir(to)) {
        Ok(moved) => moved,
        Err(e) => {
            left().folders.push(folder::trim_dir(from));
            console::warn(&format!(
                "moving {from} to {to} stopped: {e} (what did not move stays there, and the next install tries again)"
            ));
            false
        }
    }
}

/// Takes hold of an earlier install folder until everything has moved out of it, and only then asks who could change it: so
/// the answer is about the folder that is held, whoever may rename one above it and put another in its place. One that others
/// could change is locked first ([`protect_install_folder`]). The hold, and whether nobody else can change the folder, which
/// on a drive without permissions is never so. An error is why the folder has to stay.
fn hold_earlier(src: &str) -> Result<(sys::Held, bool), String> {
    let pin = sys::pin_dir(Path::new(src))
        .map_err(|e| format!("it could not be held in place while things move out of it ({e})"))?;
    if code_is_kept(src) {
        return Ok((pin, true));
    }
    if !matches!(sys::drive_format(src).as_str(), "NTFS" | "ReFS") {
        return Ok((pin, false));
    }
    let (_, locked) = protect_install_folder(src)
        .map_err(|e| format!("others could change it, and it could not be locked first ({e})"))?;
    Ok((locked.unwrap_or(pin), true))
}

fn move_earlier(src: &str, dst: &str) -> io::Result<bool> {
    let (sp, dp) = (Path::new(src), Path::new(dst));
    // One folder by two paths (a drive made with subst, a short name), or one inside the other
    let (real_src, real_dst) = (sys::real_path_to_be(src), sys::real_path_to_be(dst));
    if !sp.is_dir() || folder::same_dir(src, dst) || folder::same_dir(&real_src, &real_dst) {
        return Ok(false);
    }
    let around = folder::is_within(&real_dst, &real_src);
    if !kit_folder(sp) {
        console::warn(&format!("leaving {src}: it does not look like the kit's"));
        return Ok(false);
    }
    let stays = |why: &str| {
        let real = Path::new(&real_src);
        let mut yours = ours::players_things(real, &sys::is_link);
        if copy_edited_lexicon(real, dst) {
            console::line(&format!("copied your lexicon.txt from {src} to {dst}"));
            yours.retain(|rel| rel != r"server\lexicon.txt");
        }
        let said = match yours.is_empty() {
            true => String::new(),
            false => format!(
                " Yours in it: {}. Copy over what you need.",
                ours::join_names(&yours, 40)
            ),
        };
        if !yours.is_empty() {
            left().folders.push(src.to_string());
        }
        console::warn(&format!("leaving {src}: {why}.{said}"));
        Ok(false)
    };
    if !sys::no_link_on_way(sp) {
        return stays("it is, or is inside, a link to another folder");
    }
    if let Some(problem) = install_folder_problem(dst) {
        return stays(&format!("the new folder {dst} {problem}"));
    }
    let (pin, trusted) = match hold_earlier(src) {
        Ok(held) => held,
        Err(why) => {
            if names_in(&sp.join(folder::ENGINES)).next().is_some() {
                engine_stays(&sp.join(folder::ENGINES));
            }
            return stays(&why);
        }
    };
    console::line(&format!(
        "moving the earlier install {src} to {dst} (voice models, voice engines added by hand, Python and lexicon kept)"
    ));
    let kits = folder::kits_name(src) || ours::others_inside(sp).is_empty();
    // (a folder that is held cannot be renamed: only where nobody else could take its place meanwhile)
    let stays_itself = trusted && sys::open_parent(src).is_none();
    let in_one_go = folder::whole_move_allowed(
        kits,
        dp.exists(),
        stays_itself,
        in_program_files(src),
        in_program_files(dst),
        src,
        dst,
    );
    let mut held = Some(pin);
    if in_one_go {
        held = None;
    }
    let whole = in_one_go && move_whole(sp, dp);
    let mut moved: Vec<String> = Vec::new();
    if whole {
        set_moved_from(src, false)?;
    } else {
        // The new folder is locked, and held where it is, before anything moves into it
        let (_, _new) = protect_install_folder(dst)?;
        if held.is_none() {
            held = Some(sys::pin_dir(sp)?);
        }
        // From here on it is the install folder, and every install looks into the old one until there is nothing more in it
        // to move: also when this one stops part way (a copy to another drive takes minutes), whichever folder the next is
        // given. The DLL marks it as the kit's; the one in the old folder stays for WoW until then
        if !kit_folder(dp) && sp.join(BRIDGE).is_file() {
            sys::copy_file(&sp.join(BRIDGE), &dp.join(BRIDGE))?;
        }
        set_moved_from(src, true)?;
        crate::win::settings::write_string(sys::HKLM, SETTINGS_KEY, "InstallDir", dst)?;
        let not_moved;
        (moved, not_moved) = move_items(sp, dp, trusted);
        if !moved.is_empty() {
            console::line(&format!("moved {} from {src} to {dst}", moved.join(", ")));
        }
        if moved.iter().any(|m| m == ours::SET_ASIDE) {
            for path in &mut left().aside {
                if let Some(rest) = rules::under_dir(path, src) {
                    *path = format!("{dst}{rest}");
                }
            }
        }
        if not_moved.is_empty() {
            set_moved_from(src, false)?;
            clear_earlier(sp, dp, around, held);
        } else {
            left().folders.push(src.to_string());
            console::warn(&format!(
                "{src} stays, with what did not move: {}. The next install tries again; copy over what you need until then.",
                ours::join_names(&not_moved, 40)
            ));
        }
    }
    // The venv names the folder it was made in, and the kit's Python it was made from (only a venv that moved)
    if whole || moved.iter().any(|m| m == "venv") {
        let cfg = dp.join(r"venv\pyvenv.cfg");
        if let Ok(text) = std::fs::read_to_string(&cfg)
            && let Some(new) = rules::rewrite_venv_cfg(&text, src, dst)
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
    let here = engines(dp);
    for (names, file) in [
        (here.kept, folder::ENGINE_FILE.to_string()),
        (here.off, folder::engine_off_name(|_| false)),
    ] {
        for name in names {
            let file = dp.join(folder::ENGINES).join(&name).join(&file);
            if std::fs::read_to_string(&file).is_ok_and(|text| rules::names_folder(&text, src)) {
                console::warn(&format!(
                    "the voice engine {name} names the folder that moved: in {}, change {src} to {dst}",
                    file.display()
                ));
            }
        }
    }
    // The voice's COM class at the bridge DLL in the new folder, now (step 5 writes it again)
    if let Some(dll) = registered_dll() {
        let new_exists = rules::under_dir(&dll, src).is_some_and(|rest| Path::new(&format!("{dst}{rest}")).is_file());
        if let Some(new_dll) = folder::com_repoint(&dll, src, dst, new_exists, Path::new(&dll).is_file()) {
            let key = format!(r"SOFTWARE\Classes\CLSID\{CLSID}\InprocServer32");
            if crate::win::settings::write_string(sys::HKLM, &key, "", &new_dll).is_ok() {
                console::line(&format!("the voice's engine is now {new_dll}"));
            }
        }
    }
    // Where the kit is installed, now (step 5 writes it again)
    if sys::key_exists(sys::HKLM, SETTINGS_KEY) {
        let _ = crate::win::settings::write_string(sys::HKLM, SETTINGS_KEY, "InstallDir", dst);
    }
    Ok(whole || !moved.is_empty())
}

/// `Copy-EditedLexicon`: the player's word list out of an earlier folder that nothing may move from (others can change it, or
/// a link leads to it), into the install folder `to` that has none. It is only text, and is read through a handle, so nobody
/// can put a link to another file in its place. Whether it came along.
fn copy_edited_lexicon(from: &Path, to: &str) -> bool {
    const MOST: u64 = 1 << 20;
    let there = Path::new(to).join("server");
    let target = there.join("lexicon.txt");
    if std::fs::symlink_metadata(&target).is_ok() || !ours::lexicon_edited(from) {
        return false;
    }
    let text = sys::read_user_file(&from.join("server").join("lexicon.txt"), MOST + 1).unwrap_or_default();
    if text.is_empty() || text.len() as u64 > MOST || text.contains(&0) {
        return false;
    }
    let copied = protect_install_folder(to).and_then(|(_, _held)| {
        std::fs::create_dir_all(&there)?;
        std::fs::write(&target, &text)
    });
    copied.is_ok()
}

/// Renames an earlier install's folder into the new one's place. False when something held it all along.
fn move_whole(from: &Path, to: &Path) -> bool {
    if let Some(parent) = to.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut why = String::new();
    for _ in 0..5 {
        match std::fs::rename(from, to) {
            Ok(()) => {
                console::line(&format!("moved {} to {} in one go", from.display(), to.display()));
                return true;
            }
            Err(e) => {
                why = e.to_string();
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
    }
    console::line(&format!(
        "{} cannot move in one go ({why}): moving what is kept, one by one",
        from.display()
    ));
    false
}

/// What the new folder `to` lacks of what an install keeps, out of the earlier one: what moved, and what of the player's did
/// not (by its path). `trusted`: only administrators can change the earlier folder (now).
fn move_items(from: &Path, to: &Path, trusted: bool) -> (Vec<String>, Vec<String>) {
    let (mut moved, mut not_moved) = (Vec::new(), Vec::new());
    let mut items: Vec<String> = Vec::new();
    // (python\ beside other programs' things may be theirs)
    let code_moves = |rel: &str| trusted && (rel != "python" || ours::kits_python(from));
    for rel in folder::kept_items() {
        if rel == "models"
            && to.join(rel).is_dir()
            && sys::no_link_on_way(&to.join(rel))
            && !sys::is_link(&from.join(rel))
        {
            items.extend(names_in(&from.join(rel)).map(|name| format!(r"{rel}\{name}")));
        } else if !matches!(rel, "venv" | "python") || code_moves(rel) {
            items.push(rel.to_string());
        } else if from.join(rel).exists() {
            let why = match trusted {
                true => "it is not the one the kit's environment was made from",
                false => "users could change it there, so it is made again",
            };
            console::line(&format!("not moving {}: {why}", from.join(rel).display()));
        }
    }
    items.extend(ours::extras_inside(from, "server", &sys::is_link));
    let engines = folder::ENGINES;
    items.extend(names_in(&from.join(engines)).map(|name| format!(r"{engines}\{name}")));
    for rel in items {
        let (item, target) = (from.join(&rel), to.join(&rel));
        if std::fs::symlink_metadata(&item).is_err() {
            continue;
        }
        let engine = rel.starts_with(engines);
        let yours = |why: &str| console::warn(&format!("not moving {}: {why}", item.display()));
        let through = |p: &Path| p.parent().is_some_and(|up| !sys::no_link_on_way(up));
        // What runs with the server stays where users can change it
        let runs = engine || !folder::kept_items().contains(&rel.as_str()) && !rel.starts_with(r"models\");
        if !trusted && runs {
            if engine {
                yours(
                    "users could change that folder, and a voice engine's code runs with the TTS server. To use it, look through its files and copy its folder over (as administrator)",
                );
            }
        } else if std::fs::symlink_metadata(&target).is_ok() {
            if engine {
                yours("the new folder has one of that name already, and neither replaces the other");
            } else if !sys::no_link_on_way(&target) {
                // It may lead back to this very item: it is no copy of it
                yours(&format!("{} is, or is reached through, a link", target.display()));
            } else {
                if rel.starts_with(r"models\") {
                    console::line(&format!("comparing the two copies of {rel}"));
                }
                not_moved.extend(lost_with_old(&rel, from, to).iter().map(|p| p.display().to_string()));
                continue;
            }
        } else if through(&item) || through(&target) {
            yours("a folder on the way is a link");
        } else if move_item(&item, &target) {
            moved.push(rel);
            continue;
        }
        if engine {
            engine_stays(&item);
        }
        not_moved.push(item.display().to_string());
    }
    (moved, not_moved)
}

/// What is left of an earlier install (its old code, the old exe, models the new folder has too) goes: whole, or only the
/// kit's own when something in it is not the kit's, or the new install is in it (`around`).
fn clear_earlier(from: &Path, to: &Path, around: bool, held: Option<sys::Held>) {
    let others = [
        ours::others_inside(from),
        ours::extras_inside(from, "assets", &sys::is_link),
    ]
    .concat();
    let name = from.display();
    if !around && others.is_empty() {
        let gone = match held {
            Some(held) => sys::remove_pinned(from, held),
            None => sys::remove_user_tree(from),
        };
        match gone {
            Ok(()) => console::line(&format!("removed what was left of {name}")),
            Err(e) => console::warn(&format!(
                "could not remove what is left of {name}: {e}. Delete it by hand once the install has finished."
            )),
        }
        return;
    }
    remove_kit_parts(from, held);
    // (the new install itself is in there when the player chose a folder inside the old one)
    let inside = |rel: &String| {
        let there = ours::under(from, rel).display().to_string();
        !folder::is_within(&to.display().to_string(), &there)
    };
    let stays: Vec<String> = ours::contents(from, &sys::is_link).into_iter().filter(inside).collect();
    let said = match stays.is_empty() {
        true => String::new(),
        false => format!(" What is not the kit's stays there: {}", ours::join_names(&stays, 40)),
    };
    console::line(&format!("removed the earlier kit from {name}.{said}"));
}

/// `Remove-KitParts`: the kit's own out of an install folder that stays, each thing by its name and only when it is the
/// kit's; then the folders that are empty by then, the install folder among them (never a drive's root). Each goes by a
/// handle that was checked first, so nothing is reached through a link. What is in use stays, and is named; whether all of it
/// went.
pub fn remove_kit_parts(folder: &Path, held: Option<sys::Held>) -> bool {
    let in_use: Vec<String> = ours::kit_parts(folder, &sys::is_link)
        .into_iter()
        .filter(|part| sys::remove_user_tree(part).is_err())
        .map(|part| part.display().to_string())
        .collect();
    if !in_use.is_empty() {
        console::warn(&format!(
            "still in use, and left: {}. Delete it by hand once nothing uses it.",
            ours::join_names(&in_use, 20)
        ));
    }
    for dir in ours::EMPTIED {
        let dir = ours::under(folder, dir);
        if dir.is_dir() && !sys::is_link(&dir) {
            let _ = sys::remove_user_file(&dir); // (only an empty one goes)
        }
    }
    drop(held);
    if !folder::is_drive_root(&folder.display().to_string()) {
        let _ = sys::remove_user_file(folder);
    }
    in_use.is_empty()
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
    set_moved_from(install_dir, false)?; // (an earlier one that is the install folder again)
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
    let shortcuts = remove_kit_shortcuts(user, entry, true);
    if shortcuts > 0 {
        console::line(&format!("removed {shortcuts} shortcut(s) of earlier kits"));
    }
    clear_quit_flag_and_tries(user);
    remove_kit_code(install_dir, pins)?;
    // An install the tasks ran from that nothing else knows of (the ones that moved have been spoken of already)
    let mut known: Vec<String> = earlier.to_vec();
    for d in task_dirs {
        let d = folder::trim_dir(d);
        // The server's task runs in the install's own server folder
        let top = match d.rsplit_once('\\') {
            Some((up, leaf)) if leaf.eq_ignore_ascii_case("server") => up.to_string(),
            _ => d,
        };
        let said = folder::is_within(&top, install_dir) || known.iter().any(|k| folder::same_dir(k, &top));
        if said || !kit_folder(Path::new(&top)) {
            continue;
        }
        let yours = ours::players_things(Path::new(&top), &sys::is_link);
        let mut what = format!("an earlier kit ran from {top}: nothing runs it now, and it stays there.");
        if !yours.is_empty() {
            what += &format!(
                " Yours in it: {}. Copy over what you need.",
                ours::join_names(&yours, 40)
            );
            left().folders.push(top.clone());
        }
        console::warn(&what);
        known.push(top);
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

    /// A folder of its own for one test, by its long name (a short one on the way is no place Windows gives back).
    fn scratch(name: &str) -> PathBuf {
        let dir = sys::long_path(&std::env::temp_dir()).join(format!("kafka-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(file: PathBuf, text: &str) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn text(file: PathBuf) -> String {
        std::fs::read_to_string(file).unwrap_or_else(|_| "(not there)".into())
    }

    /// `Protect-InstallFolder` once the folder is locked: the kit's own code goes, anybody else's is set aside, what is the
    /// player's stays where it is, and WoW keeps its voice.
    #[test]
    fn code_others_left_is_set_aside_and_what_is_the_players_stays() {
        let dir = scratch("open-code");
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
            r"doctor.ps1",
            r"server\kafka_server.py",
            r"server\kafkatts\httpd.py",
        ];
        let aside = [
            r"version.dll",
            r"pyvenv.cfg",
            r"server\argparse.py",
            r"server\notes.txt",
            r"server\old lexicons\2025.txt",
        ];
        for file in stays.iter().chain(&goes).chain(&aside) {
            put(dir.join(file), file);
        }
        clear_open_code(&dir).unwrap();
        for file in stays {
            assert!(dir.join(file).is_file(), "{file} is gone");
        }
        for file in goes.iter().chain(&aside) {
            assert!(!dir.join(file).exists(), "{file} is still there");
        }
        let there = dir.join(ours::SET_ASIDE);
        for file in aside {
            assert_eq!(text(there.join(file)), file, "whole, by the same path");
        }
        assert!(goes.iter().all(|file| !there.join(file).exists()));
        assert!(!dir.join(r"server\kafkatts").exists());
        let said = aside_note().unwrap();
        assert!(said.contains("version.dll") && said.contains(ours::SET_ASIDE), "{said}");
        // A second one by the same name replaces neither, and nothing of the moves is left there
        put(dir.join("version.dll"), "another");
        clear_open_code(&dir).unwrap();
        assert_eq!(text(there.join("version.dll")), "version.dll");
        assert_eq!(text(there.join("version.dll (2)")), "another");
        assert!(names_in(&there).all(|name| !name.starts_with('~')));
        // With nothing of the player's in it, an empty server folder goes too
        std::fs::remove_dir_all(dir.join("server")).unwrap();
        std::fs::create_dir(dir.join("server")).unwrap();
        clear_open_code(&dir).unwrap();
        assert!(!dir.join("server").exists());
        clear_open_code(&dir.join("nothing here")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_drives_root_is_refused_without_looking_through_the_drive() {
        let begun = std::time::Instant::now();
        let why = install_folder_problem(&folder::path_root(&sys::windows_dir())).unwrap();
        assert!(why.contains("a drive's root"), "{why}");
        assert!(begun.elapsed().as_secs() < 20, "{:?}", begun.elapsed());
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
        assert!(
            dir.join(ours::SET_ASIDE).join("pyvenv.cfg").is_file(),
            "no Python is in there"
        );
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
        // Too fast for that once: again
        let ended = (0..5).any(|_| {
            let _ = std::fs::remove_dir_all(&to);
            let done = AtomicBool::new(false);
            std::thread::scope(|s| {
                let ender = s.spawn(|| {
                    while !done.load(Ordering::Relaxed) {
                        let copying = to.join(weights).exists();
                        let robocopy = |p: &process::ProcessEntry| p.name.eq_ignore_ascii_case("robocopy.exe");
                        if copying && let Some(p) = process::list().into_iter().find(robocopy) {
                            return process::terminate(p.pid);
                        }
                    }
                    false
                });
                let said = copy_whole(&from, &to);
                done.store(true, Ordering::Relaxed);
                let ended = ender.join().unwrap();
                assert!(
                    !ended || said.is_err(),
                    "robocopy was ended, and its copy counts as whole"
                );
                ended
            })
        });
        assert!(ended, "robocopy was never ended part way");
        let _ = std::fs::remove_dir_all(&to);
        copy_whole(&from, &to).unwrap();
        assert!(std::fs::read(from.join(weights)).unwrap() == std::fs::read(to.join(weights)).unwrap());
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
        let root = scratch("lost-with");
        let (old, new) = (root.join("old"), root.join("new"));
        for dir in [&old, &new] {
            put(dir.join(r"models\m\weights.bin"), "whole");
            put(dir.join(r"refs\kafka_ref_clean.wav"), "the kit's");
            put(dir.join(r"python\python.exe"), "the kit's");
            put(dir.join(r"server\lexicon.txt"), "mine");
            put(dir.join(r"server\lexicon - Copy.txt"), "mine");
        }
        let items = [
            r"models\m",
            "refs",
            "python",
            r"server\lexicon.txt",
            r"server\lexicon - Copy.txt",
        ];
        let lost = |rel: &str| lost_with_old(rel, &old, &new);
        assert!(items.map(lost).iter().all(Vec::is_empty));
        put(new.join(r"models\m\weights.bin"), "wh\0\0\0"); // cut short: as large as it will be
        put(old.join(r"refs\my clip.wav"), "mine");
        put(old.join(r"python\extra.py"), "code is the kit's");
        put(old.join(r"server\lexicon.txt"), "edited since");
        put(new.join(r"server\lexicon - Copy.txt"), "another");
        assert_eq!(
            items.map(lost),
            [
                vec![old.join(r"models\m\weights.bin")],
                vec![old.join(r"refs\my clip.wav")],
                Vec::new(),
                vec![old.join(r"server\lexicon.txt")],
                vec![old.join(r"server\lexicon - Copy.txt")],
            ]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// An install as a kit leaves it, small, and what a player may have in one.
    fn an_install(dir: &Path) {
        for file in [
            "kafka_sapi.dll",
            "Koaxia TTS.exe",
            "doctor.ps1",
            "kit-version.txt",
            r"server\kafka_server.py",
            r"server\lexicon.default.txt",
            r"models\Qwen--Qwen3-TTS-12Hz-1.7B-Base\model.safetensors",
            r"piper\en_US-kafka-medium.onnx",
            r"refs\kafka_ref_clean.wav",
            r"assets\fonts\Geist-Regular.ttf",
            r"python\python.exe",
            r"venv\Scripts\python.exe",
        ] {
            put(dir.join(file), "the kit's");
        }
        let home = dir.join("python").display().to_string();
        put(dir.join(r"venv\pyvenv.cfg"), &format!("home = {home}"));
        for mine in MINE {
            put(dir.join(mine), mine);
        }
    }

    const MINE: [&str; 5] = [
        r"models\My--Voice\model.safetensors",
        r"refs\mine.wav",
        r"server\lexicon.txt",
        r"server\lexicon - Copy.txt",
        r"server\engines\mine\engine.json",
    ];

    /// Out of a game's folder: the kit goes, by its names, and the game and the player's things stay.
    #[test]
    fn a_folder_with_other_things_in_it_keeps_them() {
        let root = scratch("kit-parts");
        let game = root.join("Some [Game]");
        an_install(&game);
        let theirs = ["Game.exe", r"Data\maps.bin", r"assets\of the game.png"];
        for file in theirs {
            put(game.join(file), "the game");
        }
        let held = sys::pin_dir(&game).unwrap();
        assert!(remove_kit_parts(&game, Some(held)));
        let mut left: Vec<String> = sys::tree_sizes(&game).into_iter().map(|(file, _)| file).collect();
        let mut wanted: Vec<String> = theirs.iter().chain(&MINE).map(|f| f.to_string()).collect();
        left.sort();
        wanted.sort();
        assert_eq!(left, wanted);
        assert!(!game.join("venv").exists() && !game.join(r"assets\fonts").exists());
        // With nothing else in it, the folder itself goes too
        let plain = root.join("Plain");
        an_install(&plain);
        for mine in MINE {
            std::fs::remove_file(plain.join(mine)).unwrap();
        }
        std::fs::remove_dir_all(plain.join(r"server\engines")).unwrap();
        std::fs::remove_dir_all(plain.join(r"models\My--Voice")).unwrap();
        assert!(remove_kit_parts(&plain, None));
        assert!(!plain.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// What an update takes out of an earlier install, and what it names because it did not.
    #[test]
    fn all_of_the_players_things_move_and_what_does_not_is_named() {
        let root = scratch("move-items");
        let (old, new) = (root.join("old"), root.join("new"));
        an_install(&old);
        std::fs::create_dir(&new).unwrap();
        let (moved, stayed) = move_items(&old, &new, true);
        assert!(stayed.is_empty(), "{stayed:?}");
        assert!(
            moved.contains(&"venv".to_string()) && moved.contains(&"python".into()),
            "{moved:?}"
        );
        for mine in MINE {
            assert_eq!(text(new.join(mine)), mine);
            assert!(!old.join(mine).exists());
        }
        assert!(
            !new.join("doctor.ps1").exists() && old.join("doctor.ps1").is_file(),
            "code is not kept"
        );
        // The new one has all of it by now, one thing with something else in it
        an_install(&old);
        put(new.join(r"refs\mine.wav"), "another");
        put(old.join(r"models\Another--one\w.bin"), "whole");
        let (moved, stayed) = move_items(&old, &new, true);
        assert_eq!(moved, vec![r"models\Another--one".to_string()]);
        let paths = |rels: &[&str]| {
            rels.iter()
                .map(|r| old.join(r).display().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            stayed,
            paths(&[r"refs\mine.wav", r"server\engines\mine"]),
            "neither engine replaces the other"
        );
        // Users can change the old one, and it cannot be locked: no code comes out of it
        let next = root.join("next");
        std::fs::create_dir(&next).unwrap();
        let (moved, stayed) = move_items(&old, &next, false);
        assert!(!moved.iter().any(|m| m == "venv" || m == "python"), "{moved:?}");
        assert_eq!(stayed, paths(&[r"server\lexicon - Copy.txt", r"server\engines\mine"]));
        assert_eq!(text(next.join(r"models\My--Voice\model.safetensors")), MINE[0]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Whoever can change the folder above an earlier install can put another in its place at any moment: what the installer
    /// believes of it is what it holds. (Asked before it was held, the folder swapped in was believed after some tries.)
    #[test]
    fn an_earlier_folder_swapped_for_another_is_never_believed() {
        use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
        if !super::super::run::is_admin() {
            return; // (only an administrator can make a folder that nobody else can change)
        }
        sys::files_belong_to_administrators();
        let root = scratch("swapped");
        let (src, ours, theirs) = (root.join("KafkaTTS"), root.join("ours"), root.join("theirs"));
        sys::create_admin_only_dir(&src).unwrap();
        put(src.join("kit-version.txt"), "ours");
        put(theirs.join("kit-version.txt"), "theirs"); // (in a user's own %TEMP%: theirs to change)
        let (done, swaps, believed) = (AtomicBool::new(false), AtomicU32::new(0), AtomicU32::new(0));
        std::thread::scope(|s| {
            s.spawn(|| {
                let rename = |from: &Path, to: &Path| {
                    while std::fs::rename(from, to).is_err() && !done.load(Relaxed) {
                        std::hint::spin_loop(); // (it is held just now)
                    }
                };
                while !done.load(Relaxed) {
                    rename(&src, &ours);
                    rename(&theirs, &src);
                    rename(&src, &theirs);
                    rename(&ours, &src);
                    swaps.fetch_add(1, Relaxed);
                }
            });
            let begun = std::time::Instant::now();
            let mut held = Vec::new();
            while begun.elapsed().as_secs() < 5 {
                if let Ok((_hold, trusted)) = hold_earlier(&src.display().to_string()) {
                    believed.fetch_add(1, Relaxed);
                    held.push((trusted, text(src.join("kit-version.txt"))));
                }
            }
            done.store(true, Relaxed);
            held.retain(|(trusted, whose)| !trusted || whose != "ours");
            assert!(held.is_empty(), "{held:?}");
        });
        let (swaps, believed) = (swaps.into_inner(), believed.into_inner());
        assert!(swaps > 20 && believed > 20, "{swaps} swaps, {believed} times ours");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A link in the new folder may lead back into the old one: with that gone, nothing would be left.
    #[test]
    fn a_link_to_the_old_folder_is_no_copy_of_it() {
        let root = scratch("link-back");
        let (old, new) = (root.join("old"), root.join("new"));
        an_install(&old);
        std::fs::create_dir(&new).unwrap();
        let junction = |link: PathBuf, to: PathBuf| {
            let made = std::process::Command::new("cmd.exe")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(&link)
                .arg(to)
                .output();
            made.is_ok_and(|o| o.status.success()) && sys::is_link(&link)
        };
        if !junction(new.join("models"), old.join("models")) {
            return; // (only Wine cannot make one: sys::tests)
        }
        assert!(junction(new.join("refs"), old.join("refs")));
        let (moved, stayed) = move_items(&old, &new, true);
        assert!(
            !moved.iter().any(|m| m.starts_with("models") || m == "refs"),
            "{moved:?}"
        );
        for dir in ["models", "refs"] {
            assert!(stayed.contains(&old.join(dir).display().to_string()), "{stayed:?}");
        }
        assert_eq!(text(old.join(MINE[0])), MINE[0]);
        // One model that is a link
        std::fs::remove_dir(new.join("models")).unwrap();
        std::fs::create_dir(new.join("models")).unwrap();
        assert!(junction(new.join(r"models\My--Voice"), old.join(r"models\My--Voice")));
        let (_, stayed) = move_items(&old, &new, true);
        assert!(
            stayed.contains(&old.join(r"models\My--Voice").display().to_string()),
            "{stayed:?}"
        );
        assert_eq!(text(old.join(MINE[0])), MINE[0]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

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
use super::sys::InUse;
use super::{com, procs, python, setup, sys};
use crate::install::folder::{self, FolderFacts};
use crate::install::names::*;
use crate::install::ours::{self, Kit, Theirs};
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
pub(super) fn data_dirs(user: &str) -> Vec<PathBuf> {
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

/// `Get-KitShortcutFolders`: the Start menu and desktop folders a kit's shortcuts can be in (the PC's, this account's and the
/// player's), a Start menu one also with the kit's folder in it, new and old names. On a desktop no kit made such a folder: one
/// by its name there is the player's.
pub fn shortcut_folders(user: &str) -> Vec<PathBuf> {
    let menus = [FOLDERID_CommonPrograms, FOLDERID_Programs]
        .iter()
        .filter_map(|id| sys::known_folder(id).ok().map(PathBuf::from));
    let theirs = profile_dir(user).map(|p| p.join(r"AppData\Roaming\Microsoft\Windows\Start Menu\Programs"));
    let kits = [START_MENU_FOLDER].into_iter().chain(LEGACY_START_MENU_FOLDERS);
    let in_menus = menus
        .chain(theirs)
        .flat_map(|menu| std::iter::once(menu.clone()).chain(kits.clone().map(move |kit| menu.join(kit))));
    one_of_each(in_menus.chain(desktop_folders(user)))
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
            let _ = sys::remove_user_file(&sys::new_beside(&lnk)); // (an install that was ended while it made one)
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
/// the Start menu: one that has an earlier name, or leads to a kit in another folder than `install_dir`, becomes a copy of the
/// new one, and so does an empty one, which install.ps1 left when it was closed while it wrote it. Any other stays as it is: one
/// that says nothing of a kit's program is something else of the player's, and so is one by today's name in the way.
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
            let read = |file: &Path| sys::read_user_file(file, 64 * 1024).unwrap_or_default();
            let (said, there) = (read(&lnk), read(&place));
            let empty = !sys::is_link(&lnk) && std::fs::metadata(&lnk).is_ok_and(|file| file.len() == 0);
            if !(empty || rules::names_a_kit(&said)) || (!there.is_empty() && !rules::names_a_kit(&there)) {
                continue;
            }
            let target = target.display().to_string();
            if !rules::shortcut_names(&there, &target, &sys::in_code_page(&target, sys::ANSI)) {
                if let Err(e) = sys::write_user_file(&place, &new) {
                    console::warn(&format!(
                        "could not update your desktop shortcut {}: {e}",
                        place.display()
                    ));
                    continue;
                }
                console::line(&format!(
                    "your desktop shortcut leads to {} now: {}",
                    install_dir.display(),
                    place.display()
                ));
            }
            if !name.eq_ignore_ascii_case(today) {
                let _ = sys::remove_user_file(&lnk);
            }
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

/// `Save-StartWithWindows`: the answer [`start_with_windows`] gives while an install has the app's logon task taken away. Not on
/// a first install: it has none to keep.
pub fn save_start_with_windows(on: bool) -> io::Result<()> {
    if !sys::key_exists(sys::HKLM, SETTINGS_KEY) {
        return Ok(());
    }
    let said = if on { "on" } else { "off" };
    crate::win::settings::write_string(sys::HKLM, SETTINGS_KEY, START_VALUE, said)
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

/// `Set-MovedFrom`: whether there is something left in an earlier folder, for the next install to look for.
pub fn set_moved_from(folder: &str, something_left: bool) -> io::Result<()> {
    let mut folders = moved_from();
    let before = folders.len();
    folders.retain(|f| !folder::same_dir(f, folder));
    if something_left == (folders.len() < before) {
        return Ok(());
    }
    if something_left {
        folders.push(folder::trim_dir(folder));
    }
    if folders.is_empty() {
        return sys::delete_value(sys::HKLM, SETTINGS_KEY, "MovedFrom");
    }
    crate::win::settings::write_strings(sys::HKLM, SETTINGS_KEY, "MovedFrom", &folders)
}

/// `Save-MoveOrder`: the earlier folders are all remembered before the first one moves, in the order they move in: one around
/// another is known only through that one, and a run that stops must not have an older one's things go first. (With no install in
/// HKLM there is only the usual folder, which is looked into anyway.)
pub fn save_move_order(earlier: &[String]) -> io::Result<()> {
    if earlier.is_empty() || !sys::key_exists(sys::HKLM, SETTINGS_KEY) {
        return Ok(());
    }
    let mut folders: Vec<String> = Vec::new();
    for f in earlier.iter().cloned().chain(moved_from()) {
        if !folders.iter().any(|known| folder::same_dir(known, &f)) {
            folders.push(folder::trim_dir(&f));
        }
    }
    crate::win::settings::write_strings(sys::HKLM, SETTINGS_KEY, "MovedFrom", &folders)?;
    sys::flush_key(SETTINGS_KEY);
    Ok(())
}

/// `Save-InstallElsewhere`: an earlier install on a drive that is not plugged in: this one takes its place in HKLM, and an
/// update looks into it later.
pub fn save_install_elsewhere() -> io::Result<()> {
    let Some(registered) = registered_dir().map(|r| folder::trim_dir(&r)) else {
        return Ok(());
    };
    let root = folder::path_root(&registered);
    if !root.ends_with(r":\") || folder::is_drive_root(&registered) || sys::drive_there(&root) {
        return Ok(());
    }
    left().folders.push(registered.clone());
    console::warn(&format!(
        "the earlier install is in {registered}, on a drive that is not there now. An update looks into it once the drive is back."
    ));
    set_moved_from(&registered, true)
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
fn folder_facts(full: &str) -> FolderFacts {
    let p = Path::new(full);
    // The nearest folder there is, when it is still to be made
    let there = std::iter::once(full.to_string())
        .chain(folder::ancestors(full))
        .find(|d| Path::new(d).exists());
    let in_pf = in_program_files(full) && there.is_some_and(|d| sys::only_admins_change(Path::new(&d)));
    let exists = p.is_dir();
    let registered = registered_dir();
    let mut f = FolderFacts {
        link_on_way: !sys::no_link_on_way(p),
        in_program_files: in_pf,
        registered: registered.as_deref().is_some_and(|d| folder::same_dir(d, full)),
        known: registered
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
        f.kit_marks = kit_folder(p);
        f.left = kit_has_left(p);
        if f.left {
            f.not_kept = ours::others_inside(p);
            f.not_kept.retain(|name| !name.eq_ignore_ascii_case(ours::SET_ASIDE));
            f.not_kept.extend(theirs(p).venv.then(|| "venv".into()));
        } else if !f.kit_marks {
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

/// Whether the kit has left a folder that is still remembered (`MovedFrom`), but for a file that was in use and what marks it: its
/// server is gone. (That goes first when a folder is being locked, too: the kit has not left that one yet.)
fn kit_has_left(p: &Path) -> bool {
    let full = p.display().to_string();
    kit_folder(p)
        && !p.join(r"server\kafka_server.py").is_file()
        && moved_from().iter().any(|d| folder::same_dir(d, &full))
        && !lock_unfinished(&full)
}

/// What an install needs on its disk, and what comes free there before it does.
pub struct Room {
    pub needs_gb: u64,
    /// The bytes of half copies ([`ours::half_copies`]), which go before anything big comes.
    pub comes_free: u64,
}

/// `Get-RoomFor`: the room for an install into `install_dir`. The kit's voice model needs none when it is in there, or comes from an
/// `earlier` folder on the same disk: the first that has it, in the order they move in. Nor does the Python environment for a
/// `fast` update, which keeps it.
pub fn room_for(install_dir: &str, earlier: &[String], fast: bool) -> Room {
    let to = Path::new(install_dir);
    let in_place = |has: &dyn Fn(&Path) -> bool| {
        let mut folders = std::iter::once(to).chain(earlier.iter().map(Path::new));
        folders.find(|d| has(d)).is_some_and(|d| same_drive(d, to))
    };
    let model = in_place(&|d| kit_weights(d).exists());
    let halves = ours::half_copies(to, &sys::is_link);
    Room {
        needs_gb: rules::install_needs_gb(model, fast && in_place(&whole_environment)),
        comes_free: halves.iter().map(|half| size(half)).sum(),
    }
}

/// The bytes in a file, or in all files in a folder.
fn size(path: &Path) -> u64 {
    match path.is_dir() {
        true => sys::tree_sizes(path).iter().map(|(_, size)| size).sum(),
        false => std::fs::metadata(path).map_or(0, |file| file.len()),
    }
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
/// have changed what is in it: its `venv\` and `python\` go (another program's are set aside, [`theirs`]), and links in it go as
/// links ([`sys::lock_tree`]); code that has the name of the kit's own goes, any other is set aside ([`clear_open_code`]), and so
/// is every file with a second name elsewhere; and engines added by hand are turned off. Nothing else in it is deleted before this
/// has run. An error leaves the [`locking`] value: the next run starts again.
pub fn protect_install_folder(full: &str) -> io::Result<(Protected, sys::Held)> {
    protect(full, false)
}

/// A native upgrade may never clear an existing runtime to fix permissions.
/// Check again after acquiring the directory, before changing any ACLs.
pub fn protect_native_folder(full: &str) -> io::Result<(Protected, sys::Held)> {
    protect(full, true)
}

fn protect(full: &str, native: bool) -> io::Result<(Protected, sys::Held)> {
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
        return Ok((what, pin));
    }
    if native && std::fs::read_dir(p)?.next().is_some() {
        return Err(io::Error::other(
            "The existing folder is not protected. Choose an empty folder under Program Files.",
        ));
    }
    crate::win::settings::write_dword(sys::HKLM, SETTINGS_KEY, &locking(full), 1)?;
    sys::flush_key(SETTINGS_KEY);
    let _all = sys::EveryFile::open();
    let theirs = theirs(p);
    sys::lock_folder(p)?;
    // Its Python goes now: no whole kit any more. And with a file in it that nobody else can delete, it stays a folder: an
    // empty one can be turned into a link by who has it open from before
    mark_unfinished(p, None)?;
    sys::is_in_place(&p.join("kit-version.txt"))?;
    // (the environment says whose the Python is: it goes after that)
    let code = [(p.join("python"), theirs.python), (p.join("venv"), theirs.venv)];
    for (kits, _) in code.iter().filter(|(path, theirs)| !theirs && path.is_dir()) {
        sys::remove_tree(kits)?;
    }
    let mut second_names = Vec::new();
    sys::lock_tree(p, &mut |path, how| match how {
        sys::Away::Link => console::warn(&format!(
            "removed {}: a link made while anyone could change the folder",
            path.display()
        )),
        sys::Away::SecondName => second_names.push(path.to_path_buf()),
    })
    .map_err(|e| {
        let what = "the install folder could not be locked for everyone but administrators";
        io::Error::other(format!("{what} ({e}): close what uses it and run the install again"))
    })?;
    for (theirs, _) in code.iter().filter(|(path, theirs)| *theirs && path.is_dir()) {
        let why = "it may be another program's, and anyone could change this folder until now";
        set_aside(theirs, p, why)?;
    }
    clear_open_code(p)?;
    set_files_aside(p)?;
    set_second_names_aside(p, &second_names)?;
    turn_off_engines(p)?; // last, when nobody else can turn one on again
    sys::delete_value(sys::HKLM, SETTINGS_KEY, &locking(full))?;
    Ok((Protected::Changed, pin))
}

/// From here on no whole kit is in the folder: whatever stops the install leaves this, and the app offers `kit` again, or a
/// newer one (`version::UNFINISHED`). Put in the old one's place, never written through a link others may have left there.
pub fn mark_unfinished(install_dir: &Path, kit: Option<&str>) -> io::Result<()> {
    let of = kit.and_then(|tag| tag.lines().next()).unwrap_or_default().trim();
    let text = format!("{}\r\n{of}\r\n", crate::version::UNFINISHED);
    sys::write_file(&install_dir.join("kit-version.txt"), text.as_bytes())
}

/// The install folder is known from here on, also when this is the first install and it stops: the next one goes on in there, and an
/// uninstall finds it. (That one has finished is what `TokenKey` says.)
pub fn known_here(install_dir: &str) -> io::Result<()> {
    crate::win::settings::write_string(sys::HKLM, SETTINGS_KEY, "InstallDir", install_dir)?;
    sys::flush_key(SETTINGS_KEY); // (a power cut could else leave a kit where nothing looks)
    Ok(())
}

/// Code in a folder anyone could change until now: beside the app, and beside the server (which imports from its own
/// folder first). What has the name of the kit's own goes, and is copied again. Anything else is the player's or another
/// program's: it is set aside, where nothing runs it.
fn clear_open_code(p: &Path) -> io::Result<()> {
    let named = |e: &std::fs::DirEntry| e.file_name().to_string_lossy().into_owned();
    let beside_app = entries(p)
        .filter(|e| !e.file_type().is_ok_and(|t| t.is_dir()) && folder::open_code(&named(e)))
        .map(|e| (ours::kits_file(p, &named(&e)), e.path()));
    let server = p.join("server");
    let beside_server = entries(&server)
        .filter(|e| !ours::server_kept(&named(e)))
        .map(|e| (ours::kit_server(&named(&e)), e.path()));
    for (kits, found) in beside_app.chain(beside_server) {
        if kits {
            sys::remove_user_tree(&found)?;
        } else {
            let why = "it is not the kit's, and anyone could change this folder until now. Look at it before you use it again";
            set_aside(&found, p, why)?;
        }
    }
    if std::fs::read_dir(&server).is_ok_and(|mut d| d.next().is_none()) {
        sys::remove_user_file(&server)?; // (made again with the kit's: see sys::lock_tree)
    }
    Ok(())
}

/// Files by the names of the kit's folders (`models`, say) are not the kit's: they give way.
fn set_files_aside(p: &Path) -> io::Result<()> {
    for name in ours::KIT_FOLDERS {
        let file = p.join(name);
        if file.is_file() {
            set_aside(&file, p, "it is not the kit's, and one of the kit's folders goes there")?;
        }
    }
    Ok(())
}

/// Files that have a second name elsewhere on the disk (hard links: the player's, or a tool's that saves space), by which others
/// can still change them: each that is still in its place goes to `set aside`, where nothing runs it. A voice model or a voice
/// engine goes there whole: it is no good without the file.
fn set_second_names_aside(p: &Path, files: &[PathBuf]) -> io::Result<()> {
    let aside = p.join(ours::SET_ASIDE).display().to_string();
    let mut things: std::collections::BTreeMap<PathBuf, usize> = std::collections::BTreeMap::new();
    for file in files {
        let rel = file.strip_prefix(p).map_err(io::Error::other)?;
        let within = |dir: &str| folder::is_within(&rel.display().to_string(), dir);
        let parts = if within("models") {
            2
        } else if within(folder::ENGINES) {
            3
        } else {
            usize::MAX
        };
        *things
            .entry(p.join(rel.iter().take(parts).collect::<PathBuf>()))
            .or_default() += 1;
    }
    for (thing, files) in things {
        if std::fs::symlink_metadata(&thing).is_err() || folder::is_within(&thing.display().to_string(), &aside) {
            continue;
        }
        let what = if thing.is_dir() {
            format!("{files} file(s) in it have")
        } else {
            "it has".into()
        };
        let why = format!(
            "{what} a second name elsewhere on this disk (a hard link), by which others can still change what is in there. To use it here, copy it back (as administrator)"
        );
        set_aside(&thing, p, &why)?;
        // (a folder that this has emptied goes too: see sys::lock_tree)
        for up in thing.ancestors().skip(1).take_while(|up| *up != p) {
            if sys::remove_user_file(up).is_err() {
                break;
            }
        }
    }
    Ok(())
}

/// `Move-Aside`: a file or folder in the install folder that is not the kit's, into its `set aside` folder by the same path,
/// where nothing runs it (with a number behind its name when that one is taken), and says so. The folder is locked, but a
/// program may still have something in it open from before: what moves is held, and where it goes is kept in place.
pub fn set_aside(item: &Path, install_dir: &Path, why: &str) -> io::Result<()> {
    let named = |e: io::Error| {
        io::Error::new(
            e.kind(),
            format!(
                "could not move {} out of the way ({e}): close what uses it and run the install again",
                item.display()
            ),
        )
    };
    let free = |name: &Path| {
        let numbered = |n| match n {
            1 => name.to_path_buf(),
            n => PathBuf::from(format!("{} ({n})", name.display())),
        };
        (1..).map(numbered).find(|p| std::fs::symlink_metadata(p).is_err())
    };
    let aside = install_dir.join(ours::SET_ASIDE);
    if aside.is_file() {
        // (a file of the player's by that name: it stays beside the folder)
        let other = free(&aside).unwrap_or_default();
        sys::move_user_file(&aside, &other).map_err(named)?;
        console::warn(&format!("{} is called {} now", aside.display(), other.display()));
    }
    let rel = item.strip_prefix(install_dir).map_err(io::Error::other)?;
    let to = aside.join(rel);
    let folder = to.parent().unwrap_or(install_dir);
    std::fs::create_dir_all(folder).map_err(named)?;
    let _in_place = sys::anchor(folder).map_err(named)?;
    let free = free(&to).unwrap_or(to);
    sys::move_user_file(item, &free).map_err(named)?;
    console::warn(&format!("moved {} to {}: {why}", item.display(), free.display()));
    left().aside = true;
    Ok(())
}

/// `Copy-VoiceFile`: a clip or a Piper voice to its place in the install folder. The player's own that is there by the same name
/// is set aside; behind a link, where it cannot be, it stays instead.
pub fn copy_voice_file(from: &Path, install_dir: &Path, rel: &str) -> io::Result<()> {
    let to = ours::under(install_dir, rel);
    if folder::same_dir(&from.display().to_string(), &to.display().to_string()) {
        return Ok(());
    }
    let there = std::fs::symlink_metadata(&to).is_ok();
    let yours = there && !ours::kit_content(install_dir, rel) && !folder::same_file(from, &to);
    if yours && stays_behind_a_link(&to) {
        return Ok(());
    }
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder)?;
    }
    // (yours goes only once the other is there: a stop leaves her a clip)
    let why = "it is your own, and another goes there now. To hear yours again, put it back (as administrator)";
    sys::copy_file_after(from, &to, || {
        if yours {
            set_aside(&to, install_dir, why)
        } else {
            Ok(())
        }
    })
}

/// Says that a voice model is about to be read to its end (`ours::kit_content`), where one may be the kit's by its size.
pub fn say_model_is_read(folder: &Path) {
    if ours::kit_model(folder) {
        console::line(&format!(
            "reading the voice model in {} to tell whether it is the kit's or your own (up to a minute)",
            folder.display()
        ));
    }
}

/// Whether something of the player's is reached through a link, and so cannot be set aside: it is kept where it is, and said.
pub fn stays_behind_a_link(item: &Path) -> bool {
    let behind = !sys::no_link_on_way(item);
    if behind {
        console::warn(&format!(
            "keeping {}: it is your own, and a folder on the way to it is a link. The kit's goes there once you have moved it away",
            item.display()
        ));
    }
    behind
}

// ---- Whose Python and environment ---------------------------------------------------------------------

/// [`ours::theirs`] of an install folder.
pub fn theirs(install_dir: &Path) -> Theirs {
    let kit = if kit_has_left(install_dir) {
        Kit::Left
    } else if kit_folder(install_dir) {
        Kit::There
    } else {
        Kit::None
    };
    ours::theirs(install_dir, kit)
}

/// [`theirs`] of an earlier folder that moves into `to`. Its Python is the kit's too when the environment made from it is in `to`
/// by now, or was left in another earlier folder; or when `to` has all of it: it was copied there, and could not go because
/// something in it was in use.
fn theirs_beside(from: &Path, to: &Path) -> Theirs {
    let mut its = theirs(from);
    let python = from.join("python");
    let named = |dir: &Path| ours::made_from(dir, &python) && !theirs(dir).venv;
    let moved = || named(to) || moved_from().iter().any(|other| named(Path::new(other)));
    let copied = || folder::lost_with(&python, &to.join("python"), &sys::is_link).is_empty();
    its.python = its.python && !moved() && !copied();
    its
}

/// Another program's environment in the install folder gives way to the kit's.
pub fn make_room(install_dir: &Path, theirs: Theirs) -> io::Result<()> {
    let venv = install_dir.join("venv");
    if theirs.venv && std::fs::symlink_metadata(&venv).is_ok() {
        let why = "it may be another program's, and the kit's goes there";
        set_aside(&venv, install_dir, why)?;
    }
    Ok(())
}

/// Whether a whole Python environment is in an install folder ([`ours::whole_venv`]).
pub fn whole_environment(install_dir: &Path) -> bool {
    ours::whole_venv(&install_dir.join("venv"))
}

/// `Clear-VenvPlaces`: before things move out of `from` into `to`. An environment and the Python it was made from belong together.
/// Where `to` has no whole environment, what is left of one gives way to the one that comes. When an environment that may be used
/// there names the Python in `from`, that one has to come: the kit's own in `to` gives way, and another program's (`theirs`) is
/// set aside. Unless `to` has all of it: a run that stopped has copied it, and only the environment is not told yet. Else only
/// what is left of a Python gives way to a whole one.
fn clear_venv_places(from: &Path, to: &Path, theirs: Theirs) -> io::Result<()> {
    if whole_environment(from) && !whole_environment(to) {
        sys::remove_tree_in_order(&to.join("venv"), &ours::VENV_MARKS, InUse::KeepsAll)?;
    }
    let (python, there) = (from.join("python"), to.join("python"));
    if std::fs::symlink_metadata(&there).is_err() {
        return Ok(());
    }
    let half = |python: &Path| !python.join("python.exe").is_file();
    let named = |dir: &Path| ours::made_from(dir, &python);
    // (a run before this one may have left the environment in another earlier folder, which moves after this one)
    let comes = || named(from) || moved_from().iter().any(|other| named(Path::new(other)));
    let needed = named(to) || (!whole_environment(to) && comes());
    if theirs.python {
        if needed && !half(&python) {
            set_aside(&there, to, "it may be another program's, and the kit's goes there")?;
        }
    } else if needed && (half(&python) || folder::lost_with(&python, &there, &sys::is_link).is_empty()) {
        python_moved(&from.display().to_string(), &to.display().to_string());
    } else if !half(&python) && (needed || half(&there)) {
        sys::remove_tree_in_order(&there, &[], InUse::KeepsAll)?;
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

/// What the end of the install says of the player's things: voice engines that stayed behind in an earlier install, and earlier
/// folders that are still there, by path; and whether this install set something aside. `locked`: the earlier folders that only
/// administrators can change since this install.
struct Left {
    engines: Vec<String>,
    folders: Vec<String>,
    locked: Vec<String>,
    aside: bool,
}

static LEFT: std::sync::Mutex<Left> = std::sync::Mutex::new(Left {
    engines: Vec::new(),
    folders: Vec::new(),
    locked: Vec::new(),
    aside: false,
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

/// `Get-EarlierLeftNote`: which earlier folders are still there.
pub fn earlier_note() -> Option<String> {
    rules::earlier_note(&left().folders)
}

/// `Get-MovedAsideNote`: what is in the install's `set aside` folder, and where that is; and whether this install put it there.
pub fn aside_note(install_dir: &Path) -> Option<(String, bool)> {
    let folder = install_dir.join(ours::SET_ASIDE);
    let names = ours::contents(&folder, &sys::is_link);
    rules::aside_note(&names, &folder.display().to_string()).map(|note| (note, left().aside))
}

/// `Write-Left`: what stays in an earlier folder, all of it, for the log.
pub fn say_left(said: &str, names: &[String]) {
    console::warn(said);
    for name in names {
        console::say(Tone::Plain, &format!("    {name}"));
    }
}

/// What in an earlier folder is the player's is not theirs to change any more once the installer has locked it: they are told.
fn say_locked(folder: &str) {
    if left().locked.iter().any(|f| folder::same_dir(f, folder)) {
        console::line(&format!(
            "from now on you need administrator rights to change or delete what is in {folder}"
        ));
    }
}

/// `Remove-OldUninstaller`: an earlier folder that stays keeps no uninstaller: it would take away the install that HKLM names,
/// which is this one.
fn remove_old_uninstaller(folder: &Path) {
    for name in ["Uninstall.cmd", "uninstall.ps1"] {
        let _ = sys::remove_user_file(&folder.join(name));
    }
}

/// `Remove-HalfCopies`: what a move into an install folder has left that was stopped, up to all the voice models.
fn remove_half_copies(install_dir: &Path) {
    for half in ours::half_copies(install_dir, &sys::is_link) {
        let _ = sys::remove_tree(&half); // (one in use goes next time)
    }
}

/// Whether a program has the file open that names the Python of an environment, and lets nobody read it: until then nobody knows
/// whose that is, nor whether it is whole.
fn unreadable(venv: &Path) -> bool {
    let cfg = venv.join("pyvenv.cfg");
    let in_use = |e: io::Error| e.raw_os_error() == Some(32); // ERROR_SHARING_VIOLATION
    cfg.is_file() && sys::patiently(|| std::fs::File::open(&cfg).map(drop)).is_err_and(in_use)
}

/// Whether [`protect_install_folder`] leaves the code (the venv, the kit's Python) in this install folder: only
/// administrators could change it.
pub fn code_is_kept(full: &str) -> bool {
    let p = Path::new(full);
    !lock_unfinished(full) && (sys::admin_only_acl(p) || (in_program_files(full) && sys::only_admins_change(p)))
}

/// `Remove-KitCode`: the code of earlier kits in the install folder, each only when all of the kit's marks are in it: `install\`,
/// `server\` (only what a kit put there, by name: lexicon edits stay, the engines added by hand, not looked into, and any
/// other file, such as a copy of the lexicon), a `venv\` of the kit's that is not kept (another program's is set aside)
/// (`kept_venv`), `start-server.cmd`, and the app's exe under its earlier names (no second copy after the rename; the
/// only one keeps today's name, so a stop before the kit's exe is in leaves an app). `python\` only with its `venv\`, when
/// this install brings another (`python_comes`). Never `models\`, `piper\`, `refs\`, but for half copies in here (`Remove-HalfCopies`).
pub fn remove_kit_code(install_dir: &str, pins: &[(&str, &str)], python_comes: bool) -> io::Result<()> {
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
        let why = "it is not the kit's, and the Python in here would have followed it to another one";
        set_aside(&planted, p, why)?;
    }
    set_files_aside(p)?;
    if unreadable(&p.join("venv")) {
        return Err(io::Error::other(format!(
            r"another program has {full}\venv\pyvenv.cfg open: restart the PC, then run the install again"
        )));
    }
    let theirs = theirs(p);
    if kit_folder(p) {
        make_room(p, theirs)?; // (in any other folder it stays where it is)
    }
    for (dir, marks) in [
        ("install", &["install.ps1", "common.ps1"][..]),
        ("venv", &[][..]),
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
        let marked = marks.iter().all(|m| path.join(m).is_file());
        if !marked || (dir == "venv" && theirs.venv) {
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
        let python = p.join("python");
        if dir == "venv" && python_comes && ours::made_from(p, &python) {
            sys::remove_tree_in_order(&python, &[], InUse::KeepsAll)?; // (nothing else says whose it is: after a stop it would be somebody's)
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
            sys::remove_tree_in_order(&path, &ours::VENV_MARKS, InUse::KeepsAll)?;
            console::line(&format!("removed {}", path.display()));
        }
    }
    remove_half_copies(p);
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
        code = setup::capture(&sys::system32("robocopy.exe"), &args).0;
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
/// whole, and nothing that passes for the new one. It has to leave `spare` bytes free there. `placed` runs once it has its new
/// place, before the old one goes.
fn try_move(item: &Path, target: &Path, spare: u64, placed: &dyn Fn()) -> io::Result<()> {
    #[cfg(feature = "test-hooks")]
    window_closed_at(item);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if same_drive(item, target) {
        sys::patiently(|| std::fs::rename(item, target))?; // (an antivirus may look at a file in it)
        placed();
        return Ok(());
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
        _ => PathBuf::from(format!("{}{}", target.display(), ours::COPYING)),
    };
    sys::remove_tree(&part)?;
    let drive = folder::path_root(&target.display().to_string());
    let free = crate::win::hardware::disk_free(Path::new(&drive)).unwrap_or(u64::MAX);
    if spare > 0 && free < size(item) + spare {
        return Err(io::Error::other(format!(
            "{drive} has no room for it beside what the install itself needs"
        )));
    }
    if let Some(aside) = &aside {
        std::fs::create_dir_all(aside)?;
    }
    let copied = if item.is_dir() {
        copy_whole(item, &part)
    } else {
        sys::copy_file(item, &part)
    };
    // On the disk before the old one goes: a power cut could else leave a file of the right size with nothing in it
    let there = copied
        .and_then(|()| sys::flush_copy(&part))
        .and_then(|()| sys::patiently(|| std::fs::rename(&part, target)));
    if there.is_err() {
        let _ = sys::remove_tree(&part);
    }
    if let Some(aside) = &aside {
        let _ = std::fs::remove_dir(aside); // (only when it is empty)
    }
    there?;
    placed();
    let _ = sys::flush_copy(target); // (that it has its name now, too)
    // What is in use there stays until the old folder goes, an environment with what tells whose it is
    let _ = sys::remove_user_tree_in_order(item, &ours::VENV_MARKS, InUse::KeepsAll);
    Ok(())
}

/// The room that the install into `to` itself still needs on its disk, in bytes: what it can do without leaves that much there, or
/// the install stops half way. `with_model`: the kit's voice model comes with it.
fn still_needs(to: &Path, with_model: bool) -> u64 {
    rules::install_needs_gb(with_model || kit_weights(to).exists(), whole_environment(to)) << 30
}

/// The weights of the kit's voice model in an install folder.
fn kit_weights(install_dir: &Path) -> PathBuf {
    ours::under(install_dir, ours::KIT_MODEL).join(ours::WEIGHTS)
}

/// [`try_move`]. Never throws: false when it did not move, which it says.
fn move_item(item: &Path, target: &Path, spare: u64, placed: &dyn Fn()) -> bool {
    let moved = try_move(item, target, spare, placed);
    if let Err(e) = &moved {
        console::warn(&format!(
            "could not move {} to {}: {e} (it stays where it is; the install carries on)",
            item.display(),
            target.display()
        ));
    }
    moved.is_ok()
}

/// The keep-files checks close the window in the middle of a move: while this many-th thing moves, or the one by this name
/// (`KAFKA_APP_TEST_STOP_MOVE`).
#[cfg(feature = "test-hooks")]
fn window_closed_at(item: &Path) {
    static MOVES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let this = MOVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let Ok(at) = std::env::var("KAFKA_APP_TEST_STOP_MOVE") else {
        return;
    };
    if at == this.to_string() || item.ends_with(&at) {
        std::process::exit(1);
    }
}

fn same_drive(a: &Path, b: &Path) -> bool {
    moves_by_name(&a.display().to_string(), &b.display().to_string())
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
/// - It is there: what it lacks of the kept items moves (single models, clips and Piper voices too), other files in `server\`
///   and the engines added by hand. Then what is left of the old folder goes: whole, or only the kit's own
///   ([`remove_kit_parts`]) when something in it is not the kit's. When something of the player's could not move, or the new
///   folder has another one by the same name, the old folder stays, but for its uninstaller. All that did not move is named,
///   and the next install looks again ([`moved_from`]).
/// - Out of another program's folder: the same, but only what has a name of the kit's (or a model named as the installer names
///   one). Its `models\`, `piper\` and `server\` may hold that program's things too.
///
/// A folder that others could change is locked first, as an install folder is ([`protect_install_folder`]): its Python and
/// other code go, its engines are turned off, and nobody can put a link on the way while things move out. One that cannot
/// be locked stays whole. On a drive without permissions (exFAT) nothing can be locked, but no link can be made there
/// either: code stays there, the models come along.
///
/// The venv's `pyvenv.cfg`, the voice's COM class (only to a DLL that is there) and HKLM `InstallDir` then name the new
/// folder, so WoW's voice works even if the install stops later. Another program's Python and environment stay where they are,
/// or are set aside in the new folder ([`theirs`]). Never throws; true when something moved.
pub fn move_earlier_folder(from: &str, to: &str) -> bool {
    match move_earlier(&folder::trim_dir(from), &folder::trim_dir(to)) {
        Ok(moved) => moved,
        Err(e) => {
            left().folders.push(folder::trim_dir(from));
            let _ = set_moved_from(from, true);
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
    hold_then_ask(src, code_is_kept)
}

/// [`hold_earlier`], with its question: whether only administrators could change what is in the folder.
fn hold_then_ask(src: &str, only_admins: impl Fn(&str) -> bool) -> Result<(sys::Held, bool), String> {
    let pin = sys::pin_dir(Path::new(src))
        .map_err(|e| format!("it could not be held in place while things move out of it ({e})"))?;
    if only_admins(src) {
        return Ok((pin, true));
    }
    if !matches!(sys::drive_format(src).as_str(), "NTFS" | "ReFS") {
        return Ok((pin, false));
    }
    let (what, locked) = protect_install_folder(src)
        .map_err(|e| format!("others could change it, and it could not be locked first ({e})"))?;
    if what == Protected::Changed {
        console::line(&format!(
            "{src} now has Program Files' permissions (administrators change it, users read it): others could change it before"
        ));
        left().locked.push(folder::trim_dir(src));
    }
    Ok((locked, true))
}

fn move_earlier(src: &str, dst: &str) -> io::Result<bool> {
    let (sp, dp) = (Path::new(src), Path::new(dst));
    // One folder by two paths (a drive made with subst, a short name), or one inside the other
    let (real_src, real_dst) = (sys::real_path_to_be(src), sys::real_path_to_be(dst));
    let there = sp.is_dir();
    if !there || folder::same_dir(src, dst) || folder::same_dir(&real_src, &real_dst) {
        // (one on a drive that has just been unplugged is looked for again)
        if there || sys::drive_there(&folder::path_root(src)) {
            set_moved_from(src, false)?;
        }
        return Ok(false);
    }
    let around = folder::is_within(&real_dst, &real_src);
    if !kit_folder(sp) {
        console::warn(&format!("leaving {src}: it does not look like the kit's"));
        return Ok(false);
    }
    let stays = |why: &str| {
        let real = Path::new(&real_src);
        let mut yours = ours::players_things_unread(real, &sys::is_link);
        if copy_edited_lexicon(real, dst) {
            console::line(&format!("copied your lexicon.txt from {src} to {dst}"));
            yours.retain(|rel| rel != r"server\lexicon.txt");
        }
        left().folders.push(src.to_string());
        set_moved_from(src, true)?;
        remove_old_uninstaller(real);
        let copy = if yours.is_empty() {
            ""
        } else {
            " Copy over what you need of yours in it:"
        };
        say_left(
            &format!("leaving {src}, with the earlier Koaxia TTS in it: {why}.{copy}"),
            &yours,
        );
        Ok(false)
    };
    if !sys::no_link_on_way(sp) {
        return stays("it is, or is inside, a link to another folder");
    }
    if let Some(problem) = install_folder_problem(dst) {
        console::warn(&format!("leaving {src}: the new folder {dst} {problem}")); // (the install stops over it next)
        return Ok(false);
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
    let theirs = theirs_beside(sp, dp); // (while the environments still say so)
    // (the new install, or another earlier one, that is in there is no other program's thing)
    let mut installs = moved_from();
    installs.retain(|f| !folder::same_dir(f, src) && folder::is_within(f, src) && Path::new(f).is_dir());
    let holds_another = !installs.is_empty();
    installs.push(real_dst.clone());
    let kits_own = |name: &String| {
        let way = |install: &String| {
            [src, &real_src]
                .iter()
                .any(|top| folder::is_within(install, &format!(r"{top}\{name}")))
        };
        name.eq_ignore_ascii_case(ours::SET_ASIDE) || installs.iter().any(way)
    };
    let kits = !theirs.venv && (folder::kits_name(src) || ours::others_inside(sp).iter().all(kits_own));
    // (a folder that is held cannot be renamed: only where nobody else could take its place meanwhile)
    let stays_itself = trusted && sys::open_parent(src).is_none();
    // (another install in it is looked for by its path: it does not go along unseen)
    let in_one_go = !holds_another
        && folder::whole_move_allowed(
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
        set_moved_from(dst, true)?; // (until HKLM names it, just below)
        sys::flush_key(SETTINGS_KEY);
    }
    let whole = in_one_go && move_whole(sp, dp);
    let mut some = whole;
    if whole {
        // (another program's environment first)
        let room = make_room(dp, theirs);
        if room.is_ok() {
            python_moved(src, dst);
        }
        // Where the kit is installed, now (step 5 writes it again)
        crate::win::settings::write_string(sys::HKLM, SETTINGS_KEY, "InstallDir", dst)?;
        set_moved_from(dst, false)?;
        voice_moved(src, dst);
        room?;
        set_moved_from(src, false)?;
    } else {
        // The new folder is locked, and held where it is, before anything moves into it
        let (_, _new) = protect_install_folder(dst)?;
        let here = self::theirs(dp);
        make_room(dp, here)?;
        remove_half_copies(dp);
        let held = match held {
            Some(held) => held,
            None => sys::pin_dir(sp)?,
        };
        // From here on it is the install folder, and every install looks into the old one until there is nothing more in it
        // to move: also when this one stops part way (a copy to another drive takes minutes), whichever folder the next is
        // given. The DLL (or the version) marks it as the kit's, and is the one WoW loads from now on: not one of long ago,
        // which this PC may trust no more
        let (old_dll, new_dll) = (sp.join(BRIDGE), dp.join(BRIDGE));
        let loaded = registered_dll().is_some_and(|dll| folder::same_dir(&dll, &old_dll.display().to_string()));
        let another = || loaded && !folder::same_file(&old_dll, &new_dll);
        if old_dll.is_file() && (!new_dll.is_file() || another()) {
            sys::copy_file(&old_dll, &new_dll)?;
        }
        if !kit_folder(dp) && sp.join("kit-version.txt").is_file() {
            sys::copy_file(&sp.join("kit-version.txt"), &dp.join("kit-version.txt"))?;
        }
        voice_moved(src, dst);
        set_moved_from(src, true)?;
        crate::win::settings::write_string(sys::HKLM, SETTINGS_KEY, "InstallDir", dst)?;
        set_moved_from(dst, false)?;
        sys::flush_key(SETTINGS_KEY); // (before the files, which a power cut could else leave where nothing looks)
        remove_old_uninstaller(sp);
        if trusted {
            clear_venv_places(sp, dp, here)?;
        }
        let now = move_items(sp, dp, trusted, kits, theirs)?;
        some = !now.moved.is_empty();
        if some {
            console::line(&format!("moved {} from {src} to {dst}", now.moved.join(", ")));
        }
        if !sys::drive_there(&folder::path_root(src)) {
            // (nothing on it is found by now, which does not mean that it moved)
            left().folders.push(src.to_string());
            console::warn(&format!(
                "the drive with {src} is not there any more: what has not moved is still on it, and the next install looks again"
            ));
            return Ok(some);
        }
        let paths = |list: &[PathBuf]| list.iter().map(|p| p.display().to_string()).collect::<Vec<_>>();
        if now.not_moved.is_empty() {
            clear_earlier(sp, dp, around, held, theirs)?;
        } else {
            left().folders.push(src.to_string());
            say_left(
                &format!(
                    "{src} stays, because these could not move, or {dst} has others by the same name. Copy over what you need; the next install looks again:"
                ),
                &paths(&now.not_moved),
            );
            if !now.maybe_theirs.is_empty() {
                say_left(
                    "These stay there too, because they may be another program's. Copy over what is yours:",
                    &paths(&now.maybe_theirs),
                );
            }
            say_locked(src);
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
            if std::fs::read_to_string(&file).is_ok_and(|text| rules::names_folder(&text, src, dst)) {
                console::warn(&format!(
                    "the voice engine {name} names the folder that moved: in {}, change {src} to {dst}",
                    file.display()
                ));
            }
        }
    }
    Ok(some)
}

/// The voice's COM class at the bridge DLL in the new folder, when that is there or the old one is gone (step 5 writes it again).
fn voice_moved(src: &str, dst: &str) {
    let old = registered_dll().unwrap_or_default();
    let is_file = |dll: &str| Path::new(dll).is_file();
    let Some(new) = rules::moved_path(&old, src, dst).filter(|new| is_file(new) || !is_file(&old)) else {
        return;
    };
    let key = format!(r"SOFTWARE\Classes\CLSID\{CLSID}\InprocServer32");
    if crate::win::settings::write_string(sys::HKLM, &key, "", &new).is_ok() {
        console::line(&format!("the voice's engine is now {new}"));
    }
}

/// [`venv_moved`], for every environment that was made from the Python in `src`, which is in `dst` now: a run before this one may
/// have left it in another earlier folder. One in there with a Python of its own stays as it is. Only where nobody else can
/// change it, asked and written while that folder is held in place: any other is made again (see [`protect_install_folder`]).
fn python_moved(src: &str, dst: &str) {
    for dir in [src, dst] {
        venv_moved(Path::new(dir), src, dst);
    }
    let python = Path::new(src).join("python");
    for other in moved_from() {
        let at = Path::new(&other);
        if [src, dst].iter().any(|d| folder::same_dir(d, &other)) || !ours::made_from(at, &python) {
            continue;
        }
        let Ok(_held) = sys::pin_dir(at) else { continue };
        if code_is_kept(&other) {
            venv_moved(at, src, dst);
        }
    }
}

/// Whether each environment that was made from the Python in `src` can be told once that has moved ([`python_moved`]): its
/// `pyvenv.cfg` may be in use, and then the two would be apart for good.
fn can_be_told(src: &str, dst: &str) -> bool {
    let python = Path::new(src).join("python");
    let others = moved_from().into_iter().filter(|other| code_is_kept(other));
    let mut all = [src, dst].map(String::from).into_iter().chain(others);
    all.all(|dir| {
        let venv = Path::new(&dir).join("venv");
        let cfg = venv.join("pyvenv.cfg");
        let named = || ours::made_from(Path::new(&dir), &python);
        let same = || sys::write_file(&cfg, &std::fs::read(&cfg)?);
        !unreadable(&venv) && (!named() || !sys::no_link_on_way(&cfg) || same().is_ok())
    })
}

/// `Update-MovedVenv`: the venv in `dir` names the folder it was made in, and the kit's Python it was made from: once that has
/// moved from `src` to `dst`, it names the new place. Not one that was made from the Python of another install in `src`, which has
/// not moved with it.
fn venv_moved(dir: &Path, src: &str, dst: &str) {
    let cfg = dir.join("venv").join("pyvenv.cfg");
    if !sys::no_link_on_way(&cfg) {
        return;
    }
    let Ok(text) = std::fs::read_to_string(&cfg) else {
        return;
    };
    let home = rules::venv_home(&text).unwrap_or_default();
    if folder::is_within(&home, src) && !folder::same_dir(&home, &format!(r"{src}\python")) {
        return;
    }
    let Some(new) = rules::rewrite_venv_cfg(&text, src, dst) else {
        return;
    };
    match sys::write_file(&cfg, new.as_bytes()) {
        Ok(()) => console::line(&format!(
            "the Python environment now names {dst} (it is kept, not made again)"
        )),
        Err(e) => console::warn(&format!("{e}: the Python environment may be made again")),
    }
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
        sys::write_file(&target, &text)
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

/// What came of an earlier install's things: what moved (by its path in there), what of the player's did not, and what stays
/// because it may be another program's.
#[derive(Debug, Default)]
struct Moved {
    moved: Vec<String>,
    not_moved: Vec<PathBuf>,
    maybe_theirs: Vec<PathBuf>,
}

/// What the new folder `to` lacks of what an install keeps, out of the earlier one. `trusted`: only administrators can change the
/// earlier folder (now). `kits`: nothing of another program's is in it, or it has the kit's own name. `theirs`: whose its Python
/// and environment are.
fn move_items(from: &Path, to: &Path, trusted: bool, kits: bool, theirs: Theirs) -> io::Result<Moved> {
    let mut now = Moved::default();
    let there = |p: &Path| std::fs::symlink_metadata(p).is_ok();
    let lost = |old: &Path, new: &Path| folder::lost_with(old, new, &sys::is_link);
    let through = |p: &Path| p.parent().is_some_and(|up| !sys::no_link_on_way(up));
    let warn = |item: &Path, why: &str| console::warn(&format!("not moving {}: {why}", item.display()));
    let (src, dst) = (from.display().to_string(), to.display().to_string());
    // Beside another program's things its models may be in models\ too, and its own piper\ and server\ be here: only what has a
    // name of the kit's goes along, and a model named as the installer names one. The rest stays, and is named
    let mut beside_server = ours::extras_inside(from, "server", &sys::is_link);
    if !kits {
        let theirs = beside_server.drain(..).map(|rel| ours::under(from, &rel));
        now.maybe_theirs.extend(theirs);
    }
    let kept = folder::kept_items();
    for rel in kept.iter().map(|k| k.to_string()).chain(beside_server) {
        let rel = rel.as_str();
        let (item, target) = (ours::under(from, rel), ours::under(to, rel));
        if !there(&item) || (rel == "python" && theirs.python) || (rel == "venv" && theirs.venv) {
            continue;
        }
        if matches!(rel, "venv" | "python") && !trusted {
            console::line(&format!(
                "not moving {} (users could change it there): it is made again",
                item.display()
            ));
            continue;
        }
        if !kept.contains(&rel) && !trusted {
            now.not_moved.extend(lost(&item, &target)); // beside the server's code
            continue;
        }
        if (there(&target) && !sys::no_link_on_way(&target)) || through(&target) {
            // A link in the new folder may lead back to this very item: it is no copy of it
            warn(
                &item,
                &format!("{} is, or is reached through, a link", target.display()),
            );
            now.not_moved.push(item);
            continue;
        }
        if through(&item) {
            warn(&item, "a folder on the way is a link");
            now.not_moved.push(item);
            continue;
        }
        let of_one_kind = ["models", "piper", "refs"].contains(&rel);
        let many = of_one_kind || rel == ours::SET_ASIDE;
        if many && item.is_file() {
            now.maybe_theirs.push(item); // (a file by the name of the kit's folder)
            continue;
        }
        if !kits && of_one_kind && sys::is_link(&item) {
            now.maybe_theirs.push(item);
            continue;
        }
        if many && (target.is_dir() || !there(&target)) && !sys::is_link(&item) {
            if kits && !there(&target) {
                let with_model = rel == "models" && kit_weights(from).exists();
                match try_move(&item, &target, still_needs(to, with_model), &|| ()) {
                    Ok(()) => {
                        now.moved.push(rel.to_string());
                        continue;
                    }
                    Err(e) => console::line(&format!(
                        "{} cannot move in one go ({e}): moving what is in it, one by one",
                        item.display()
                    )),
                }
            }
            // The new folder has its own, or not all of it can move (a file in use, or no room): what that lacks moves, one by one.
            // One that is in both, but not the same (or cut short, by a move that stopped), keeps the old folder; not a clip or
            // Piper voice of the kit's
            let Ok(mut names) = all_names(&item) else {
                warn(&item, "it cannot be read");
                now.not_moved.push(item);
                continue;
            };
            let kits_model = |name: &String| format!(r"{rel}\{name}").eq_ignore_ascii_case(ours::KIT_MODEL);
            names.sort_by_key(|name| !kits_model(name)); // (the install needs that one)
            for name in names {
                let (one, one_there) = (item.join(&name), target.join(&name));
                let one_rel = format!(r"{rel}\{name}");
                let half = rel == "models" && name.to_ascii_lowercase().ends_with(ours::COPYING);
                if ours::of_windows(&name) || half {
                    continue;
                }
                let by_name =
                    !of_one_kind || ours::kit_brings(&one_rel) || (rel == "models" && ours::model_name(&name));
                let spare = if ours::kit_brings(&one_rel) {
                    0
                } else {
                    still_needs(to, false)
                };
                if !kits && !by_name {
                    now.maybe_theirs.push(one);
                } else if there(&one_there) {
                    if rel == "models" {
                        console::line(&format!("comparing the two copies of {name}"));
                    } else if ours::kit_content(from, &one_rel) {
                        continue;
                    }
                    now.not_moved.extend(lost(&one, &one_there));
                } else if move_item(&one, &one_there, spare, &|| ()) {
                    now.moved.push(one_rel);
                } else {
                    now.not_moved.push(one);
                }
            }
            let _ = sys::remove_user_file(&item); // (only when it is empty by now)
            continue;
        }
        let lexicon = rel == r"server\lexicon.txt";
        if lexicon && there(&target) && !ours::lexicon_edited(to) && folder::lexicon_lost(from, to) {
            sys::remove_user_file(&target)?; // edits in the old one, none in this one: it gives way
        }
        if there(&target) {
            // The player's (lexicon edits when both have some, a file beside the server's code) keeps the old folder when the
            // new one has another; the kit's code does not
            if lexicon {
                if folder::lexicon_lost(from, to) {
                    now.not_moved.push(item);
                }
            } else if many || !kept.contains(&rel) {
                now.not_moved.extend(lost(&item, &target));
            }
            continue;
        }
        let python = from.join("python");
        let stays_too = now.not_moved.contains(&python) && ours::made_from(from, &python);
        if rel == "venv" && (stays_too || unreadable(&item)) {
            now.not_moved.push(item); // (its Python could not move, or nobody can tell: it would be thrown away)
            continue;
        }
        if rel == "venv" && !ours::whole_venv(&item) {
            continue; // (no install keeps what is left of one, and there it would take another program's Python for its own)
        }
        if rel == "python" && !can_be_told(&src, &dst) {
            warn(&item, "the environment that was made from it is in use");
            now.not_moved.push(item);
            continue;
        }
        // (its Python moves before the venv does, which is told at once: a run that stops there leaves a venv that still finds it)
        let placed = || match rel {
            "python" => python_moved(&src, &dst),
            "venv" => venv_moved(to, &src, &dst),
            _ => {}
        };
        let spare = if kept.contains(&rel) { 0 } else { still_needs(to, false) };
        if move_item(&item, &target, spare, &placed) {
            now.moved.push(rel.to_string());
        } else {
            now.not_moved.push(item);
        }
    }
    move_engines(from, to, trusted, &mut now);
    Ok(now)
}

/// `Move-AddedEngines`: the engines added by hand, one by one, each with everything in it. One that cannot move stays whole where
/// it is. Where users can change the folder none is touched: an engine's code runs with the TTS server, so the player looks at
/// it and copies it over.
fn move_engines(from: &Path, to: &Path, trusted: bool, now: &mut Moved) {
    let (old, new) = (ours::under(from, folder::ENGINES), ours::under(to, folder::ENGINES));
    if std::fs::symlink_metadata(&old).is_err() {
        return;
    }
    let lost = |old: &Path, new: &Path| !folder::lost_with(old, new, &sys::is_link).is_empty();
    let direct = sys::no_link_on_way(&old);
    let why = if !trusted {
        Some(format!(
            "users could change that folder, and a voice engine's code runs with the TTS server. To use one, look through its files and copy its folder to {} (as administrator)",
            new.display()
        ))
    } else if !direct || !sys::no_link_on_way(&new) {
        Some(format!("it, or {}, is a link to another folder", new.display()))
    } else {
        None
    };
    if let Some(why) = why {
        if direct && !lost(&old, &new) {
            return; // (the player has copied them over)
        }
        console::warn(&format!("not moving the voice engines in {}: {why}", old.display()));
        engine_stays(&old);
        now.not_moved.push(old);
        return;
    }
    let Ok(names) = all_names(&old) else {
        console::warn(&format!(
            "not moving the voice engines in {}: it cannot be read",
            old.display()
        ));
        engine_stays(&old);
        now.not_moved.push(old);
        return;
    };
    for name in names {
        let (engine, target) = (old.join(&name), new.join(&name));
        if std::fs::symlink_metadata(&target).is_ok() {
            console::line(&format!("comparing the two copies of the voice engine {name}"));
            if !lost(&engine, &target) {
                continue;
            }
            console::warn(&format!(
                "not moving the voice engine {}: {} has another one called {name}, and neither replaces the other",
                engine.display(),
                new.display()
            ));
        } else if move_item(&engine, &target, still_needs(to, false), &|| ()) {
            now.moved.push(format!(r"{}\{name}", folder::ENGINES));
            continue;
        }
        engine_stays(&engine);
        now.not_moved.push(engine);
    }
}

/// What is left of an earlier install (its old code, the old exe, models the new folder has too) goes: whole, or only the
/// kit's own when something in it is not the kit's, or the new install is in it (`around`). Then nothing in it is left to look
/// for, and HKLM forgets it (last: closed before that, the next install finishes it).
fn clear_earlier(from: &Path, to: &Path, around: bool, held: sys::Held, theirs: Theirs) -> io::Result<()> {
    let others = [
        ours::others_inside(from),
        ours::extras_inside(from, "assets", &sys::is_link),
    ]
    .concat();
    let name = from.display().to_string();
    if !around && others.is_empty() && !theirs.venv {
        if let Err(e) = sys::remove_pinned(from, held, &ours::LAST, InUse::KeepsAll) {
            left().folders.push(name.clone());
            console::warn(&format!(
                "could not remove what is left of {name}: {e}. Delete it by hand once the install has finished, or let the next one do it."
            ));
            return Ok(());
        }
        console::line(&format!("removed what was left of {name}"));
        return set_moved_from(&name, false);
    }
    let all = remove_kit_parts(from, None, theirs, Some(held), InUse::KeepsAll)
        && sys::drive_there(&folder::path_root(&name));
    let stays = say_stays(from, to, theirs);
    if !all {
        left().folders.push(name.clone());
    } else if !stays {
        console::line(&format!("removed the earlier kit from {name}"));
    }
    set_moved_from(&name, !all) // (what is in use of the kit's: the next install looks again)
}

/// Names what stays in an earlier folder that the kit has gone from, but for the install in `but`. Whether anything does.
fn say_stays(from: &Path, but: &Path, theirs: Theirs) -> bool {
    let name = from.display().to_string();
    let stays = what_stays(from, None, theirs, &but.display().to_string());
    if stays.is_empty() {
        return false;
    }
    left().folders.push(name.clone());
    say_left(
        &format!("the earlier Koaxia TTS is out of {name}. What no kit put there stays:"),
        &stays,
    );
    say_locked(&name);
    true
}

/// What is in a folder that the kit's own has gone from: not what of that is still in use ([`ours::kit_parts`], but for the
/// folder `keep`), nor the install in `but`, which may be in there when the player chose a folder inside the old one.
pub fn what_stays(folder: &Path, keep: Option<&str>, theirs: Theirs, but: &str) -> Vec<String> {
    let kits: Vec<String> = ours::kit_parts(folder, keep, theirs, &sys::is_link)
        .iter()
        .map(|part| part.display().to_string())
        .collect();
    // (`assets` with nothing in it but pictures of the kit's that are in use)
    let pictures = folder.join("assets");
    let only_kits = !sys::is_link(&pictures) && ours::extras_inside(folder, "assets", &sys::is_link).is_empty();
    let mut there = ours::contents(folder, &sys::is_link);
    there.retain(|rel| {
        let path = ours::under(folder, rel).display().to_string();
        let kits = kits.iter().any(|part| folder::same_dir(part, &path))
            || (only_kits && folder::same_dir(&path, &pictures.display().to_string()));
        !kits && !folder::is_within(but, &path)
    });
    there
}

/// `Remove-KitParts`: the kit's own out of an install folder that stays, each thing only when it is the kit's; then the folders
/// that are empty by then, the install folder among them (never a drive's root). Each goes by a handle that was checked first,
/// so nothing is reached through a link. `keep`: a folder in it to leave as it is. `theirs`: whose its Python and environment are.
/// What is in use stays, and with it what tells whose it is ([`ours::LAST`], and the environment beside a Python), so the next run
/// looks again: all of that is named. `in_use`: whether that is an uninstall. Whether nothing stayed.
pub fn remove_kit_parts(
    folder: &Path,
    keep: Option<&str>,
    theirs: Theirs,
    held: Option<sys::Held>,
    in_use: InUse,
) -> bool {
    let mut left: Vec<String> = Vec::new();
    for part in ours::kit_parts(folder, keep, theirs, &sys::is_link) {
        let environment = part == folder.join("venv");
        let waits = match environment {
            true => left.iter().any(|l| Path::new(l) == folder.join("python")),
            false => !left.is_empty() && ours::goes_last(folder, &part),
        };
        if waits && environment && in_use == InUse::KeepsItself {
            sys::remove_all_but(&part, &ours::VENV_MARKS); // (only what tells has to wait, not the 6 GB)
        }
        let last: &[&str] = if environment { &ours::VENV_MARKS } else { &[] };
        if waits || sys::remove_user_tree_in_order(&part, last, in_use).is_err() {
            left.push(part.display().to_string());
        }
    }
    if !left.is_empty() {
        console::warn(&format!(
            "still in use, and left: {}. Delete it by hand once nothing uses it.",
            ours::join_names(&left, 20)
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
    left.is_empty()
}

/// The names in a folder that is there and is no link.
fn names_in(dir: &Path) -> impl Iterator<Item = String> {
    let real = !sys::is_link(dir);
    entries(dir)
        .filter(move |_| real)
        .map(|e| e.file_name().to_string_lossy().into_owned())
}

/// Every name in a folder, or an error: with only some of them, the rest would go with the folder unseen.
fn all_names(dir: &Path) -> io::Result<Vec<String>> {
    let name = |entry: io::Result<std::fs::DirEntry>| Ok(entry?.file_name().to_string_lossy().into_owned());
    std::fs::read_dir(dir)?.map(name).collect()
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
    clean(install_dir, user, earlier, &task_dirs, pins, None, false)?;
    Ok(app_was_open)
}

/// The app (asked to close first), the old tray and the server are ended. An error when something stays: then nothing
/// has been changed yet, and the tasks still start it all at the next logon. An app that the player opens just then is no
/// reason to stop the install half way.
pub fn stop_all() -> io::Result<()> {
    let stop = || {
        procs::stop_app();
        procs::stop_tray();
        procs::stop_server();
    };
    rules::until_nothing_runs(stop, procs::leftovers).map_err(|left| {
        io::Error::other(format!(
            "an earlier Koaxia TTS is still running ({}) and could not be ended: restart the PC, then run the install again.",
            left.join(", ")
        ))
    })
}

/// The clean reinstall's first change: the kit's tasks go, and an earlier kit's folder moves into `install_dir`. The
/// folders the old tasks ran from.
pub fn take_over(install_dir: &str, earlier: &[String]) -> io::Result<Vec<String>> {
    let task_dirs = remove_kit_tasks(" (it is made again below)");
    // An old kit's task started its server every five minutes: once more, now that nothing can
    stop_all()?;
    save_install_elsewhere()?;
    // One that the kit has gone from already: a run stopped before it said what stays in there. (A folder that is not there
    // stays known: another disk may have its letter today)
    for from in moved_from() {
        let at = Path::new(&from);
        if at.is_dir() && !kit_folder(at) && !folder::same_dir(&from, install_dir) {
            say_stays(at, Path::new(install_dir), theirs(at));
            set_moved_from(&from, false)?;
        }
    }
    save_move_order(earlier)?;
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
    python_comes: bool,
) -> io::Result<()> {
    let shortcuts = remove_kit_shortcuts(user, entry, true);
    if shortcuts > 0 {
        console::line(&format!("removed {shortcuts} shortcut(s) of earlier kits"));
    }
    clear_quit_flag_and_tries(user);
    remove_kit_code(install_dir, pins, python_comes)?;
    // An install the tasks ran from that nothing else knows of (the ones that moved have been spoken of already), by where it
    // really is: the tasks may name a link to the install folder
    let mut known: Vec<String> = earlier.iter().map(|e| sys::real_path_to_be(e)).collect();
    known.push(sys::real_path_to_be(install_dir));
    for d in task_dirs {
        let d = folder::trim_dir(d);
        // The server's task runs in the install's own server folder
        let top = match d.rsplit_once('\\') {
            Some((up, leaf)) if leaf.eq_ignore_ascii_case("server") => up.to_string(),
            _ => d,
        };
        let real = sys::real_path_to_be(&top);
        let said = folder::is_within(&top, install_dir) || known.iter().any(|k| folder::same_dir(k, &real));
        if said || !kit_folder(Path::new(&top)) {
            continue;
        }
        let yours = ours::players_things_unread(Path::new(&top), &sys::is_link);
        let copy = if yours.is_empty() {
            ""
        } else {
            " Copy over what you need of yours in it:"
        };
        left().folders.push(top.clone());
        remove_old_uninstaller(Path::new(&top));
        say_left(
            &format!("an earlier Koaxia TTS ran from {top}: nothing runs it now, and it stays there.{copy}"),
            &yours,
        );
        known.push(real);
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
        let then = "is Koaxia TTS still open? Quit it from its tray icon and run the install again";
        io::Error::new(e.kind(), format!("{e}: {then}"))
    })?;
    strip_zone(&to);
    let _ = sys::flush_file(&to); // after a power cut it is the one there is to open
    Ok(Some(to))
}

/// `Install-KitRuntime`: ONNX Runtime and DirectML with their licences, from the kit's `app\` folder to beside the app, the
/// one place it takes them from. Another program's file by such a name stays. Only the voice in the exe needs them, so an
/// install never stops over one.
pub fn install_runtime(kit: &Path, install_dir: &Path) {
    for name in RUNTIME_DLLS.into_iter().chain([RUNTIME_LICENSES]) {
        let (from, to) = (kit.join("app").join(name), install_dir.join(name));
        if !from.is_file() || folder::same_file(&from, &to) {
            continue;
        }
        // A copy is made as `<name>.new` first, which may be another program's too.
        let theirs = [name.to_string(), format!("{name}.new")]
            .into_iter()
            .find(|n| std::fs::symlink_metadata(install_dir.join(n)).is_ok() && !ours::kits_file(install_dir, n));
        if let Some(theirs) = theirs {
            console::warn(&format!(
                "leaving {} as it is: it is another program's, not the kit's",
                install_dir.join(theirs).display()
            ));
            continue;
        }
        match sys::copy_file(&from, &to) {
            Ok(()) => strip_zone(&to),
            Err(e) => console::warn(&format!("could not copy {name} to {}: {e}", install_dir.display())),
        }
    }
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
    use super::super::sys::tests::junction;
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

    fn own_python(dir: &Path) -> bool {
        ours::made_from(dir, &dir.join("python"))
    }

    /// As [`move_earlier`] runs it.
    fn move_items(from: &Path, to: &Path, trusted: bool, kits: bool) -> io::Result<Moved> {
        let (its, here) = (theirs_beside(from, to), theirs(to));
        make_room(to, here)?;
        if trusted {
            clear_venv_places(from, to, here)?;
        }
        super::move_items(from, to, trusted, kits, its)
    }

    /// ... and what is left of the earlier folder then goes, when all could move.
    fn move_all(from: &Path, to: &Path, kits: bool) -> Moved {
        let (its, held) = (theirs_beside(from, to), sys::pin_dir(from).unwrap());
        let now = move_items(from, to, true, kits).unwrap();
        if now.not_moved.is_empty() {
            clear_earlier(from, to, false, held, its).unwrap();
        }
        now
    }

    fn move_item(item: &Path, target: &Path) -> bool {
        super::move_item(item, target, 0, &|| ())
    }

    fn remove_kit_parts(folder: &Path, keep: Option<&str>, held: Option<sys::Held>) -> bool {
        super::remove_kit_parts(folder, keep, theirs(folder), held, InUse::KeepsAll)
    }

    fn what_stays(folder: &Path, keep: Option<&str>, but: &str) -> Vec<String> {
        super::what_stays(folder, keep, theirs(folder), but)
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
        let (said, now) = aside_note(&dir).unwrap();
        assert!(
            now && said.contains("version.dll") && said.contains(ours::SET_ASIDE),
            "{said}"
        );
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
        remove_kit_code(&dir.display().to_string(), &[], false).unwrap();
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
        let new = root.join("new");
        std::fs::create_dir_all(&new).unwrap();
        // A letter that stands for a folder is another drive to every program, and one Windows does not open as a disk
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
        let by_letter = goes_there(&root.join("old"), &PathBuf::from(format!(r"{letter}\")));
        subst(&[&letter, "/d"]);
        assert_eq!(by_letter, Ok(()));
        // And another disk, where there is one (GitHub's runners have one)
        let disk = PathBuf::from(format!(r"D:\kafka-other-disk-{}", std::process::id()));
        if !same_drive(&root, &disk) && std::fs::create_dir(&disk).is_ok() {
            assert_eq!(goes_there(&root.join("old"), &disk), Ok(()));
            sys::remove_tree(&disk).unwrap();
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Moves an engine (with a read-only file in it, as Git makes them), a model and a file from `old` to `there`, on another
    /// drive, and says what is wrong then.
    fn goes_there(old: &Path, there: &Path) -> Result<(), String> {
        use std::os::windows::fs::OpenOptionsExt as _;
        let files = [
            r"server\engines\mine\engine.json",
            r"server\engines\mine\deps\pkg\a.py",
            r"server\engines\mine\.git\objects\pack\one.pack",
            r"models\m\sub\weights.bin",
            r"server\lexicon.txt",
        ];
        for file in files {
            put(old.join(file), file);
        }
        let pack = old.join(files[2]);
        let mut kept = std::fs::metadata(&pack).unwrap().permissions();
        kept.set_readonly(true);
        std::fs::set_permissions(&pack, kept).unwrap();
        let items = [r"server\engines\mine", r"models\m", r"server\lexicon.txt"];
        // (not when that would leave too little room there)
        let voice = [old, there].map(|dir| dir.join(items[1]));
        let why = try_move(&voice[0], &voice[1], u64::MAX >> 1, &|| ()).map_err(|e| e.to_string());
        if !why.is_err_and(|why| why.contains("no room")) || !voice[0].join(r"sub\weights.bin").is_file() {
            return Err("it takes the room that the install needs".into());
        }
        for item in items {
            let (from, to) = (old.join(item), there.join(item));
            if !move_item(&from, &to) || from.exists() || !to.exists() {
                return Err(format!("{item} did not go"));
            }
        }
        for file in files {
            if std::fs::read_to_string(there.join(file)).unwrap_or_default() != file {
                return Err(format!("{file} is not whole"));
            }
        }
        // A running program can be read, and not deleted
        // (its interpreter keeps the rest of the old one, any other file only what tells whose it is)
        let venv = [r"venv\Lib\a.py", r"venv\Scripts\python.exe", r"venv\pyvenv.cfg"];
        for (busy, stays) in [(venv[1], &venv[..]), (venv[0], &[venv[0], venv[2]][..])] {
            for file in venv {
                put(old.join(file), file);
            }
            let mut how = std::fs::OpenOptions::new();
            let runs = how.read(true).share_mode(1).open(old.join(busy)).unwrap();
            let moved = move_item(&old.join("venv"), &there.join("venv"));
            let whole = venv.iter().all(|file| there.join(file).is_file());
            let here = venv.into_iter().filter(|file| old.join(file).is_file());
            let here: Vec<&str> = here.collect();
            drop(runs);
            if !moved || !whole || here != stays {
                return Err(format!("an environment in use ({busy}): {moved}, {whole}, {here:?}"));
            }
            sys::remove_tree(&there.join("venv")).map_err(|e| e.to_string())?;
        }
        let names = |dir: &str| names_in(&there.join(dir)).collect::<Vec<_>>();
        if (names("models"), names(r"server\engines"), names("server").len())
            != (vec!["m".into()], vec!["mine".into()], 2)
        {
            return Err(format!("left: {:?}, {:?}", names("models"), names("server")));
        }
        Ok(())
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
            r"venv\Scripts\pythonw.exe",
            r"venv\.kafka-ok",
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
        assert!(remove_kit_parts(&game, None, Some(held)));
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
        assert!(remove_kit_parts(&plain, None, None));
        assert!(!plain.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// What tells that the folder is the kit's stays with what is in use, and neither passes for something of the player's.
    #[test]
    fn a_kit_that_is_in_use_stays_known_beside_other_things() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let root = scratch("in-use");
        let game = root.join("Some Game");
        an_install(&game);
        put(game.join("Game.exe"), "the game");
        let in_use = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(game.join(r"server\kafka_server.py"))
            .unwrap();
        assert!(!remove_kit_parts(&game, None, None));
        assert!(kit_folder(&game) && game.join("kafka_sapi.dll").is_file() && !game.join("venv").exists());
        let stays = [
            "Game.exe",
            r"models\My--Voice",
            r"refs\mine.wav",
            r"server\engines",
            r"server\lexicon - Copy.txt",
            r"server\lexicon.txt",
        ];
        let sorted = |mut names: Vec<String>| {
            names.sort();
            names
        };
        assert_eq!(sorted(what_stays(&game, None, "")), stays);
        drop(in_use);
        assert!(remove_kit_parts(&game, None, None) && !kit_folder(&game));
        assert_eq!(sorted(what_stays(&game, None, "")), stays);
        // Its Python in use: the environment that says whose that is waits for it. In an uninstall only what says so does
        let left = |dir: &str| {
            let files = sys::tree_sizes(&game.join(dir)).into_iter().map(|(file, _)| file);
            files.collect::<Vec<_>>().join("|")
        };
        for (how, whole) in [(InUse::KeepsAll, true), (InUse::KeepsItself, false)] {
            an_install(&game);
            let mut open = std::fs::OpenOptions::new();
            let in_use = open.read(true).share_mode(0).open(game.join(r"python\python.exe"));
            let uninstall = || super::remove_kit_parts(&game, None, theirs(&game), None, how);
            assert!(!uninstall() && kit_folder(&game));
            let tells = left("venv") == r".kafka-ok|pyvenv.cfg";
            assert!(tells != whole && left("python") == "python.exe", "{}", left("venv"));
            assert_eq!(sorted(what_stays(&game, None, "")), stays);
            drop(in_use);
            assert!(uninstall() && !game.join("python").exists() && !game.join("venv").exists());
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A folder of the kit's is a folder: a file by that name is the player's, wherever it is.
    #[test]
    fn a_file_by_the_name_of_a_folder_of_the_kits_is_never_deleted() {
        let root = scratch("file-names");
        let names = ["models", "piper", "refs", ours::SET_ASIDE];
        for (at, (kits, there)) in [(true, false), (true, true), (false, true)].into_iter().enumerate() {
            let (old, new) = (root.join(format!("old {at}")), root.join(format!("new {at}")));
            for name in names {
                put(old.join(name), name);
                if there {
                    put(new.join(name).join("one.txt"), "in the new one's folder");
                }
            }
            put(old.join("kit-version.txt"), "the kit's");
            std::fs::create_dir_all(&new).unwrap();
            let now = move_items(&old, &new, true, kits).unwrap();
            assert!(now.moved.is_empty() && now.not_moved.is_empty(), "{now:?}");
            assert_eq!(now.maybe_theirs.len(), names.len(), "{now:?}");
            assert!(remove_kit_parts(&old, None, None));
            assert_eq!(what_stays(&old, None, ""), names);
            assert!(names.iter().all(|name| text(old.join(name)) == *name));
        }
        // In the install folder it gives way to the kit's
        let dir = root.join("old 0");
        remove_kit_code(&dir.display().to_string(), &[], false).unwrap();
        let mut there: Vec<String> = names_in(&dir).collect();
        there.sort();
        assert_eq!(there, [ours::SET_ASIDE, "set aside (2)"]);
        assert_eq!(text(dir.join(ours::SET_ASIDE).join("models")), "models");
        assert_eq!(text(dir.join("set aside (2)")), ours::SET_ASIDE);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The environment that moves in must not end up with another program's Python, nor that one be taken for the kit's.
    #[test]
    fn another_programs_python_in_the_new_folder_gives_way_to_the_kits() {
        let root = scratch("their-python");
        let (old, new) = (root.join("old"), root.join("new"));
        let their = r"python\python.exe";
        an_install(&old);
        for (file, says) in [
            ("Another.exe", "theirs"),
            (their, "theirs"),
            ("kit-version.txt", "the kit's"),
        ] {
            put(new.join(file), says);
        }
        let now = move_items(&old, &new, true, true).unwrap();
        assert!(now.not_moved.is_empty(), "{now:?}");
        assert_eq!(text(new.join(ours::SET_ASIDE).join(their)), "theirs");
        assert_eq!(text(new.join(their)), "the kit's");
        assert!(own_python(&new) && !theirs(&new).python);
        // The new folder's own is kept, and the old one goes: whose it is was asked while its environment could tell
        an_install(&old);
        put(old.join("Another.exe"), "theirs");
        std::fs::remove_dir_all(new.join("venv")).unwrap();
        std::fs::remove_file(new.join("Another.exe")).unwrap();
        std::fs::remove_dir_all(new.join(ours::SET_ASIDE)).unwrap();
        move_all(&old, &new, true);
        assert!(!old.join("python").exists() && !old.join("venv").exists() && own_python(&new));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Another program's environment gives way where a kit is, and stays where it is in any other folder.
    #[test]
    fn an_environment_is_set_aside_only_beside_a_kit() {
        let dir = scratch("own-venv");
        let venv = dir.join(r"venv\pyvenv.cfg");
        put(venv.clone(), r"home = C:\Python312");
        remove_kit_code(&dir.display().to_string(), &[], false).unwrap();
        assert!(venv.is_file() && !dir.join(ours::SET_ASIDE).exists());
        for file in ["kit-version.txt", "Game.exe"] {
            put(dir.join(file), "");
        }
        remove_kit_code(&dir.display().to_string(), &[], false).unwrap();
        assert!(!venv.exists() && dir.join(ours::SET_ASIDE).join(r"venv\pyvenv.cfg").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What is there already, or comes along from an earlier folder on the same disk, needs no room; half copies go first.
    #[test]
    fn the_room_an_install_needs() {
        let root = scratch("room");
        let (old, new) = (root.join("old"), root.join("new"));
        let earlier = [old.display().to_string()];
        let needs = |fast| room_for(&new.display().to_string(), &earlier, fast).needs_gb;
        assert_eq!((needs(false), needs(true)), (13, 13));
        an_install(&old);
        assert_eq!((needs(false), needs(true)), (7, 1));
        std::fs::remove_dir_all(old.join(r"models\Qwen--Qwen3-TTS-12Hz-1.7B-Base")).unwrap();
        put(old.join(r"models\My--Voice\model.safetensors"), "mine");
        assert_eq!((needs(false), needs(true)), (13, 7));
        let comes_free = || room_for(&new.display().to_string(), &[], true).comes_free;
        assert_eq!(comes_free(), 0);
        for half in [
            r"models.copying\My--Voice\a.bin",
            r"models.copying\b.bin",
            r"refs\mine.wav.copying",
        ] {
            put(new.join(half), "half");
        }
        put(new.join(r"refs\mine too.wav"), "mine");
        assert_eq!(comes_free(), 12);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Whichever of the two a run that stopped has left where: a whole one takes the place of what is left of another, and the
    /// environment always finds the Python it was made from.
    #[test]
    fn an_environment_and_its_python_come_together() {
        let root = scratch("together");
        let (old, new) = (root.join("old"), root.join("new"));
        let exe = r"python\python.exe";
        let environment = |dir: &Path, made_in: &Path| {
            let home = made_in.join("python").display().to_string();
            put(dir.join(r"venv\pyvenv.cfg"), &format!("home = {home}"));
            put(dir.join(r"venv\.kafka-ok"), "");
            for program in ["python.exe", "pythonw.exe"] {
                put(
                    dir.join(r"venv\Scripts").join(program),
                    &format!("of {}", dir.display()),
                );
            }
        };
        let start = || {
            for dir in [&old, &new] {
                let _ = std::fs::remove_dir_all(dir);
                put(dir.join("kit-version.txt"), "the kit's");
            }
        };
        let moves = || {
            let now = move_all(&old, &new, true);
            assert!(!old.exists() && !new.join(ours::SET_ASIDE).exists(), "{now:?}");
            assert!(own_python(&new) && whole_environment(&new), "{now:?}");
        };
        // In the new folder is what was left of both
        start();
        environment(&old, &old);
        put(old.join(exe), "old");
        put(new.join(r"python\python312.dll"), "was in use");
        put(new.join(r"venv\pyvenv.cfg"), "home = of a run that stopped");
        moves();
        assert!(text(new.join(exe)) == "old" && !new.join(r"python\python312.dll").exists());
        // The Python has moved, but for a file of it, and the environment not yet. Something of the player's is there too
        start();
        environment(&old, &new);
        put(old.join(r"python\python312.dll"), "was in use");
        put(new.join("notes.txt"), "mine");
        for file in [exe, r"python\python312.dll"] {
            put(new.join(file), "was in use");
        }
        moves();
        assert_eq!(text(new.join(exe)), "was in use");
        // Back to the old folder: the environment that stayed there needs the Python that comes back
        start();
        environment(&new, &old);
        put(old.join(exe), "old");
        put(new.join(exe), "half of it is gone");
        moves();
        assert_eq!(text(new.join(exe)), "old");
        // It was copied to the new folder, and is half gone from the old one, before anybody told the environment
        start();
        environment(&old, &old);
        for file in [exe, r"python\python312.dll"] {
            put(new.join(file), file);
        }
        put(old.join(exe), exe);
        moves();
        assert_eq!(text(new.join(r"python\python312.dll")), r"python\python312.dll");
        // Both have both: the new folder's own stay
        start();
        for dir in [&old, &new] {
            environment(dir, dir);
            put(dir.join(exe), &dir.display().to_string());
        }
        moves();
        assert_eq!(text(new.join(exe)), new.display().to_string());
        let used = text(new.join(r"venv\Scripts\python.exe"));
        assert_eq!(used, format!("of {}", new.display()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Beside a game, once the kit has left: what the game made there since is the game's, and what is left of the kit's is not.
    #[test]
    fn a_games_own_environment_and_python_are_never_taken_for_the_kits() {
        let root = scratch("of-the-game");
        let (game, new) = (root.join("Some Game"), root.join("new"));
        for file in [
            "Game.exe",
            r"python\python.exe",
            r"python\Lib\os.py",
            r"venv\Scripts\python.exe",
        ] {
            put(game.join(file), "of the game");
        }
        put(game.join("kit-version.txt"), "the kit's");
        let home = game.join("python").display().to_string();
        put(game.join(r"venv\pyvenv.cfg"), &format!("home = {home}"));
        an_install(&new);
        let now = move_items(&game, &new, true, false).unwrap();
        assert!(now.moved.is_empty() && now.not_moved.is_empty(), "{now:?}");
        let both = Theirs {
            python: true,
            venv: true,
        };
        assert_eq!(theirs_beside(&game, &new), both);
        assert!(remove_kit_parts(&game, None, None));
        assert_eq!(what_stays(&game, None, ""), ["Game.exe", "python", "venv"]);
        assert_eq!(text(game.join(r"python\python.exe")), "of the game");
        // The other way round, the kit's own go there: the game's are set aside, both of them
        put(game.join("kit-version.txt"), "the kit's");
        let now = move_items(&new, &game, true, true).unwrap();
        assert!(now.not_moved.is_empty() && own_python(&game), "{now:?}");
        assert_eq!(text(game.join(r"python\python.exe")), "the kit's");
        let aside = game.join(ours::SET_ASIDE);
        for file in [r"python\python.exe", r"venv\Scripts\python.exe"] {
            assert_eq!(text(aside.join(file)), "of the game", "{file}");
        }
        // The kit's Python that was copied to the new folder, and stayed because it was in use, is all in there
        let left = root.join("Another Game");
        put(left.join("Game.exe"), "another game");
        put(left.join(r"python\python.exe"), "the kit's");
        assert!(!theirs_beside(&left, &game).python);
        put(left.join(r"python\theirs.txt"), "of the game");
        assert!(theirs_beside(&left, &game).python);
        // What a file in use has left of the kit's Python runs nothing any more, and the environment that was made from it does not
        // go on with a Python of another program
        std::fs::remove_dir_all(&game).unwrap();
        for file in ["Game.exe", r"python\python.exe"] {
            put(game.join(file), "of the game");
        }
        put(game.join("kit-version.txt"), "the kit's");
        an_install(&new);
        std::fs::remove_dir_all(new.join("python")).unwrap();
        put(new.join(r"python\python312.dll"), "was in use");
        move_all(&new, &game, true);
        assert_eq!(text(game.join(r"python\python.exe")), "of the game");
        assert!(theirs(&game).python && !game.join("venv").exists() && !new.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// An environment that names the Python of another install, inside the one that moves, goes on naming that: it has not moved.
    #[test]
    fn an_environment_names_the_python_that_is_there() {
        let root = scratch("names");
        let (old, new) = (root.join("old"), root.join("new"));
        let inner = old.join("Koaxia TTS");
        let from = |python: &Path| put(new.join(r"venv\pyvenv.cfg"), &format!("home = {}", python.display()));
        let after = |src: &Path| {
            venv_moved(&new, &src.display().to_string(), &new.display().to_string());
            text(new.join(r"venv\pyvenv.cfg"))
        };
        let names = |python: PathBuf| format!("home = {}", python.display());
        from(&inner.join("python"));
        assert_eq!(after(&old), names(inner.join("python")));
        assert_eq!(after(&inner).trim_end(), names(new.join("python")));
        from(&old.join("python"));
        assert_eq!(after(&old).trim_end(), names(new.join("python")));
        from(Path::new(r"C:\Python312"));
        assert_eq!(after(&old), names(r"C:\Python312".into()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// One file in use keeps back what it belongs to, not every voice there is.
    #[test]
    fn a_voice_in_use_keeps_back_only_itself() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let root = scratch("voice-in-use");
        let (old, new) = (root.join("old"), root.join("new"));
        an_install(&old);
        std::fs::create_dir(&new).unwrap();
        let clip = old.join(r"refs\mine.wav");
        let in_use = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&clip)
            .unwrap();
        let there = sys::pin_dir(&old.join("refs")).unwrap(); // (Wine renames a folder with an open file in it)
        let now = move_items(&old, &new, true, true).unwrap();
        assert_eq!(now.not_moved, [clip], "{now:?}");
        assert!(text(new.join(r"refs\kafka_ref_clean.wav")) == "the kit's" && new.join(MINE[0]).is_file());
        drop((in_use, there));
        let now = move_items(&old, &new, true, true).unwrap();
        assert!(now.not_moved.is_empty() && !old.join("refs").exists(), "{now:?}");
        assert_eq!(text(new.join(r"refs\mine.wav")), r"refs\mine.wav");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Without its Python the environment would be thrown away, and a fast update has no other.
    #[test]
    fn an_environment_stays_with_a_python_that_cannot_move() {
        let root = scratch("python-in-use");
        let (old, new) = (root.join("old"), root.join("new"));
        an_install(&old);
        std::fs::create_dir(&new).unwrap();
        let in_use = sys::pin_dir(&old.join("python")).unwrap();
        let now = move_items(&old, &new, true, true).unwrap();
        assert_eq!(now.not_moved, [old.join("python"), old.join("venv")]);
        assert!(own_python(&old) && !new.join("venv").exists());
        drop(in_use);
        let now = move_items(&old, &new, true, true).unwrap();
        assert!(now.not_moved.is_empty() && own_python(&new), "{now:?}");
        assert!(new.join(r"python\python.exe").is_file());
        // The same when what names its Python is in use: nobody could tell it that this has moved
        use std::os::windows::fs::OpenOptionsExt as _;
        let mut open = std::fs::OpenOptions::new();
        for others_may_read in [true, false] {
            open.read(true).share_mode(u32::from(others_may_read));
            let in_use = open.open(new.join(r"venv\pyvenv.cfg")).unwrap();
            let now = move_items(&new, &old, true, true).unwrap();
            assert_eq!(now.not_moved, [new.join("python"), new.join("venv")]);
            // (nor does the install go on without knowing whose environment is in its folder)
            assert!(others_may_read || remove_kit_code(&new.display().to_string(), &[], false).is_err());
            drop(in_use);
            assert!(whole_environment(&new) && !old.join("python").exists());
        }
        assert!(move_items(&new, &old, true, true).unwrap().not_moved.is_empty() && whole_environment(&old));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// After an uninstall that had to leave a file, and after a stop: a program has made a Python and an environment of its own
    /// there by now. Also where the kit was, or is being installed, only a mark tells the kit's.
    #[test]
    fn what_a_program_makes_where_the_kit_was_is_its_own() {
        let root = scratch("made-since");
        let game = root.join("Some Game");
        for file in ["Game.exe", r"python\python.exe", r"venv\Scripts\python.exe"] {
            put(game.join(file), "of the game");
        }
        let home = game.join("python").display().to_string();
        put(game.join(r"venv\pyvenv.cfg"), &format!("home = {home}"));
        let both = Theirs {
            python: true,
            venv: true,
        };
        for kit in [None, Some("kit-v0.13.7")] {
            mark_unfinished(&game, kit).unwrap();
            assert_eq!(theirs(&game), both, "{kit:?}");
        }
        put(game.join("venv").join(ours::VENV_MADE), "");
        assert_eq!(theirs(&game), Theirs::default(), "begun by this installer");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A model that a tool, or the player, has linked to a copy elsewhere to save the space. What it belongs to goes with it.
    #[test]
    fn a_file_with_a_second_name_is_set_aside_and_not_deleted() {
        let root = scratch("second-names");
        let (dir, far) = (root.join("Kafka"), root.join("far.bin"));
        put(far.clone(), "weights");
        let rels = [
            r"models\My--Voice\model.safetensors",
            r"server\engines\mine\deps\a.py",
            r"server\engines\mine\deps\b.py",
            r"refs\mine.wav",
            r"set aside\b.txt",
        ];
        let with_it = [r"models\My--Voice\config.json", r"server\engines\mine\engine.json"];
        let stays = [
            r"models\Other--one\config.json",
            r"server\engines\other\engine.json",
            r"refs\second.wav",
        ];
        for rel in with_it.iter().chain(&stays) {
            put(dir.join(rel), "{}");
        }
        for rel in rels {
            std::fs::create_dir_all(dir.join(rel).parent().unwrap()).unwrap();
            std::fs::hard_link(&far, dir.join(rel)).unwrap();
        }
        let mut files: Vec<PathBuf> = rels.iter().map(|rel| dir.join(rel)).collect();
        files.push(dir.join(r"python\gone.dll")); // (what has gone with something else meanwhile)
        set_second_names_aside(&dir, &files).unwrap();
        let aside = dir.join(ours::SET_ASIDE);
        for rel in rels {
            let there = aside.join(rel.trim_start_matches(r"set aside\"));
            assert_eq!(text(there), "weights", "{rel}");
        }
        assert_eq!(text(far), "weights");
        assert!(
            with_it
                .iter()
                .all(|rel| aside.join(rel).is_file() && !dir.join(rel).exists())
        );
        assert!(stays.iter().all(|rel| dir.join(rel).is_file()));
        assert!(!dir.join(r"server\engines\mine").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Windows takes LEXICON.TXT for lexicon.txt, and a player may have saved it so.
    #[test]
    fn what_is_the_players_stays_in_whatever_letters_it_is_written() {
        let root = scratch("letters");
        let kit = root.join("Kit");
        an_install(&kit);
        for (mine, now) in [(MINE[2], r"server\LEXICON.TXT"), (MINE[1], r"refs\Mine.WAV")] {
            std::fs::remove_file(kit.join(mine)).unwrap();
            put(kit.join(now), mine);
        }
        let named = names_in(&kit.join("server")).collect::<Vec<_>>();
        assert!(named.contains(&"LEXICON.TXT".to_string()), "{named:?}");
        assert!(remove_kit_parts(&kit, None, None));
        for mine in MINE {
            assert_eq!(text(kit.join(mine)), mine);
        }
        assert!(!kit.join(r"server\lexicon.default.txt").exists() && !kit.join(r"server\kafka_server.py").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// What an update takes out of an earlier install, and what it names because it did not.
    #[test]
    fn all_of_the_players_things_move_and_what_does_not_is_named() {
        let root = scratch("move-items");
        let (old, new) = (root.join("old"), root.join("new"));
        an_install(&old);
        std::fs::create_dir(&new).unwrap();
        let now = move_items(&old, &new, true, true).unwrap();
        assert!(now.not_moved.is_empty() && now.maybe_theirs.is_empty(), "{now:?}");
        for mine in MINE {
            assert_eq!(text(new.join(mine)), mine);
            assert!(!old.join(mine).exists());
        }
        let home = new.join("python").display().to_string();
        assert_eq!(
            text(new.join(r"venv\pyvenv.cfg")).trim(),
            format!("home = {home}"),
            "the environment finds its Python"
        );
        assert!(
            !new.join("doctor.ps1").exists() && old.join("doctor.ps1").is_file(),
            "code is not kept"
        );
        // The new one has all of it by now: that keeps nothing back
        let at = |rels: &[&str]| rels.iter().map(|r| old.join(r)).collect::<Vec<_>>();
        an_install(&old);
        let now = move_items(&old, &new, true, true).unwrap();
        assert!(now.moved.is_empty() && now.not_moved.is_empty(), "{now:?}");
        // One thing with something else in it, one that is new, and clips beside the new folder's own
        an_install(&old);
        put(new.join(r"refs\mine.wav"), "another");
        put(new.join(r"server\engines\mine\engine.json"), "another");
        put(old.join(r"refs\second.wav"), "my second clip");
        put(old.join(r"models\Another--one\w.bin"), "whole");
        put(old.join(r"models\Half--one.copying\w.bin"), "ha");
        let now = move_items(&old, &new, true, true).unwrap();
        assert_eq!(now.moved, [r"models\Another--one", r"refs\second.wav"]);
        assert_eq!(
            now.not_moved,
            at(&[r"refs\mine.wav", r"server\engines\mine"]),
            "neither replaces the other"
        );
        // Edits to the lexicon take the place of one that has none
        put(new.join(r"server\lexicon.txt"), "the kit's");
        put(new.join(r"server\lexicon.default.txt"), "the kit's");
        move_items(&old, &new, true, true).unwrap();
        assert_eq!(text(new.join(r"server\lexicon.txt")), r"server\lexicon.txt");
        // Users can change the old one, and it cannot be locked: no code comes out of it
        an_install(&old);
        let next = root.join("next");
        std::fs::create_dir(&next).unwrap();
        let now = move_items(&old, &next, false, true).unwrap();
        assert!(!now.moved.iter().any(|m| m == "venv" || m == "python"), "{now:?}");
        assert_eq!(now.not_moved, at(&[r"server\lexicon - Copy.txt", r"server\engines"]));
        assert_eq!(text(next.join(r"models\My--Voice\model.safetensors")), MINE[0]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Another program that shares the folder may have models, a Piper and a server of its own in there, in folders by the names
    /// of the kit's.
    #[test]
    fn what_may_be_another_programs_stays_with_it_and_is_named() {
        let root = scratch("shared");
        let (game, new) = (root.join("Some Game"), root.join("new"));
        an_install(&game);
        std::fs::create_dir(&new).unwrap();
        let theirs = [
            r"models\big.safetensors",
            r"models\llama-3\weights.bin",
            r"piper\piper.exe",
            r"server\its.cfg",
        ];
        for file in ["Game.exe"].iter().chain(&theirs) {
            put(game.join(file), "the game");
        }
        put(game.join(r"refs\kafka_ref_clean.wav"), "my own voice");
        put(game.join(r"venv\pyvenv.cfg"), "home = C:\\Python312");
        let now = move_items(&game, &new, true, false).unwrap();
        assert!(now.not_moved.is_empty(), "{now:?}");
        let mut stays: Vec<String> = now
            .maybe_theirs
            .iter()
            .map(|p| p.strip_prefix(&game).unwrap().display().to_string())
            .collect();
        stays.sort();
        assert_eq!(
            stays,
            [
                r"models\big.safetensors",
                r"models\llama-3",
                r"piper\piper.exe",
                r"refs\mine.wav",
                r"server\its.cfg",
                r"server\lexicon - Copy.txt",
            ],
            "nor does a clip or a file whose name says nothing"
        );
        assert!(theirs.iter().all(|file| text(game.join(file)) == "the game"));
        assert!(game.join(r"python\python.exe").is_file(), "it may be theirs");
        assert_eq!(text(new.join(r"refs\kafka_ref_clean.wav")), "my own voice");
        assert_eq!(text(new.join(r"models\My--Voice\model.safetensors")), MINE[0]);
        assert_eq!(
            text(new.join(r"server\engines\mine\engine.json")),
            r"server\engines\mine\engine.json"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The player's own clip in the place of the kit's is set aside before the kit's goes there, once.
    #[test]
    fn a_clip_of_the_players_is_set_aside_before_the_kits_takes_its_place() {
        let root = scratch("voice-file");
        let (kit, install) = (root.join("kit"), root.join("install"));
        let clip = r"refs\kafka_ref_clean.wav";
        put(kit.join(clip), "the kit's");
        put(install.join(clip), "my own voice");
        for _ in 0..2 {
            copy_voice_file(&kit.join(clip), &install, clip).unwrap();
            assert_eq!(text(install.join(clip)), "the kit's");
        }
        let aside = install.join(ours::SET_ASIDE);
        assert_eq!(text(aside.join(clip)), "my own voice");
        assert_eq!(names_in(&aside.join("refs")).count(), 1);
        copy_voice_file(&install.join(clip), &install, clip).unwrap(); // (onto itself)
        assert_eq!(text(install.join(clip)), "the kit's");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Whoever can change the folder above an earlier install can put another in its place at any moment: what the installer
    /// believes of it is what it holds.
    #[test]
    fn an_earlier_folder_swapped_for_another_is_never_believed() {
        if !super::super::run::is_admin() {
            return; // (only an administrator can make a folder that nobody else can change)
        }
        sys::files_belong_to_administrators();
        let root = scratch("swapped");
        let (src, ours, theirs) = (root.join("KafkaTTS"), root.join("ours"), root.join("theirs"));
        sys::create_admin_only_dir(&src).unwrap();
        put(src.join("kit-version.txt"), "ours");
        put(theirs.join("kit-version.txt"), "theirs"); // (in a user's own %TEMP%: theirs to change)
        // Right after the answer about ours, theirs would take its place
        let swapped = std::cell::Cell::new(false);
        let asked = |folder: &str| {
            let answer = code_is_kept(folder);
            swapped.set(std::fs::rename(&src, &ours).is_ok() && std::fs::rename(&theirs, &src).is_ok());
            answer
        };
        let (hold, only_admins) = hold_then_ask(&src.display().to_string(), asked).unwrap();
        assert!(only_admins && !swapped.get(), "{only_admins} {}", swapped.get());
        assert_eq!(text(src.join("kit-version.txt")), "ours");
        // One that others can change is no folder to move out of as it is
        drop(hold);
        std::fs::rename(&src, &ours).unwrap();
        std::fs::rename(&theirs, &src).unwrap();
        assert!(hold_earlier(&src.display().to_string()).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A link in the new folder may lead back into the old one: with that gone, nothing would be left.
    #[test]
    fn a_link_to_the_old_folder_is_no_copy_of_it() {
        let root = scratch("link-back");
        let (old, new) = (root.join("old"), root.join("new"));
        an_install(&old);
        std::fs::create_dir(&new).unwrap();
        if !junction(&new.join("models"), &old.join("models")) {
            return; // (only Wine cannot make one)
        }
        junction(&new.join("refs"), &old.join("refs"));
        let now = move_items(&old, &new, true, true).unwrap();
        assert!(
            !now.moved
                .iter()
                .any(|m| m.starts_with("models") || m.starts_with("refs")),
            "{now:?}"
        );
        for dir in ["models", "refs"] {
            assert!(now.not_moved.contains(&old.join(dir)), "{now:?}");
        }
        assert_eq!(text(old.join(MINE[0])), MINE[0]);
        // One model that is a link
        std::fs::remove_dir(new.join("models")).unwrap();
        std::fs::create_dir(new.join("models")).unwrap();
        junction(&new.join(r"models\My--Voice"), &old.join(r"models\My--Voice"));
        let now = move_items(&old, &new, true, true).unwrap();
        assert!(now.not_moved.contains(&old.join(r"models\My--Voice")), "{now:?}");
        assert_eq!(text(old.join(MINE[0])), MINE[0]);
        // The other way round: models\ of the old folder is a link to a bigger drive, and the new one has its own by now
        let (linked, far) = (root.join("linked"), root.join("far"));
        put(far.join(r"My--Voice\model.safetensors"), "on the bigger drive");
        std::fs::create_dir(&linked).unwrap();
        junction(&linked.join("models"), &far);
        let now = move_items(&linked, &new, true, true).unwrap();
        assert_eq!(now.not_moved, [linked.join("models")], "nothing else leads there");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

//! The installer's low-level Windows calls: the registry beyond the app's own settings, files and folders that
//! never follow a link a user made (`Get-ReparseTag`, `Test-NoReparsePoint`, `Test-SafeUserPath`,
//! `Write-UserFile`, `Remove-KitTree`, `Get-LinksInside`), and folder permissions (`Test-AdminOwned`,
//! `Test-AdminOnlyAcl`, `New-AdminOnlyAcl`, `Get-AdminDataFolder`, the parents of a custom folder).

use std::ffi::c_void;
use std::io;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HLOCAL, LocalFree, WIN32_ERROR};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
    SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACL, DACL_SECURITY_INFORMATION, GetAce, GetSecurityDescriptorControl,
    GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, INHERIT_ONLY_ACE, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED, SECURITY_ATTRIBUTES,
};
use windows::Win32::Storage::FileSystem::{CreateDirectoryW, GetVolumeInformationW};
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS, KEY_READ, KEY_WOW64_64KEY, REG_OPTION_NON_VOLATILE, RegCloseKey,
    RegCopyTreeW, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegEnumKeyExW, RegOpenKeyExW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

use crate::install::folder::{self, Ace};

fn ok(code: WIN32_ERROR) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code.0 as i32))
    }
}

// ---- The registry --------------------------------------------------------------------------------------

/// A key opened in the 64-bit view (where 64-bit WoW reads the voice), closed when dropped.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key was opened here and is closed once.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn open(hive: HKEY, path: &str, access: windows::Win32::System::Registry::REG_SAM_FLAGS) -> io::Result<Key> {
    let p = HSTRING::from(path);
    let mut key = HKEY::default();
    // SAFETY: the string outlives the call; the key is owned by the returned value.
    ok(unsafe { RegOpenKeyExW(hive, &p, None, access | KEY_WOW64_64KEY, &mut key) })?;
    Ok(Key(key))
}

/// `Confirm-Key`: makes a key when it is missing (never empties one that is there).
pub fn create_key(hive: HKEY, path: &str) -> io::Result<()> {
    let p = HSTRING::from(path);
    let mut key = HKEY::default();
    // SAFETY: the string outlives the call; the key opened here is closed here.
    ok(unsafe {
        RegCreateKeyExW(
            hive,
            &p,
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_READ | KEY_WOW64_64KEY,
            None,
            &mut key,
            None,
        )
    })?;
    drop(Key(key));
    Ok(())
}

/// Removes a key and everything under it. A key that is not there is fine.
pub fn delete_tree(hive: HKEY, path: &str) -> io::Result<()> {
    let (parent, leaf) = path.rsplit_once('\\').unwrap_or(("", path));
    let key = match open(hive, parent, KEY_ALL_ACCESS) {
        Ok(k) => k,
        Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND.0 as i32) => return Ok(()),
        Err(e) => return Err(e),
    };
    let l = HSTRING::from(leaf);
    // SAFETY: the parent key is open; the leaf name outlives the call.
    match ok(unsafe { RegDeleteTreeW(key.0, &l) }) {
        Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND.0 as i32) => Ok(()),
        other => {
            // RegDeleteTreeW leaves the key itself: remove it too.
            // SAFETY: as above.
            let _ = unsafe { windows::Win32::System::Registry::RegDeleteKeyW(key.0, &l) };
            other
        }
    }
}

/// Removes one value. One that is not there is fine.
pub fn delete_value(hive: HKEY, path: &str, name: &str) -> io::Result<()> {
    let key = match open(hive, path, KEY_ALL_ACCESS) {
        Ok(k) => k,
        Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND.0 as i32) => return Ok(()),
        Err(e) => return Err(e),
    };
    let n = HSTRING::from(name);
    // SAFETY: the key is open; the name outlives the call.
    match ok(unsafe { RegDeleteValueW(key.0, &n) }) {
        Err(e) if e.raw_os_error() == Some(ERROR_FILE_NOT_FOUND.0 as i32) => Ok(()),
        other => other,
    }
}

/// `Copy-RegistryKey` (`reg.exe copy /s /f`): `from` and all under it into `to` (made when missing).
pub fn copy_tree(hive: HKEY, from: &str, to: &str) -> io::Result<()> {
    let src = open(hive, from, KEY_READ)?;
    create_key(hive, to)?;
    let dst = open(hive, to, KEY_ALL_ACCESS)?;
    // SAFETY: both keys are open for the call.
    ok(unsafe { RegCopyTreeW(src.0, PCWSTR::null(), dst.0) })
}

/// The names of a key's subkeys (none when it is not there).
pub fn subkeys(hive: HKEY, path: &str) -> Vec<String> {
    let Ok(key) = open(hive, path, KEY_READ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0.. {
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        // SAFETY: the buffer and its length go together; the key is open.
        let r = unsafe {
            RegEnumKeyExW(
                key.0,
                i,
                Some(PWSTR(buf.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if r != ERROR_SUCCESS {
            break;
        }
        out.push(String::from_utf16_lossy(&buf[..len as usize]));
    }
    out
}

pub fn key_exists(hive: HKEY, path: &str) -> bool {
    open(hive, path, KEY_READ).is_ok()
}

pub const HKLM: HKEY = HKEY_LOCAL_MACHINE;

// ---- Files that never follow a link ---------------------------------------------------------------------

/// `Get-ReparseTag`: the reparse tag of the file or folder itself (0 when it has none or is not there), read
/// from a handle to it and not to what it points at. Fails closed: when it cannot be opened for another reason,
/// `u32::MAX`, which every check reads as a link.
pub fn reparse_tag(path: &Path) -> u32 {
    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, GetLastError, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, FileAttributeTagInfo, GetFileInformationByHandle,
        GetFileInformationByHandleEx, OPEN_EXISTING,
    };
    let text = path.to_string_lossy();
    let trimmed = if text.len() > 3 {
        text.trim_end_matches('\\')
    } else {
        &text
    };
    let wide = crate::win::wide(trimmed);
    // SAFETY: a handle opened for attributes only, closed by OwnedHandle; the structures are sized correctly.
    unsafe {
        let h = CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        );
        if h == INVALID_HANDLE_VALUE {
            let e = GetLastError();
            return if e == ERROR_FILE_NOT_FOUND || e == ERROR_PATH_NOT_FOUND {
                0
            } else {
                u32::MAX
            };
        }
        let Some(h) = crate::win::OwnedHandle::new(h) else {
            return u32::MAX;
        };
        let mut info: FILE_ATTRIBUTE_TAG_INFO = std::mem::zeroed();
        if GetFileInformationByHandleEx(
            h.raw(),
            FileAttributeTagInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        ) != 0
        {
            return if info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                info.ReparseTag
            } else {
                0
            };
        }
        // A drive that has no tags to give (FAT, exFAT) has no reparse points either: its attributes say so.
        let mut plain: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        if GetFileInformationByHandle(h.raw(), &mut plain) != 0
            && plain.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
        {
            return 0;
        }
        u32::MAX
    }
}

/// `Test-LinkPath`: a junction, mount point or symbolic link (a name-surrogate tag), not a OneDrive placeholder.
pub fn is_link(path: &Path) -> bool {
    reparse_tag(path) & 0x2000_0000 != 0
}

/// `Test-NoReparsePoint`: nothing on the way to `path` from its drive's root is a junction or link.
pub fn no_link_on_way(path: &Path) -> bool {
    let mut at = Some(path);
    while let Some(p) = at {
        if p.as_os_str().is_empty() {
            break;
        }
        if is_link(p) {
            return false;
        }
        at = p.parent();
    }
    true
}

/// `Write-UserFile`: writes `text` to `path` in a folder a user can write only when no link is on the way, and
/// as a new file (a hard link left in its place goes, its target is never written).
pub fn write_user_file(path: &Path, text: &[u8]) -> io::Result<()> {
    if !no_link_on_way(path) {
        return Err(io::Error::other(format!(
            "not writing {}: a folder on the way to it is a link",
            path.display()
        )));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if !no_link_on_way(path) {
        return Err(io::Error::other(format!(
            "not writing {}: a link was made on the way",
            path.display()
        )));
    }
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    use std::io::Write as _;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?
        .write_all(text)
}

/// Deletes a file in a folder a user can write, only when no link is on the way (`Test-SafeUserPath`).
pub fn remove_user_file(path: &Path) {
    if no_link_on_way(path) {
        let _ = std::fs::remove_file(path);
    }
}

/// `Remove-KitTree`: a folder and what is in it, never following a junction or link (each is removed as a link): a
/// link in the folder's place is removed as a link, and the rest goes with `std::fs::remove_dir_all`, which on
/// Windows works from handles relative to the folder it opened and never follows a reparse point inside (the fix of
/// CVE-2022-21658), so a link swapped in while it runs is removed, not followed.
pub fn remove_tree(path: &Path) -> io::Result<()> {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Ok(());
    };
    if is_link(path) || meta.file_type().is_symlink() {
        return std::fs::remove_dir(path).or_else(|_| std::fs::remove_file(path));
    }
    if !meta.is_dir() {
        clear_readonly(path);
        return std::fs::remove_file(path);
    }
    std::fs::remove_dir_all(path).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!("could not remove {} (a file in it is in use?): {e}", path.display()),
        )
    })
}

fn clear_readonly(path: &Path) {
    if let Ok(m) = std::fs::metadata(path) {
        let mut perm = m.permissions();
        if perm.readonly() {
            #[allow(clippy::permissions_set_readonly_false)] // Windows: clears the read-only attribute
            perm.set_readonly(false);
            let _ = std::fs::set_permissions(path, perm);
        }
    }
}

/// `Get-LinksInside`: every junction or link in a folder's tree (never followed), and any folder in it that
/// cannot be read (it could hide one). `skip` names folders right in it that are not looked into.
pub fn links_inside(folder: &Path, skip: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    let mut todo = vec![folder.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            found.push(dir.display().to_string());
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if dir == folder
                && skip
                    .iter()
                    .any(|s| entry.file_name().to_string_lossy().eq_ignore_ascii_case(s))
            {
                continue;
            }
            let tag = reparse_tag(&p);
            if tag != 0 {
                if tag & 0x2000_0000 != 0 {
                    found.push(p.display().to_string());
                }
                continue; // never looked into
            }
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                todo.push(p);
            }
        }
    }
    found
}

/// Copies a folder's tree (the kit's), skipping any link in it: the elevated installer never reads through a
/// link someone put in the kit's folder.
pub fn copy_tree_files(from: &Path, to: &Path) -> io::Result<u64> {
    std::fs::create_dir_all(to)?;
    let mut n = 0;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let p = entry.path();
        if reparse_tag(&p) != 0 || !no_link_on_way(&p) {
            continue;
        }
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            n += copy_tree_files(&p, &target)?;
        } else {
            copy_file(&p, &target)?;
            n += 1;
        }
    }
    Ok(n)
}

/// Copies one file over another (a read-only target is replaced). Nothing on the way to the source may be a link (a
/// junction in the kit's folder would let the elevated copy read another account's file into the install folder).
pub fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    if !no_link_on_way(from) {
        return Err(io::Error::other(format!(
            "{} is, or is reached through, a link: not copied",
            from.display()
        )));
    }
    clear_readonly(to);
    std::fs::copy(from, to).map(|_| ())
}

// ---- Permissions ---------------------------------------------------------------------------------------

/// A security descriptor `GetNamedSecurityInfoW` or the SDDL parser made, freed with `LocalFree`.
struct Sd(PSECURITY_DESCRIPTOR);

impl Drop for Sd {
    fn drop(&mut self) {
        // SAFETY: the descriptor was allocated by the system for this value.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0.0)));
        }
    }
}

fn sid_string(sid: PSID) -> Option<String> {
    let mut s = PWSTR::null();
    // SAFETY: a valid SID; the string is freed with LocalFree.
    unsafe {
        ConvertSidToStringSidW(sid, &mut s).ok()?;
        let out = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        out
    }
}

/// A file or folder's owner, whether its permissions are protected from inheritance, and its allow entries.
pub fn security(path: &Path) -> io::Result<(String, bool, Vec<Ace>)> {
    let p = HSTRING::from(path.as_os_str());
    let mut owner = PSID::default();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the out pointers point into `sd`, which is freed by `Sd`; nothing is read after it is dropped.
    unsafe {
        ok(GetNamedSecurityInfoW(
            &p,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            Some(&mut dacl),
            None,
            &mut sd,
        ))?;
        let sd = Sd(sd);
        let owner_sid = sid_string(owner).unwrap_or_default();
        let mut control = 0u16;
        let mut revision = 0u32;
        let _ = GetSecurityDescriptorControl(sd.0, &mut control, &mut revision);
        let protected = control & SE_DACL_PROTECTED.0 != 0;
        let mut aces = Vec::new();
        if !dacl.is_null() {
            for i in 0..(*dacl).AceCount {
                let mut ace: *mut c_void = std::ptr::null_mut();
                if GetAce(dacl, u32::from(i), &mut ace).is_err() {
                    continue;
                }
                let header = &*(ace as *const windows::Win32::Security::ACE_HEADER);
                match header.AceType {
                    // ACCESS_ALLOWED_ACE_TYPE and ACCESS_ALLOWED_CALLBACK_ACE_TYPE: the same layout
                    0 | 9 => {}
                    // Object and callback-object allow entries: read as anyone allowed everything (fails closed)
                    5 | 11 => {
                        aces.push(Ace {
                            sid: "S-1-1-0".into(),
                            mask: 0x1000_0000,
                            applies_here: true,
                        });
                        continue;
                    }
                    _ => continue, // deny entries only take rights away
                }
                let allowed = &*(ace as *const ACCESS_ALLOWED_ACE);
                let sid = PSID((&raw const allowed.SidStart).cast_mut().cast());
                aces.push(Ace {
                    sid: sid_string(sid).unwrap_or_default(),
                    mask: allowed.Mask,
                    applies_here: u32::from(header.AceFlags) & INHERIT_ONLY_ACE.0 == 0,
                });
            }
        } else {
            // A null DACL lets everyone do anything
            aces.push(Ace {
                sid: "S-1-1-0".into(),
                mask: 0x1000_0000,
                applies_here: true,
            });
        }
        Ok((owner_sid, protected, aces))
    }
}

/// The account running this process (its SID as text).
pub fn current_user_sid() -> Option<String> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    // SAFETY: the token handle is closed below; the buffer is sized by the first call.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let mut len = 0u32;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
        // u64 words: TOKEN_USER holds a pointer and must be 8-byte aligned
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        let got = GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr().cast()), len, &mut len);
        let _ = windows::Win32::Foundation::CloseHandle(token);
        got.ok()?;
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        sid_string(user.User.Sid)
    }
}

/// `Test-AdminOwned`, stricter: owned by Administrators, SYSTEM or TrustedInstaller. Not the account running the
/// installer: elevated, it has the player's own SID, which a program they run unelevated has too.
pub fn admin_owned(path: &Path) -> bool {
    let Ok((owner, _, _)) = security(path) else {
        return false;
    };
    folder::TRUSTED_SIDS.contains(&owner.as_str())
}

/// `Test-AdminOnlyAcl`.
pub fn admin_only_acl(path: &Path) -> bool {
    security(path).is_ok_and(|(owner, protected, aces)| folder::admin_only(protected, &owner, &aces))
}

fn admin_only_descriptor() -> io::Result<Sd> {
    let sddl = HSTRING::from(folder::ADMIN_ONLY_SDDL);
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the string outlives the call; the descriptor is freed by `Sd`.
    unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&sddl, SDDL_REVISION_1, &mut sd, None) }
        .map_err(io::Error::other)?;
    Ok(Sd(sd))
}

/// Makes a folder with Program Files' kind of permissions from the start (`[IO.Directory]::CreateDirectory($full,
/// (New-AdminOnlyAcl))`). An error when it is there already.
pub fn create_admin_only_dir(path: &Path) -> io::Result<()> {
    let sd = admin_only_descriptor()?;
    let attrs = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0.0,
        bInheritHandle: false.into(),
    };
    let p = HSTRING::from(path.as_os_str());
    // SAFETY: the descriptor lives until after the call.
    unsafe { CreateDirectoryW(&p, Some(&attrs)) }.map_err(io::Error::other)
}

/// `Set-Acl ... (New-AdminOnlyAcl)`: gives a folder Program Files' kind of permissions (owner Administrators, not
/// inherited).
pub fn set_admin_only(path: &Path) -> io::Result<()> {
    let sd = admin_only_descriptor()?;
    // SAFETY: the pointers point into the descriptor, which lives until after the call.
    unsafe {
        let mut present = false.into();
        let mut defaulted = false.into();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        GetSecurityDescriptorDacl(sd.0, &mut present, &mut dacl, &mut defaulted).map_err(io::Error::other)?;
        let mut owner = PSID::default();
        GetSecurityDescriptorOwner(sd.0, &mut owner, &mut defaulted).map_err(io::Error::other)?;
        let p = HSTRING::from(path.as_os_str());
        ok(SetNamedSecurityInfoW(
            &p,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            Some(owner),
            None,
            Some(dacl),
            None,
        ))
    }
}

/// `Get-AdminDataFolder`: true when the elevated installer may write a file in `folder` (such as
/// `C:\ProgramData\KafkaTTS`, which any user could make first, as a link). One a user made first (owned by them, or
/// a link on the way) is put aside by a rename (nothing in it is followed or written) and a fresh one is made with
/// Program Files' kind of permissions; one already there and owned by administrators is given them.
pub fn admin_data_folder(folder: &Path) -> bool {
    if folder.exists() && (!no_link_on_way(folder) || !admin_owned(folder)) {
        let name = folder
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let aside = folder.with_file_name(format!("{name}.untrusted-{}", std::process::id()));
        if std::fs::rename(folder, &aside).is_err() {
            return false;
        }
    }
    if !folder.exists() {
        if let Some(parent) = folder.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if create_admin_only_dir(folder).is_err() {
            return false;
        }
    }
    if !no_link_on_way(folder) || !admin_owned(folder) {
        return false;
    }
    if !admin_only_acl(folder) && set_admin_only(folder).is_err() {
        return false;
    }
    no_link_on_way(folder) && admin_only_acl(folder)
}

/// The first folder above `path` (outside Program Files) that a user who is not an administrator could rename
/// or replace, or `None` (the deferred item of PR #57: "user-renamable parents of a custom folder").
pub fn open_parent(path: &str) -> Option<String> {
    for up in folder::ancestors(path) {
        let p = PathBuf::from(&up);
        if !p.exists() {
            continue; // made by the installer, with its parent checked
        }
        let is_root = folder::is_drive_root(&up);
        match security(&p) {
            Ok((owner, _, aces)) if folder::parent_is_safe(&owner, &aces, is_root) => {}
            _ => return Some(up),
        }
    }
    None
}

/// The file system of a path's drive (`NTFS`, `ReFS`, `FAT32`, `exFAT`), or empty.
pub fn drive_format(path: &str) -> String {
    let root = folder::path_root(path);
    if root.is_empty() {
        return String::new();
    }
    let r = HSTRING::from(root);
    let mut name = [0u16; 64];
    // SAFETY: the buffers are sized; the root string outlives the call.
    unsafe {
        if GetVolumeInformationW(&r, None, None, None, None, Some(&mut name)).is_err() {
            return String::new();
        }
    }
    let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    String::from_utf16_lossy(&name[..len])
}

/// A known folder (`FOLDERID_ProgramFiles`, `FOLDERID_ProgramData`, `FOLDERID_Windows`...), read from the
/// shell and never from an environment variable a user could set before the installer was elevated.
pub fn known_folder(id: &windows::core::GUID) -> io::Result<String> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: the returned string is freed with CoTaskMemFree.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).map_err(io::Error::other)?;
        let s = p.to_string().map_err(io::Error::other);
        CoTaskMemFree(Some(p.0.cast()));
        s
    }
}

pub fn program_files() -> String {
    known_folder(&windows::Win32::UI::Shell::FOLDERID_ProgramFiles).unwrap_or_else(|_| r"C:\Program Files".into())
}

pub fn program_data() -> String {
    known_folder(&windows::Win32::UI::Shell::FOLDERID_ProgramData).unwrap_or_else(|_| r"C:\ProgramData".into())
}

pub fn windows_dir() -> String {
    known_folder(&windows::Win32::UI::Shell::FOLDERID_Windows).unwrap_or_else(|_| r"C:\Windows".into())
}

/// A program in `System32` by its full path (never whatever the PATH finds first).
pub fn system32(exe: &str) -> PathBuf {
    PathBuf::from(windows_dir()).join("System32").join(exe)
}

/// A path made full (`GetFullPathNameW`: relative parts and `..` resolved, `/` turned into `\`), without a trailing
/// backslash. A `\\?\` or `\\.\` device path is refused: every check here reads plain Win32 paths.
pub fn full_path(path: &str) -> io::Result<String> {
    use windows::Win32::Storage::FileSystem::GetFullPathNameW;
    let t = path.trim();
    let device = [r"\\?\", r"\\.\", "//?/", "//./"].iter().any(|p| t.starts_with(p));
    if t.is_empty() || device {
        return Err(io::Error::other("not a plain folder path"));
    }
    let w = HSTRING::from(t);
    // SAFETY: the buffer is sized by the first call.
    unsafe {
        let n = GetFullPathNameW(&w, None, None);
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0u16; n as usize];
        let got = GetFullPathNameW(&w, Some(&mut buf), None);
        if got == 0 || got as usize >= buf.len() {
            return Err(io::Error::last_os_error());
        }
        Ok(folder::trim_dir(&String::from_utf16_lossy(&buf[..got as usize])))
    }
}

/// Makes the folders above a custom install folder that are not there yet, each with Program Files' kind of
/// permissions (one made with inherited ones could be renamed by any user), then checks the whole way again.
pub fn create_parents_admin_only(path: &str) -> io::Result<()> {
    let mut missing: Vec<String> = folder::ancestors(path)
        .into_iter()
        .filter(|a| !Path::new(a).exists())
        .collect();
    missing.reverse(); // the highest first
    for m in missing {
        if let Err(e) = create_admin_only_dir(Path::new(&m))
            && !Path::new(&m).is_dir()
        {
            return Err(e);
        }
    }
    match open_parent(path) {
        Some(p) => Err(io::Error::other(format!(
            "{p} can be renamed or replaced by a user who is not an administrator"
        ))),
        None => Ok(()),
    }
}

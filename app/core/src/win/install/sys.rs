//! The installer's low-level Windows calls: the registry beyond the app's own settings, files and folders that
//! never follow a link a user made (`Get-ReparseTag`, `Test-NoReparsePoint`, `Test-SafeUserPath`,
//! `Write-UserFile`, `Remove-KitTree`, `Get-LinksInside`), and folder permissions (`Test-AdminOwned`,
//! `Test-AdminOnlyAcl`, `New-AdminOnlyAcl`, `Get-AdminDataFolder`, the parents of a custom folder).

use std::ffi::{OsString, c_void};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HLOCAL, LocalFree, WIN32_ERROR};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
    SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACL, DACL_SECURITY_INFORMATION, GetAce, GetSecurityDescriptorControl,
    GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, INHERIT_ONLY_ACE, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_BACKUP_NAME, SE_DACL_PROTECTED,
    SE_RESTORE_NAME, SE_TAKE_OWNERSHIP_NAME, SECURITY_ATTRIBUTES, SetKernelObjectSecurity,
};
use windows::Win32::Storage::FileSystem::{CreateDirectoryW, GetVolumeInformationW};
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS, KEY_READ, KEY_WOW64_64KEY, REG_OPTION_NON_VOLATILE, RegCloseKey,
    RegCopyTreeW, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegEnumKeyExW, RegOpenKeyExW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

use crate::install::folder::{self, Ace};
use crate::install::{ours, rules};
use crate::win::OwnedHandle;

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

/// WoW hides Windows voices while this subkey exists. Preserve all
/// values, children and permissions together, under a fresh sibling name
/// in the same user's hive. RegRenameKey refuses an existing name.
pub fn set_aside_wine(sid: &str) -> io::Result<String> {
    use windows::Win32::System::Registry::HKEY_USERS;
    let when = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let backup = format!("Wine-Koaxia-backup-{when}");
    keep_wine_key(HKEY_USERS, &format!(r"{sid}\Software"), &backup)?;
    Ok(backup)
}

fn keep_wine_key(hive: HKEY, parent: &str, backup: &str) -> io::Result<()> {
    use windows::Win32::System::Registry::{KEY_WRITE, RegRenameKey};
    let key = open(hive, parent, KEY_WRITE)?;
    let original = HSTRING::from("Wine");
    let new = HSTRING::from(backup);
    // SAFETY: both subkey names and the open parent live through this call.
    ok(unsafe { RegRenameKey(key.0, &original, &new) })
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
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, OPEN_EXISTING,
    };
    let text = path.to_string_lossy();
    let trimmed = if text.len() > 3 {
        text.trim_end_matches('\\')
    } else {
        &text
    };
    let wide = wide_path(Path::new(trimmed));
    // SAFETY: a handle opened for attributes only, closed by OwnedHandle.
    unsafe {
        let h = CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES,
            SHARE_ALL,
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
        OwnedHandle::new(h).map_or(u32::MAX, |h| tag_of(&h))
    }
}

/// [`reparse_tag`] of what is open.
fn tag_of(h: &OwnedHandle) -> u32 {
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FileAttributeTagInfo,
        GetFileInformationByHandle, GetFileInformationByHandleEx,
    };
    // SAFETY: an open handle; the structures are sized correctly.
    unsafe {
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
    reparse_tag(path) & NAME_SURROGATE != 0
}

/// Whether something that is no folder itself has this path: a file, or a link to a file, a folder or nowhere.
pub fn is_file_or_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_dir())
}

const NAME_SURROGATE: u32 = 0x2000_0000;

/// What others may do meanwhile with a file that is open here: everything.
const SHARE_ALL: u32 = {
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE};
    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
};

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

/// Where a file is made before it takes its place. Half of one of the kit's by that name is still known as the kit's
/// (`install::ours`).
pub fn new_beside(path: &Path) -> PathBuf {
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    PathBuf::from(new)
}

/// Has one of the installer's files made whole: `make` makes it beside its place, then it goes there. Whatever stops the
/// installer leaves the old file or the new one, never half of one. An error names the file. For folders that only administrators
/// can change ([`write_user_file`] for any other).
pub fn make_whole(path: &Path, make: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    let new = new_beside(path);
    remove_tree(&new)?;
    let done = make(&new).and_then(|()| replace_file(&new, path));
    done.map_err(|e| {
        let _ = std::fs::remove_file(&new);
        io::Error::new(e.kind(), format!("could not write {} ({e})", path.display()))
    })
}

/// Writes one of the installer's own files whole ([`make_whole`]), and on the disk first: a power cut takes no part of it.
pub fn write_file(path: &Path, text: &[u8]) -> io::Result<()> {
    make_whole(path, |new| {
        std::fs::write(new, text)?;
        let _ = flush_file(new);
        Ok(())
    })
}

/// `Write-UserFile`: writes a file in a folder a user can write, whole ([`write_file`]), and never through a link. It is made
/// beside its place as a new file, and only filled once it is known to be where its path says: that file, open, then keeps the
/// folder where it is (as an [`Anchor`] does) until it has its name. What had that name goes: of a hard link only that name.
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
    let new = new_beside(path);
    remove_user_file(&new)?;
    let made = Held::create(&new, windows_sys::Win32::Storage::FileSystem::FILE_GENERIC_WRITE, 0)?;
    let put = || {
        made.rename(path, true).or_else(|e| {
            // Windows before 10 1809, and other file systems than NTFS, replace no read-only file
            let there = std::fs::symlink_metadata(path);
            if !there.is_ok_and(|m| m.is_file() && m.permissions().readonly()) {
                return Err(e);
            }
            remove_user_file(path)?;
            made.rename(path, false)
        })
    };
    let done = made.fill(text).and_then(|()| patiently(put));
    if done.is_err() {
        let _ = made.delete();
    }
    done
}

/// A file or folder held open by a handle, checked to be where its path says ([`rules::same_place`]). Checking a path and
/// then deleting by the same path leaves a moment in which a program the player runs could put a junction on the way;
/// what is held is what was checked, whatever happens to the path meanwhile.
pub struct Held(OwnedHandle);

/// `path` in its long form (a short `RUNNER~1` name spelled out), or as it is when Windows does not know it.
pub fn long_path(path: &Path) -> PathBuf {
    use windows_sys::Win32::Storage::FileSystem::GetLongPathNameW;
    let short = wide_path(path);
    let mut buf = vec![0u16; 1024];
    loop {
        // SAFETY: a NUL-terminated string and a buffer passed with its length.
        let n = unsafe { GetLongPathNameW(short.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
        match n {
            0 => return path.to_path_buf(),
            n if n < buf.len() => return PathBuf::from(OsString::from_wide(&buf[..n])),
            n => buf.resize(n + 1, 0), // too small: `n` is the size it needs
        }
    }
}

/// A path for a Windows call. A long one gets the `\\?\` form: a plain one of 260 characters or more is "not found",
/// which would read as nothing there.
fn wide_path(path: &Path) -> Vec<u16> {
    let plain = path.as_os_str().encode_wide();
    let long = plain.clone().count() >= 248 && !path.to_string_lossy().starts_with('\\') && path.is_absolute();
    let prefix = if long { r"\\?\" } else { "" };
    prefix.encode_utf16().chain(plain).chain(std::iter::once(0)).collect()
}

/// Where an open file or folder really is, as Windows names it.
fn place_of(handle: &OwnedHandle) -> io::Result<String> {
    use windows_sys::Win32::Storage::FileSystem::{FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW, VOLUME_NAME_DOS};
    let mut buf = vec![0u16; 1024];
    loop {
        // SAFETY: an open handle and a buffer passed with its length.
        let n = unsafe {
            GetFinalPathNameByHandleW(
                handle.raw(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
            )
        } as usize;
        match n {
            0 => return Err(io::Error::last_os_error()),
            n if n < buf.len() => return Ok(String::from_utf16_lossy(&buf[..n])),
            n => buf.resize(n + 1, 0),
        }
    }
}

impl Held {
    /// Opens `path` itself (a link in its place as the link, never what it points at) with `rights`, others allowed
    /// `share`. An error when any folder on the way is a link: the handle is then somewhere else.
    fn open(path: &Path, rights: u32, share: u32) -> io::Result<Held> {
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, OPEN_EXISTING,
            SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
        };
        let wide = wide_path(path);
        // SAFETY: a NUL-terminated string that outlives the call; the handle is owned below. The security quality of
        // service keeps a named pipe someone linked here from acting as this administrator.
        let handle = OwnedHandle::new(unsafe {
            CreateFileW(
                wide.as_ptr(),
                rights | FILE_READ_ATTRIBUTES,
                share,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_BACKUP_SEMANTICS
                    | SECURITY_SQOS_PRESENT
                    | SECURITY_IDENTIFICATION,
                std::ptr::null_mut(),
            )
        })
        .ok_or_else(io::Error::last_os_error)?;
        let place = place_of(&handle)?;
        if !rules::same_place(&long_path(path).to_string_lossy(), &place) {
            return Err(io::Error::other(format!(
                "{} is reached through a link to another folder",
                path.display()
            )));
        }
        Ok(Held(handle))
    }

    /// Makes a new file, which nobody else can open until this is dropped: Windows then renames no folder on the way to it, and
    /// makes none of them a link. An error when something has that path, or when a folder on the way is a link; nothing stays
    /// there then.
    fn create(path: &Path, rights: u32, flags: u32) -> io::Result<Held> {
        use windows_sys::Win32::Storage::FileSystem::{
            CREATE_NEW, CreateFileW, DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        };
        let wide = wide_path(path);
        // SAFETY: a NUL-terminated string that outlives the call; the handle is owned below.
        let handle = OwnedHandle::new(unsafe {
            CreateFileW(
                wide.as_ptr(),
                rights | DELETE | FILE_READ_ATTRIBUTES,
                0,
                std::ptr::null(),
                CREATE_NEW,
                flags | FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        })
        .ok_or_else(io::Error::last_os_error)?;
        let held = Held(handle);
        let why = match place_of(&held.0) {
            Ok(place) if rules::same_place(&long_path(path).to_string_lossy(), &place) => return Ok(held),
            Ok(_) => io::Error::other(format!(
                "{} is reached through a link to another folder",
                path.display()
            )),
            Err(e) => e,
        };
        let _ = held.delete();
        Err(why)
    }

    /// Writes a file that is new ([`Held::create`]) and has the disk take it before anything else goes on. (Not every one can
    /// say that it has: a desktop may be on a server.)
    fn fill(&self, text: &[u8]) -> io::Result<()> {
        use std::io::Write as _;
        use std::os::windows::io::FromRawHandle as _;
        // SAFETY: an open handle, which stays this value's to close: the file that borrows it is never dropped.
        let mut file = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(self.0.raw()) });
        file.write_all(text)?;
        let _ = file.sync_all();
        Ok(())
    }

    /// Its attributes (`FILE_ATTRIBUTE_DIRECTORY`, `FILE_ATTRIBUTE_REPARSE_POINT`...).
    fn attributes(&self) -> io::Result<u32> {
        self.info().map(|info| info.dwFileAttributes)
    }

    fn info(&self) -> io::Result<windows_sys::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION> {
        // SAFETY: an open handle; the structure is plain data the call fills.
        unsafe {
            let mut info = std::mem::zeroed();
            if windows_sys::Win32::Storage::FileSystem::GetFileInformationByHandle(self.0.raw(), &mut info) == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(info)
        }
    }

    /// A folder, or a link to one.
    fn is_folder(&self) -> io::Result<bool> {
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
        Ok(self.attributes()? & FILE_ATTRIBUTE_DIRECTORY != 0)
    }

    /// Whether, and how, it is something elsewhere on the disk as well.
    fn leads_away(&self) -> io::Result<Option<Away>> {
        match tag_of(&self.0) {
            u32::MAX => Err(io::Error::other("what it is cannot be read")),
            tag if tag & NAME_SURROGATE != 0 => Ok(Some(Away::Link)),
            _ if self.is_folder()? || self.info()?.nNumberOfLinks <= 1 => Ok(None),
            _ => Ok(Some(Away::SecondName)),
        }
    }

    /// Gives what is held this owner and these permissions, and nothing else: what is inside a folder keeps its own.
    fn secure(&self, sddl: &str) -> io::Result<()> {
        let sd = descriptor(sddl)?;
        let what = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        // SAFETY: an open handle with WRITE_DAC and WRITE_OWNER; the descriptor lives until after the call.
        unsafe { SetKernelObjectSecurity(windows::Win32::Foundation::HANDLE(self.0.raw()), what, sd.0) }
            .map_err(io::Error::other)
    }

    /// Gives exactly what is held another path on the same disk, whatever its own path leads to by now. A file that has that
    /// path goes when this may go `over` it (a read-only one too, and one that others have open, if they let it be deleted);
    /// else, and when it is a folder, that is an error.
    fn rename(&self, to: &Path, over: bool) -> io::Result<()> {
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_RENAME_INFO, FileRenameInfo, FileRenameInfoEx, SetFileInformationByHandle,
        };
        // FILE_RENAME_FLAG_REPLACE_IF_EXISTS, _POSIX_SEMANTICS and _IGNORE_READONLY_ATTRIBUTE; the first alone is what
        // FileRenameInfo calls ReplaceIfExists
        const OVER: u32 = 1;
        const OVER_ANY: u32 = OVER | 2 | 0x40;
        let name = wide_path(to); // (with its NUL)
        let bytes = (name.len() - 1) * 2;
        let size = std::mem::offset_of!(FILE_RENAME_INFO, FileName) + bytes + 2;
        // u64 words: the structure holds a handle and must be 8-byte aligned
        let mut buffer = vec![0u64; size.max(size_of::<FILE_RENAME_INFO>()).div_ceil(8)];
        let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        // SAFETY: the buffer is as large as the structure with the whole name; the rest of it is zero, so the name is a full
        // path; the handle is open with DELETE.
        unsafe {
            (*info).FileNameLength = bytes as u32;
            let at = (&raw mut (*info).FileName).cast::<u16>();
            std::ptr::copy_nonoverlapping(name.as_ptr(), at, name.len());
            let renamed = |class, how| {
                (*info).Anonymous.Flags = how;
                SetFileInformationByHandle(self.0.raw(), class, info.cast(), size as u32) != 0
            };
            // Windows 10 1809 and later, on NTFS; then the old way
            if (over && renamed(FileRenameInfoEx, OVER_ANY)) || renamed(FileRenameInfo, if over { OVER } else { 0 }) {
                return Ok(());
            }
            Err(io::Error::last_os_error())
        }
    }

    /// Deletes exactly what is held: a file (read-only too), a link as a link, a folder only when it is empty.
    fn delete(self) -> io::Result<()> {
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY, FILE_BASIC_INFO, FILE_DISPOSITION_FLAG_DELETE,
            FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
            FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX, FileBasicInfo, FileDispositionInfo, FileDispositionInfoEx,
            SetFileInformationByHandle,
        };
        let now = FILE_DISPOSITION_INFO_EX {
            Flags: FILE_DISPOSITION_FLAG_DELETE
                | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
                | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
        };
        let plain = FILE_DISPOSITION_INFO { DeleteFile: true };
        // SAFETY: an open handle with DELETE; each structure is passed with its own size.
        unsafe {
            // The name goes at once, even while another program has the file open (Windows 10 1809 and later, NTFS)
            if SetFileInformationByHandle(
                self.0.raw(),
                FileDispositionInfoEx,
                (&raw const now).cast(),
                size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
            ) != 0
            {
                return Ok(());
            }
            let first = io::Error::last_os_error();
            // Older Windows and other file systems: when the last handle to it closes, and not while it is read-only
            // (a time of 0 leaves that time as it is)
            let basic = FILE_BASIC_INFO {
                CreationTime: 0,
                LastAccessTime: 0,
                LastWriteTime: 0,
                ChangeTime: 0,
                FileAttributes: FILE_ATTRIBUTE_NORMAL,
            };
            if self.attributes().is_ok_and(|a| a & FILE_ATTRIBUTE_READONLY != 0) {
                SetFileInformationByHandle(
                    self.0.raw(),
                    FileBasicInfo,
                    (&raw const basic).cast(),
                    size_of::<FILE_BASIC_INFO>() as u32,
                );
            }
            if SetFileInformationByHandle(
                self.0.raw(),
                FileDispositionInfo,
                (&raw const plain).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            ) != 0
            {
                return Ok(());
            }
            Err(first)
        }
    }
}

/// Deletes a file in a folder a user can write (`Test-SafeUserPath`, then `Remove-Item`), through a handle to it: never
/// through a link on the way. Whether there was one; a link in the file's place goes as a link, a folder only when it
/// is empty.
pub fn remove_user_file(path: &Path) -> io::Result<bool> {
    use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_WRITE_ATTRIBUTES};
    match Held::open(path, DELETE | FILE_WRITE_ATTRIBUTES, SHARE_ALL) {
        Ok(held) => held.delete().map(|()| true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// [`remove_user_file`] for a folder and everything in it, from the inside out. What is in use does not keep the rest; the first
/// such is the error. Nothing goes that is not where its path says: the folder it was listed in has become a link.
pub fn remove_user_tree(path: &Path) -> io::Result<()> {
    let mut stays = Ok(());
    if !is_link(path) && path.is_dir() {
        for entry in std::fs::read_dir(path)? {
            stays = stays.and(remove_user_tree(&entry?.path()));
        }
    }
    stays?;
    match remove_user_file(path) {
        Ok(_) => Ok(()),
        Err(e) => Err(io::Error::new(
            e.kind(),
            format!("could not remove {} (is it in use?): {e}", path.display()),
        )),
    }
}

/// Moves a file or folder within its disk, through a handle to it: never what a link on the way leads to. Not over something
/// that is there. The folder it goes into is the caller's to keep in place ([`anchor`]).
pub fn move_user_file(from: &Path, to: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::DELETE;
    Held::open(from, DELETE, SHARE_ALL)?.rename(to, false)
}

/// Keeps a folder of the installer's a folder, and where it is, until this is dropped: a file of its own is open in it, that
/// nobody else can delete. Windows makes a link only of an empty folder, and renames none with something open in it.
pub struct Anchor(#[allow(dead_code)] Held);

/// An [`Anchor`] in `dir`; an error when that is, or is reached through, a link.
pub fn anchor(dir: &Path) -> io::Result<Anchor> {
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_FLAG_DELETE_ON_CLOSE};
    let file = dir.join(format!("~{}.tmp", std::process::id()));
    Held::create(&file, 0, FILE_ATTRIBUTE_HIDDEN | FILE_FLAG_DELETE_ON_CLOSE).map(Anchor)
}

/// The end of a file in a folder a user can write (`Read-UserFile`), at most `max` bytes: `None` when it is, or is reached
/// through, a link, or has a second name. What an administrator reads goes into a log that every account can read.
pub fn read_user_file(path: &Path, max: u64) -> Option<Vec<u8>> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    use std::os::windows::io::FromRawHandle as _;
    use windows_sys::Win32::Storage::FileSystem::FILE_GENERIC_READ;
    let held = Held::open(path, FILE_GENERIC_READ, SHARE_ALL).ok()?;
    if held.is_folder().ok()? || held.leads_away().ok()?.is_some() {
        return None;
    }
    let handle = std::mem::ManuallyDrop::new(held);
    // SAFETY: the handle is open, and from here on the file's alone (the `Held` it came from is never dropped).
    let mut file = unsafe { std::fs::File::from_raw_handle(handle.0.raw().cast()) };
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(max))).ok()?;
    let mut said = Vec::new();
    file.take(max).read_to_end(&mut said).ok()?;
    Some(said)
}

/// Stops when `path` is not where it says it is.
pub fn is_in_place(path: &Path) -> io::Result<()> {
    Held::open(path, 0, SHARE_ALL).map(drop)
}

/// Holds a folder in place while the installer works in it: until the value is dropped nobody can rename, delete or
/// replace it, nor a folder above it (Windows does not rename a folder with something open below it). An error when it
/// is, or is reached through, a link. What is inside can change as before.
pub fn pin_dir(path: &Path) -> io::Result<Held> {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_LIST_DIRECTORY, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    // Not shared for deletion: that is what keeps it in place
    let held = Held::open(path, FILE_LIST_DIRECTORY, FILE_SHARE_READ | FILE_SHARE_WRITE)?;
    let kind = held.attributes()?;
    if kind & FILE_ATTRIBUTE_DIRECTORY == 0 {
        return Err(io::Error::other(format!("{} is not a folder", path.display())));
    }
    if kind & FILE_ATTRIBUTE_REPARSE_POINT != 0 && is_link(path) {
        return Err(io::Error::other(format!(
            "{} is a link to another folder",
            path.display()
        )));
    }
    Ok(held)
}

/// What a Python that is in use means for the rest of its folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InUse {
    /// It stays with it, for the next install: half a Python does not pass for a whole one.
    KeepsAll,
    /// It goes: this is an uninstall.
    KeepsItself,
}

/// Removes a pinned install folder and what is in it: emptied while the pin keeps it in place, then the folder itself (a link
/// put there in the last moment goes as a link). What is named in `last` goes at the end, its environment and its Python in the
/// order of [`empty`].
pub fn remove_pinned(path: &Path, pin: Held, last: &[&str], in_use: InUse) -> io::Result<()> {
    let whole = |part: &Path| match ["venv", "python"].iter().any(|name| part.ends_with(name)) {
        true => remove_tree_in_order(part, &ours::VENV_MARKS, in_use),
        false => remove_tree(part),
    };
    empty(path, last, in_use, &whole)?;
    drop(pin);
    remove_user_file(path).map(|_| ())
}

/// [`remove_tree`] in the order of [`empty`], what is named in `last` at the end: in a folder that only administrators can change.
pub fn remove_tree_in_order(path: &Path, last: &[&str], in_use: InUse) -> io::Result<()> {
    if !is_link(path) && path.is_dir() {
        empty(path, last, in_use, &remove_tree)?;
    }
    remove_tree(path)
}

/// [`remove_user_tree`] in the order of [`empty`], what is named in `last` at the end.
pub fn remove_user_tree_in_order(path: &Path, last: &[&str], in_use: InUse) -> io::Result<()> {
    if !is_link(path) && path.is_dir() {
        empty(path, last, in_use, &remove_user_tree)?;
    }
    remove_user_tree(path)
}

/// Everything in a folder goes, as far as it is not in use, but what is named in `names`, right in it.
pub fn remove_all_but(path: &Path, names: &[&str]) {
    for entry in std::fs::read_dir(path).into_iter().flatten().flatten() {
        if !names.iter().any(|name| entry.file_name().eq_ignore_ascii_case(name)) {
            let _ = remove_user_tree(&entry.path());
        }
    }
}

/// Empties a folder (`Remove-MarkedFolder`). A Python goes first, and one in use may keep the rest ([`InUse`]): half a Python, or
/// half an environment, does not pass for a whole one. Anything else in use does not keep the rest; the first such is the error. The
/// `names`, right in the folder, tell what the folder is: they go when nothing else is left, in this order, and one in use keeps
/// those after it. So the next run knows the folder as long as anything is in it.
fn empty(path: &Path, names: &[&str], in_use: InUse, remove: &dyn Fn(&Path) -> io::Result<()>) -> io::Result<()> {
    /// The interpreter right in a Python's folder, and the folder it is in in an environment.
    const PYTHON: [&str; 2] = ["python.exe", "Scripts"];
    let entries = std::fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()?;
    let place = |entry: &std::fs::DirEntry, among: &[&str]| {
        among
            .iter()
            .position(|name| entry.file_name().eq_ignore_ascii_case(name))
    };
    let (mut last, rest): (Vec<_>, Vec<_>) = entries.into_iter().partition(|entry| place(entry, names).is_some());
    let (python, rest): (Vec<_>, Vec<_>) = rest.into_iter().partition(|entry| place(entry, &PYTHON).is_some());
    let mut stays = Ok(());
    for entry in python {
        stays = stays.and(remove(&entry.path()));
    }
    if in_use == InUse::KeepsAll && stays.is_err() {
        return stays;
    }
    for entry in rest {
        stays = stays.and(remove(&entry.path()));
    }
    stays?;
    last.sort_by_key(|entry| place(entry, names));
    last.iter().try_for_each(|entry| remove(&entry.path()))
}

/// Everything written to the disk `path` is on so far is on it, no longer only in Windows' memory: a power cut takes none
/// of it back.
pub fn flush_disk(path: &Path) -> io::Result<()> {
    let root = crate::install::folder::path_root(&path.display().to_string());
    let volume = format!(r"\\.\{}", root.trim_end_matches('\\'));
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(volume)?
        .sync_all()
}

/// What was written into a key of HKLM so far is on the disk ([`flush_disk`]).
pub fn flush_key(path: &str) {
    if let Ok(key) = open(HKLM, path, KEY_ALL_ACCESS) {
        // SAFETY: the key is open.
        let _ = unsafe { windows::Win32::System::Registry::RegFlushKey(key.0) };
    }
}

/// One file just written is on the disk ([`flush_disk`]).
pub fn flush_file(path: &Path) -> io::Result<()> {
    std::fs::OpenOptions::new().write(true).open(path)?.sync_all()
}

/// What was just copied to `path` is on its disk ([`flush_disk`]). Where Windows opens no disk (a drive letter that stands for
/// a folder, a guard against programs that write to a disk) file by file, but for those it opens for nobody to write (a
/// read-only one). An error is the disk's own.
pub fn flush_copy(path: &Path) -> io::Result<()> {
    if flush_disk(path).is_ok() {
        return Ok(());
    }
    let files = match path.is_dir() {
        true => tree_sizes(path).into_iter().map(|(file, _)| path.join(file)).collect(),
        false => vec![path.to_path_buf()],
    };
    for file in files {
        if let Ok(file) = std::fs::OpenOptions::new().write(true).open(file) {
            file.sync_all()?;
        }
    }
    Ok(())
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
        return std::fs::remove_file(path).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!("could not remove {} (is it in use?): {e}", path.display()),
            )
        });
    }
    // (that stops at the first file in use: the rest goes all the same)
    std::fs::remove_dir_all(path).or_else(|_| remove_user_tree(path))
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

/// Every file in a folder's tree by its path in it, with its size (links are not followed).
pub fn tree_sizes(dir: &Path) -> Vec<(String, u64)> {
    let mut v = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                todo.push(p);
            } else if let Ok(m) = e.metadata() {
                v.push((
                    p.strip_prefix(dir).map(|r| r.display().to_string()).unwrap_or_default(),
                    m.len(),
                ));
            }
        }
    }
    v.sort();
    v
}

/// Copies a folder's tree (the kit's). A link in it is an error: a kit has none, and the elevated installer never reads
/// through one someone put there. (A OneDrive placeholder is no link: it reads as the file it stands for.)
pub fn copy_tree_files(from: &Path, to: &Path) -> io::Result<u64> {
    std::fs::create_dir_all(to)?;
    let mut n = 0;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let p = entry.path();
        let target = to.join(entry.file_name());
        if !is_link(&p) && p.is_dir() {
            n += copy_tree_files(&p, &target)?;
        } else {
            copy_file(&p, &target)?;
            n += 1;
        }
    }
    Ok(n)
}

/// Copies one file over another (a read-only target is replaced): under another name beside it first, then by that name,
/// so half a file never has it, and it is a new file: nobody who owned the old one, or has it open, can change it. Nothing
/// on the way to the source may be a link (a junction in the kit's folder would let the elevated copy read another
/// account's file into the install folder).
pub fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    copy_file_after(from, to, || Ok(()))
}

/// [`copy_file`], which puts the copy in its place only `after` something else, once it is whole.
pub fn copy_file_after(from: &Path, to: &Path, after: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    if !no_link_on_way(from) {
        return Err(io::Error::other(format!(
            "{} is, or is reached through, a link: not copied",
            from.display()
        )));
    }
    make_whole(to, |new| {
        std::fs::copy(from, new)?;
        clear_readonly(new);
        after()
    })
}

/// Gives a file another's name, in its place (a read-only one too).
pub fn replace_file(new: &Path, old: &Path) -> io::Result<()> {
    clear_readonly(old);
    patiently(|| std::fs::rename(new, old))
}

/// Puts a file in its place, for up to 3 s: a program that only looks at the one that is there (Explorer, the search index, an
/// antivirus) may let nobody replace it for a moment.
pub fn patiently(put: impl Fn() -> io::Result<()>) -> io::Result<()> {
    use std::time::{Duration, Instant};
    let from = Instant::now();
    loop {
        match put() {
            Err(_) if from.elapsed() < Duration::from_secs(3) => std::thread::sleep(Duration::from_millis(50)),
            done => return done,
        }
    }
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

/// A file or folder's owner, whether its permissions are protected from inheritance, and its allow entries. Of a link: those
/// of what it leads to ([`link_security`] has the link's own).
pub fn security(path: &Path) -> io::Result<(String, bool, Vec<Ace>)> {
    let p = HSTRING::from(path.as_os_str());
    // SAFETY: the string outlives the call, which fills what the pointers name.
    read_security(|owner, dacl, sd| unsafe {
        let what = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        GetNamedSecurityInfoW(&p, SE_FILE_OBJECT, what, Some(owner), None, Some(dacl), None, sd)
    })
}

/// [`security`] of a link itself.
fn link_security(path: &Path) -> io::Result<(String, bool, Vec<Ace>)> {
    use windows::Win32::Security::Authorization::GetSecurityInfo;
    let held = Held::open(path, windows_sys::Win32::Storage::FileSystem::READ_CONTROL, SHARE_ALL)?;
    // SAFETY: the handle is open for the call, which fills what the pointers name.
    read_security(|owner, dacl, sd| unsafe {
        let what = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        let handle = windows::Win32::Foundation::HANDLE(held.0.raw());
        GetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            what,
            Some(owner),
            None,
            Some(dacl),
            None,
            Some(sd),
        )
    })
}

/// Whether nobody but administrators may change a link, or could have put it there.
pub fn only_admins_link(link: &Path) -> bool {
    let made_by = link_security(link).is_ok_and(|(owner, _, aces)| folder::admins_only_write(&owner, &aces));
    made_by
        && link
            .parent()
            .is_some_and(|up| no_link_on_way(up) && only_admins_change(up))
}

fn read_security(
    get: impl FnOnce(&mut PSID, &mut *mut ACL, &mut PSECURITY_DESCRIPTOR) -> WIN32_ERROR,
) -> io::Result<(String, bool, Vec<Ace>)> {
    let mut owner = PSID::default();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the out pointers point into `sd`, which is freed by `Sd`; nothing is read after it is dropped.
    unsafe {
        ok(get(&mut owner, &mut dacl, &mut sd))?;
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

/// `Test-AdminOwned`, stricter: owned by Administrators, SYSTEM or TrustedInstaller. Not the account running the
/// installer: elevated, it has the player's own SID, which a program they run unelevated has too.
pub fn admin_owned(path: &Path) -> bool {
    let Ok((owner, _, _)) = security(path) else {
        return false;
    };
    folder::TRUSTED_SIDS.contains(&owner.as_str())
}

/// Whether nobody but administrators may change a file or folder ([`folder::admins_only_write`]).
pub fn only_admins_change(path: &Path) -> bool {
    security(path).is_ok_and(|(owner, _, aces)| folder::admins_only_write(&owner, &aces))
}

/// Whether nobody but administrators may put a file into a folder ([`folder::admins_only_add_files`]).
pub fn only_admins_add_files(path: &Path) -> bool {
    security(path).is_ok_and(|(owner, _, aces)| folder::admins_only_add_files(&owner, &aces))
}

/// `Test-AdminOnlyAcl`.
pub fn admin_only_acl(path: &Path) -> bool {
    security(path).is_ok_and(|(owner, protected, aces)| folder::admin_only(protected, &owner, &aces))
}

fn descriptor(sddl: &str) -> io::Result<Sd> {
    let sddl = HSTRING::from(sddl);
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the string outlives the call; the descriptor is freed by `Sd`.
    unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&sddl, SDDL_REVISION_1, &mut sd, None) }
        .map_err(io::Error::other)?;
    Ok(Sd(sd))
}

/// Makes a folder with Program Files' kind of permissions from the start (`[IO.Directory]::CreateDirectory($full,
/// (New-AdminOnlyAcl))`). An error when it is there already.
pub fn create_admin_only_dir(path: &Path) -> io::Result<()> {
    let sd = descriptor(folder::ADMIN_ONLY_SDDL)?;
    let attrs = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0.0,
        bInheritHandle: false.into(),
    };
    let p = HSTRING::from(path.as_os_str());
    // SAFETY: the descriptor lives until after the call.
    unsafe { CreateDirectoryW(&p, Some(&attrs)) }.map_err(io::Error::other)
}

/// While it lives, this administrator may open every file and folder, whatever its owner allows: a player's own can be
/// closed to administrators (`icacls` and Explorer's "take ownership" do the same).
pub struct EveryFile(());

impl EveryFile {
    pub fn open() -> EveryFile {
        Self::allow(true);
        EveryFile(())
    }

    fn allow(on: bool) {
        for name in [SE_BACKUP_NAME, SE_RESTORE_NAME, SE_TAKE_OWNERSHIP_NAME] {
            privilege(name, on);
        }
    }
}

impl Drop for EveryFile {
    fn drop(&mut self) {
        Self::allow(false);
    }
}

/// What this process and those it starts make from now on belongs to the administrators group. Windows sees to that for an
/// administrator's files, unless a policy of the PC gives them to the account: any program of the player's could then change
/// their permissions, and the installer would not trust what it has made itself (`Set-AdminOwner`).
pub fn files_belong_to_administrators() {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        CreateWellKnownSid, SetTokenInformation, TOKEN_ADJUST_DEFAULT, TOKEN_OWNER, TokenOwner,
        WinBuiltinAdministratorsSid,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let mut sid = [0u32; 17]; // SECURITY_MAX_SID_SIZE is 68 bytes
    let mut len = size_of_val(&sid) as u32;
    let group = PSID(sid.as_mut_ptr().cast());
    let owner = TOKEN_OWNER { Owner: group };
    // SAFETY: the SID's buffer is as large as any SID; it and the structure outlive the calls; the token is closed below.
    unsafe {
        let mut token = HANDLE::default();
        if CreateWellKnownSid(WinBuiltinAdministratorsSid, None, Some(group), &mut len).is_err()
            || OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_DEFAULT, &mut token).is_err()
        {
            return;
        }
        let size = size_of::<TOKEN_OWNER>() as u32;
        let _ = SetTokenInformation(token, TokenOwner, (&raw const owner).cast(), size);
        let _ = CloseHandle(token);
    }
}

/// Turns a right this elevated process holds on or off (they start turned off). Refused, nothing changes.
pub fn privilege(name: PCWSTR, on: bool) {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_PRIVILEGES_ATTRIBUTES,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let off = TOKEN_PRIVILEGES_ATTRIBUTES::default();
    // SAFETY: this process's own token, closed below; the structure and the name outlive the calls.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token).is_err() {
            return;
        }
        let mut new = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Attributes: if on { SE_PRIVILEGE_ENABLED } else { off },
                ..Default::default()
            }],
        };
        if LookupPrivilegeValueW(None, name, &mut new.Privileges[0].Luid).is_ok() {
            let _ = AdjustTokenPrivileges(token, false, Some(&new), 0, None, None);
        }
        let _ = CloseHandle(token);
    }
}

const TO_SECURE: u32 = {
    use windows_sys::Win32::Storage::FileSystem::{READ_CONTROL, WRITE_DAC, WRITE_OWNER};
    READ_CONTROL | WRITE_DAC | WRITE_OWNER
};

/// Gives the folder itself Program Files' kind of permissions ([`lock_tree`] does what is in it).
pub fn lock_folder(path: &Path) -> io::Result<()> {
    Held::open(path, TO_SECURE, SHARE_ALL)?.secure(folder::ADMIN_ONLY_SDDL)
}

/// What in a folder is something elsewhere on the disk as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Away {
    /// A junction or a symbolic link.
    Link,
    /// A file with a second name (a hard link), which can be anywhere on the disk: what is done to it here is done there.
    SecondName,
}

/// Gives everything in a locked folder that folder's permissions, from the top down (what `icacls /setowner` and `/reset`
/// with `/T` are for; but those go through a junction, `/L` or not). Each thing is opened first and changed by that handle
/// alone, once Windows has said that it is where its path says: nothing behind a link is touched, whenever the link was
/// made. A link goes itself. A file with a second name is left as it is. `away` hears of both. An empty folder goes too: a
/// program that has it open from before could still turn it into a link.
pub fn lock_tree(top: &Path, away: &mut dyn FnMut(&Path, Away)) -> io::Result<()> {
    for entry in std::fs::read_dir(top)? {
        let path = entry?.path();
        let named = |e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", path.display()));
        let held = match Held::open(&path, TO_SECURE, SHARE_ALL) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue, // gone since
            held => held.map_err(named)?,
        };
        if let Some(how) = held.leads_away().map_err(named)? {
            drop(held);
            if how == Away::Link {
                remove_user_file(&path).map_err(named)?;
            }
            away(&path, how);
        } else if held.is_folder().map_err(named)? {
            held.secure(folder::INHERITED_FOLDER_SDDL).map_err(named)?;
            drop(held);
            lock_tree(&path, away)?;
            if std::fs::read_dir(&path).map_err(named)?.next().is_none() {
                remove_user_file(&path).map_err(named)?;
            }
        } else {
            held.secure(folder::INHERITED_FILE_SDDL).map_err(named)?;
        }
    }
    Ok(())
}

/// `Set-Acl ... (New-AdminOnlyAcl)`: gives a folder Program Files' kind of permissions (owner Administrators, not
/// inherited).
pub fn set_admin_only(path: &Path) -> io::Result<()> {
    let sd = descriptor(folder::ADMIN_ONLY_SDDL)?;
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
/// Program Files' kind of permissions; one already there and owned by administrators is given them. A link above it is not
/// cured by that: nothing is made or put aside then.
pub fn admin_data_folder(folder: &Path) -> bool {
    if folder.parent().is_some_and(|up| !no_link_on_way(up)) {
        return false;
    }
    // Whether anything has the name, a link to nowhere included (`exists` follows a link and says no)
    let taken = || std::fs::symlink_metadata(folder).is_ok();
    if taken() && (!no_link_on_way(folder) || !admin_owned(folder)) {
        let name = folder
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let aside = folder.with_file_name(format!("{name}.untrusted-{}", std::process::id()));
        if std::fs::rename(folder, &aside).is_err() {
            return false;
        }
    }
    if !taken() {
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
    #[cfg(feature = "test-hooks")]
    if let Ok(stand_in) = std::env::var("KAFKA_APP_TEST_PROGRAM_FILES") {
        return stand_in;
    }
    known_folder(&windows::Win32::UI::Shell::FOLDERID_ProgramFiles).unwrap_or_else(|_| r"C:\Program Files".into())
}

/// `C:\ProgramData`, or where it really is ([`past_a_link`]).
pub fn program_data() -> String {
    past_a_link(program_data_by_name())
}

/// `C:\ProgramData` as Windows names it, a junction there or not.
pub fn program_data_by_name() -> String {
    known_folder(&windows::Win32::UI::Shell::FOLDERID_ProgramData).unwrap_or_else(|_| r"C:\ProgramData".into())
}

/// Where a folder of Windows' really is when the PC's owner has put a junction in its place (moved to another disk): only
/// an administrator could. Not when what it points at could be renamed by others, who could then put another in its place.
fn past_a_link(named: String) -> String {
    let real = real_path(&named);
    if folder::same_dir(&real, &named) || open_parent(&format!(r"{real}\x")).is_some() {
        named
    } else {
        real
    }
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
/// permissions (one made with inherited ones could be renamed by any user).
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
    Ok(())
}

/// The PC's 8-bit code pages: a console's, and a program's.
pub const OEM: u32 = windows::Win32::Globalization::CP_OEMCP;
pub const ANSI: u32 = windows::Win32::Globalization::CP_ACP;

/// Text in one of them.
pub fn in_code_page(text: &str, page: u32) -> Vec<u8> {
    use windows::Win32::Globalization::WideCharToMultiByte;
    let wide: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: the output buffer is sized by the first call.
    unsafe {
        let n = WideCharToMultiByte(page, 0, &wide, None, windows::core::PCSTR::null(), None);
        let mut buf = vec![0u8; n.max(0) as usize];
        WideCharToMultiByte(page, 0, &wide, Some(&mut buf), windows::core::PCSTR::null(), None);
        buf
    }
}

/// Bytes in one of them as text (what a console program wrote into a file). What is in no code page reads as U+FFFD.
pub fn from_code_page(bytes: &[u8], page: u32) -> String {
    use windows::Win32::Globalization::{MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
    if bytes.is_empty() {
        return String::new();
    }
    // SAFETY: the output buffer is sized by the first call, and the second writes at most that many.
    unsafe {
        let n = MultiByteToWideChar(page, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, None);
        let mut wide = vec![0u16; n.max(0) as usize];
        let n = MultiByteToWideChar(page, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, Some(&mut wide));
        wide.truncate(n.max(0) as usize);
        String::from_utf16_lossy(&wide)
    }
}

/// Whether a path is on another computer (a share, or a drive letter that stands for one).
pub fn is_remote(path: &str) -> bool {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    const DRIVE_REMOTE: u32 = 4;
    let root = folder::path_root(path);
    // SAFETY: the string outlives the call.
    root.starts_with(r"\\") || unsafe { GetDriveTypeW(&HSTRING::from(root)) } == DRIVE_REMOTE
}

/// Whether a drive's root (`D:\`) is there: a disk that was replaced or unplugged is not.
pub fn drive_there(root: &str) -> bool {
    Path::new(root).is_dir()
}

/// Where a folder really is, by its own path: one reached through a junction (an AppData moved to another disk), a
/// mounted folder or a substituted drive reads as the folder it stands for. As it is when that cannot be told, or when
/// it is on another computer.
pub fn real_path(path: &str) -> String {
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    let wide = wide_path(Path::new(path));
    // SAFETY: a NUL-terminated string that outlives the call; the handle, for attributes only, is owned.
    let handle = OwnedHandle::new(unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    });
    handle
        .and_then(|h| place_of(&h).ok())
        .and_then(|place| rules::plain_place(&place))
        .unwrap_or_else(|| path.to_string())
}

/// [`real_path`], also of what is not there yet: by the nearest folder above it that is.
pub fn real_path_to_be(path: &str) -> String {
    let there = |p: &str| std::fs::metadata(p).is_ok();
    if there(path) {
        return real_path(path);
    }
    folder::ancestors(path)
        .into_iter()
        .find(|up| there(up))
        .and_then(|up| {
            let rest = rules::under_dir(path, &up)?.trim_start_matches('\\').to_string();
            Some(format!(
                r"{}\{rest}",
                folder::trim_dir(&real_path(&up)).trim_end_matches('\\')
            ))
        })
        .unwrap_or_else(|| path.to_string())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A fresh folder for one test, by its long name (CI's `%TEMP%` has a short one in it).
    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kafka-sys-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        long_path(&d)
    }

    #[test]
    fn keeping_a_registry_tree_together_never_overwrites_a_previous_backup() {
        use crate::win::settings::{read_string, write_string};
        use windows::Win32::System::Registry::HKEY_CURRENT_USER as USER;
        let root = format!(r"Software\Koaxia-Trial-{}", std::process::id());
        assert!(!key_exists(USER, &root));
        let leaf = |name: &str| format!(r"{root}\{name}\child");
        write_string(USER, &leaf("Wine"), "one", "current").unwrap();
        write_string(USER, &leaf("kept"), "one", "earlier").unwrap();
        assert!(keep_wine_key(USER, &root, "kept").is_err());
        let read = |name: &str| read_string(USER, &leaf(name), "one");
        assert_eq!(read("Wine").as_deref(), Some("current"));
        keep_wine_key(USER, &root, "second").unwrap();
        assert_eq!(read("kept").as_deref(), Some("earlier"));
        assert_eq!(read("second").as_deref(), Some("current"));
        assert!(!key_exists(USER, &format!(r"{root}\Wine")));
        delete_tree(USER, &root).unwrap();
    }

    #[test]
    fn a_consoles_bytes_read_as_the_text_they_were() {
        assert_eq!(from_code_page(b"", OEM), "");
        assert_eq!(from_code_page(b"plain words: 12", OEM), "plain words: 12");
        // Whatever this PC's console page is, what it can write comes back as written
        let said = "Could not reach GitHub: 'api.github.com'";
        assert_eq!(from_code_page(&in_code_page(said, OEM), OEM), said);
        // Code page 850 (western Europe's console): the letter UTF-8 would have lost
        assert_eq!(from_code_page(b"aufgel\x94st", 850), "aufgel\u{f6}st");
    }

    /// Wine (a quick local run of these tests) has no junctions; every real Windows does.
    fn in_wine() -> bool {
        crate::win::settings::read_string(HKLM, r"SOFTWARE\Wine", "Version").is_some()
            || PathBuf::from(r"C:\windows\system32\winecfg.exe").exists()
    }

    /// A junction at `link` to `target`; false only under Wine.
    pub fn junction(link: &Path, target: &Path) -> bool {
        let made = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .is_ok_and(|o| o.status.success());
        assert!(made || in_wine(), "no junction could be made at {}", link.display());
        made && is_link(link)
    }

    #[test]
    fn a_users_file_goes_whatever_its_attributes_and_none_is_fine() {
        let d = dir("file");
        let f = d.join("app-quit.flag");
        std::fs::write(&f, "x").unwrap();
        let mut p = std::fs::metadata(&f).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(&f, p).unwrap();
        assert!(remove_user_file(&f).unwrap());
        assert!(!f.exists());
        assert!(!remove_user_file(&f).unwrap(), "nothing there any more");
        assert!(!remove_user_file(&d.join("no folder").join("x")).unwrap());
        // A folder with something in it is not a file to delete
        let sub = d.join("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("keep"), "x").unwrap();
        assert!(remove_user_file(&sub).is_err());
        assert!(sub.join("keep").is_file());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_file_behind_a_junction_is_never_deleted() {
        let d = dir("junction");
        let elsewhere = d.join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("app-quit.flag"), "not ours").unwrap();
        let link = d.join("KafkaTTS");
        if junction(&link, &elsewhere) {
            let why = remove_user_file(&link.join("app-quit.flag")).unwrap_err().to_string();
            assert!(why.contains("link"), "{why}");
            assert!(elsewhere.join("app-quit.flag").is_file());
            // The junction itself goes as a link, and what it points at stays
            assert!(remove_user_file(&link).unwrap());
            assert!(!link.exists() && elsewhere.join("app-quit.flag").is_file());
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_move_goes_by_the_thing_itself_and_never_over_another() {
        let d = dir("move");
        std::fs::create_dir(d.join("there")).unwrap();
        std::fs::write(d.join("a.txt"), "a").unwrap();
        std::fs::create_dir(d.join("folder")).unwrap();
        std::fs::write(d.join(r"folder\in it.txt"), "b").unwrap();
        move_user_file(&d.join("a.txt"), &d.join(r"there\a (2).txt")).unwrap();
        move_user_file(&d.join("folder"), &d.join(r"there\folder")).unwrap();
        assert!(!d.join("a.txt").exists() && !d.join("folder").exists());
        assert_eq!(std::fs::read_to_string(d.join(r"there\folder\in it.txt")).unwrap(), "b");
        // Something is there already
        std::fs::write(d.join("a.txt"), "another").unwrap();
        assert!(move_user_file(&d.join("a.txt"), &d.join(r"there\a (2).txt")).is_err());
        assert_eq!(std::fs::read_to_string(d.join(r"there\a (2).txt")).unwrap(), "a");
        // What a link on the way leads to is not moved
        if junction(&d.join("link"), &d.join("there")) {
            let why = move_user_file(&d.join(r"link\folder"), &d.join("taken")).unwrap_err();
            assert!(why.to_string().contains("link"), "{why}");
            assert!(d.join(r"there\folder").is_dir());
            assert!(anchor(&d.join("link")).is_err(), "nor is anything moved into one");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A stop while a file is written leaves the old one or the new one: neither way of writing touches what is there.
    #[test]
    fn a_file_is_replaced_whole_never_written_over() {
        use std::io::Read as _;
        use std::os::windows::fs::OpenOptionsExt as _;
        let d = dir("whole");
        let f = d.join("a.txt");
        let has = || std::fs::read_to_string(&f).unwrap();
        for write in [write_file, write_user_file] {
            write(&f, b"the old one").unwrap();
            // Open as a program that looks at it has it: this reads what is in that file, whatever has its name by then
            // (Wine replaces none that is open)
            let old = (!in_wine()).then(|| std::fs::File::open(&f).unwrap());
            write(&f, b"new").unwrap();
            assert_eq!(has(), "new");
            if let Some(mut old) = old {
                let mut still = String::new();
                old.read_to_string(&mut still).unwrap();
                assert_eq!(still, "the old one");
            }
            // A read-only one goes too
            let mut perm = std::fs::metadata(&f).unwrap().permissions();
            perm.set_readonly(true);
            std::fs::set_permissions(&f, perm).unwrap();
            write(&f, b"newer").unwrap();
            assert_eq!(has(), "newer");
            // One that nobody may replace stays whole; a half one that a stop left beside it is no obstacle, and goes
            std::fs::write(new_beside(&f), "half").unwrap();
            let held = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1) // FILE_SHARE_READ
                .open(&f)
                .unwrap();
            assert!(write(&f, b"x").is_err());
            drop(held);
            assert_eq!(has(), "newer");
            let names: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
            assert_eq!(names, ["a.txt"]);
            // A folder is no file to replace
            std::fs::create_dir(d.join("folder")).unwrap();
            assert!(write(&d.join("folder"), b"x").is_err() && d.join("folder").is_dir());
            std::fs::remove_dir(d.join("folder")).unwrap();
            std::fs::remove_file(&f).unwrap();
        }
        // In a folder of the user's: made with its folder, and never behind a link
        write_user_file(&d.join(r"new\b.txt"), b"b").unwrap();
        if junction(&d.join("link"), &d.join("new")) {
            assert!(write_user_file(&d.join(r"link\b.txt"), b"c").is_err());
            assert!(
                Held::create(&d.join(r"link\c.txt"), 0, 0).is_err(),
                "asked before or not"
            );
        }
        let there: Vec<_> = std::fs::read_dir(d.join("new"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(there, ["b.txt"]);
        assert_eq!(std::fs::read_to_string(d.join(r"new\b.txt")).unwrap(), "b");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn an_anchored_folder_stays_where_it_is() {
        let d = dir("anchor");
        let aside = d.join("set aside");
        std::fs::create_dir(&aside).unwrap();
        let held = anchor(&aside).unwrap();
        if !in_wine() {
            assert!(std::fs::rename(&aside, d.join("other")).is_err());
            assert!(
                std::fs::rename(&d, d.with_extension("other")).is_err(),
                "a folder above it"
            );
        }
        assert!(std::fs::remove_dir(&aside).is_err(), "it is not empty");
        std::fs::write(d.join("x"), "x").unwrap();
        move_user_file(&d.join("x"), &aside.join("x")).unwrap();
        drop(held);
        let names: Vec<_> = std::fs::read_dir(&aside)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names, ["x"], "nothing of its own is left");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_folder_is_one_whatever_path_leads_to_it() {
        let d = dir("real");
        std::fs::create_dir(d.join("there")).unwrap();
        let text = |p: PathBuf| p.display().to_string();
        assert_eq!(real_path_to_be(&text(d.join("there"))), text(d.join("there")));
        assert_eq!(
            real_path_to_be(&text(d.join(r"there\not yet\deeper"))),
            text(d.join(r"there\not yet\deeper"))
        );
        if junction(&d.join("link"), &d.join("there")) {
            assert_eq!(real_path_to_be(&text(d.join("link"))), text(d.join("there")));
            assert_eq!(
                real_path_to_be(&text(d.join(r"link\not yet"))),
                text(d.join(r"there\not yet"))
            );
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_pinned_folder_cannot_be_swapped_while_the_installer_works_in_it() {
        let d = dir("pin");
        let games = d.join("Games");
        let kit = games.join("Koaxia");
        std::fs::create_dir_all(&kit).unwrap();
        let pin = pin_dir(&kit).unwrap();
        assert!(std::fs::rename(&kit, games.join("aside")).is_err(), "the folder itself");
        if !in_wine() {
            // What makes a folder the player could rename safe to install into while it is held
            assert!(std::fs::rename(&games, d.join("aside")).is_err(), "a folder above it");
        }
        assert!(std::fs::remove_dir(&kit).is_err());
        assert!(kit.is_dir());
        // The installer (and anyone) still works inside it
        std::fs::write(kit.join("a.txt"), "x").unwrap();
        std::fs::create_dir(kit.join("server")).unwrap();
        std::fs::rename(kit.join("a.txt"), kit.join("b.txt")).unwrap();
        std::fs::remove_file(kit.join("b.txt")).unwrap();
        remove_tree(&kit.join("server")).unwrap();
        drop(pin);
        std::fs::rename(&kit, games.join("aside")).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Deeper than 260 characters a plain path is "not found": a link there must still be seen.
    #[test]
    fn a_link_deep_down_is_found() {
        let d = dir("deep");
        let mut deep = d.clone();
        for _ in 0..12 {
            deep.push("a-folder-with-a-long-name");
        }
        std::fs::create_dir_all(&deep).unwrap();
        assert!(deep.as_os_str().len() > 260);
        assert_eq!(reparse_tag(&deep), 0);
        assert!(links_inside(&d, &[]).is_empty());
        let near = d.join("link");
        if junction(&near, &d.join("a-folder-with-a-long-name")) {
            // (mklink takes no path that long: a junction near the top, moved down)
            std::fs::rename(&near, deep.join("link")).unwrap();
            assert!(is_link(&deep.join("link")));
            assert_eq!(links_inside(&d, &[]).len(), 1);
        }
        remove_tree(&d).unwrap();
    }

    #[test]
    fn a_pin_is_only_given_on_the_real_folder() {
        let d = dir("pin-link");
        let real = d.join("real");
        std::fs::create_dir_all(real.join("sub")).unwrap();
        assert!(pin_dir(&d.join("missing")).is_err());
        std::fs::write(d.join("file"), "x").unwrap();
        assert!(pin_dir(&d.join("file")).is_err());
        let link = d.join("link");
        if junction(&link, &real) {
            assert!(pin_dir(&link).is_err(), "a junction in the folder's place");
            assert!(pin_dir(&link.join("sub")).is_err(), "a junction on the way");
        }
        assert!(pin_dir(&real.join("sub")).is_ok());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn emptying_a_pinned_folder_leaves_what_its_links_point_at() {
        let d = dir("empty");
        let kit = d.join("KafkaTTS");
        std::fs::create_dir_all(kit.join("server").join("kafkatts")).unwrap();
        std::fs::write(kit.join("server").join("x.py"), "x").unwrap();
        let theirs = d.join("theirs");
        std::fs::create_dir(&theirs).unwrap();
        std::fs::write(theirs.join("save.dat"), "x").unwrap();
        junction(&kit.join("models"), &theirs);
        remove_pinned(&kit, pin_dir(&kit).unwrap(), &[], InUse::KeepsAll).unwrap();
        assert!(!kit.exists());
        assert!(theirs.join("save.dat").is_file());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// What tells the next run whose folder it is goes last, and stays while anything else does.
    #[test]
    fn a_folder_that_cannot_go_whole_keeps_its_marks() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let d = dir("marks");
        let kit = d.join("KafkaTTS");
        std::fs::create_dir_all(kit.join("venv")).unwrap();
        for file in ["Kafka_SAPI.dll", "a.txt", "kit-version.txt", r"venv\in use.pyd"] {
            std::fs::write(kit.join(file), "x").unwrap();
        }
        let open = |file: &Path| {
            let mut how = std::fs::OpenOptions::new();
            how.read(true).share_mode(0).open(file).unwrap()
        };
        let in_use = open(&kit.join(r"venv\in use.pyd"));
        let last = ["kafka_sapi.dll", "kit-version.txt"];
        let clear = || remove_pinned(&kit, pin_dir(&kit).unwrap(), &last, InUse::KeepsAll);
        assert!(clear().is_err());
        let mut left: Vec<String> = tree_sizes(&kit).into_iter().map(|(file, _)| file).collect();
        left.sort();
        assert_eq!(left, ["Kafka_SAPI.dll", "kit-version.txt", r"venv\in use.pyd"]);
        drop(in_use);
        // One of them in use keeps those that go after it
        let in_use = open(&kit.join("Kafka_SAPI.dll"));
        assert!(clear().is_err());
        assert_eq!(tree_sizes(&kit).len(), 2);
        drop(in_use);
        clear().unwrap();
        assert!(!kit.exists());
        // A Python that runs stays whole, but for an uninstall; one that has lost anything else has no interpreter any more
        let python = d.join("python");
        let [exe, dll, lib] = [r"python.exe", r"DLLs\a.dll", r"Lib\os.py"].map(|file| python.join(file));
        let put = || {
            for file in [&exe, &dll, &lib] {
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, "x").unwrap();
            }
        };
        for (busy, how, stays) in [
            (&exe, InUse::KeepsAll, vec![&exe, &dll, &lib]),
            (&exe, InUse::KeepsItself, vec![&exe]),
            (&dll, InUse::KeepsAll, vec![&dll]),
            (&lib, InUse::KeepsItself, vec![&lib]),
        ] {
            put();
            let in_use = open(busy);
            assert!(remove_user_tree_in_order(&python, &[], how).is_err());
            let left: Vec<&PathBuf> = [&exe, &dll, &lib].into_iter().filter(|file| file.exists()).collect();
            assert_eq!(left, stays, "{} in use, {how:?}", busy.display());
            drop(in_use);
        }
        remove_user_tree_in_order(&python, &[], InUse::KeepsAll).unwrap();
        assert!(!python.exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// In an install folder an environment and a Python go in that order too, and one file in use keeps nothing else there.
    #[test]
    fn an_uninstall_takes_all_it_can() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let d = dir("for-good");
        let kit = d.join("Koaxia TTS");
        let files = [
            r"assets\a.png",
            r"models\one\config.json",
            r"models\one\model.safetensors",
            r"models\two\config.json",
            r"python\DLLs\a.dll",
            r"python\python.exe",
            r"venv\.kafka-ok",
            r"venv\Lib\torch\a.dll",
            r"venv\Lib\torch\b.dll",
            r"venv\Scripts\python.exe",
            r"venv\Scripts\pythonw.exe",
            r"venv\pyvenv.cfg",
        ];
        let marks = [r"venv\.kafka-ok", r"venv\pyvenv.cfg"];
        for (busy, how, stays) in [
            (r"models\one\config.json", InUse::KeepsAll, &[][..]),
            (r"venv\Lib\torch\a.dll", InUse::KeepsAll, &marks[..]),
            (r"venv\Scripts\python.exe", InUse::KeepsItself, &marks[..]),
            (r"python\python.exe", InUse::KeepsItself, &[][..]),
        ] {
            for file in files {
                let file = kit.join(file);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, "x").unwrap();
            }
            let mut open = std::fs::OpenOptions::new();
            let in_use = open.read(true).share_mode(0).open(kit.join(busy)).unwrap();
            let why = remove_pinned(&kit, pin_dir(&kit).unwrap(), &[], how).unwrap_err();
            assert!(why.to_string().contains(busy), "{why}");
            let mut want: Vec<&str> = std::iter::once(busy).chain(stays.iter().copied()).collect();
            want.sort_unstable();
            let left: Vec<String> = tree_sizes(&kit).into_iter().map(|(file, _)| file).collect();
            assert_eq!(left, want, "{busy} in use, {how:?}");
            drop(in_use);
        }
        remove_pinned(&kit, pin_dir(&kit).unwrap(), &[], InUse::KeepsAll).unwrap();
        assert!(!kit.exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_data_folder_that_is_a_dead_link_is_put_aside() {
        let d = dir("data");
        let data = d.join("KafkaTTS");
        let gone = d.join("gone");
        std::fs::create_dir(&gone).unwrap();
        if junction(&data, &gone) {
            std::fs::remove_dir(&gone).unwrap();
            // Only an administrator can make the admin-only folder (CI's runner is one)
            if crate::win::install::run::is_admin() {
                assert!(admin_data_folder(&data));
                assert!(admin_only_acl(&data) && !is_link(&data));
            }
        }
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let _ = std::fs::remove_dir(e.path());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// What `icacls /T` is not good for: it goes through a junction, with `/L` too.
    #[test]
    fn locking_a_folder_changes_nothing_behind_its_links() {
        if !crate::win::install::run::is_admin() {
            return; // (CI's runner is one)
        }
        let d = dir("lock");
        let (kit, theirs) = (d.join("kit"), d.join("theirs"));
        let (model, save) = (kit.join("models").join("one"), theirs.join("save.dat"));
        for folder in [&model, &theirs, &kit.join("empty").join("too")] {
            std::fs::create_dir_all(folder).unwrap();
        }
        for file in [&model.join("weights.bin"), &kit.join("notes.txt"), &save] {
            std::fs::write(file, "x").unwrap();
        }
        let link = kit.join("models").join("linked");
        let second = kit.join("second name.dat");
        std::fs::hard_link(&save, &second).unwrap();
        let linked = junction(&link, &theirs);
        let before = (security(&theirs).unwrap(), security(&save).unwrap());
        assert!(!only_admins_change(&model.join("weights.bin")));
        lock_folder(&kit).unwrap();
        let mut away = Vec::new();
        lock_tree(&kit, &mut |p, how| away.push((p.to_path_buf(), how))).unwrap();
        away.sort_by_key(|(p, _)| p.clone());
        assert!(admin_only_acl(&kit), "{:?}", security(&kit));
        for inside in [
            &kit.join("models"),
            &model,
            &model.join("weights.bin"),
            &kit.join("notes.txt"),
        ] {
            assert!(
                only_admins_change(inside),
                "{} {:?}",
                inside.display(),
                security(inside)
            );
        }
        let mut expected = Vec::new();
        expected.extend(linked.then_some((link.clone(), Away::Link)));
        expected.push((second.clone(), Away::SecondName));
        assert_eq!(away, expected);
        assert!(second.exists() && reparse_tag(&link) == 0 && !kit.join("empty").exists());
        assert_eq!((security(&theirs).unwrap(), security(&save).unwrap()), before);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_folder_that_turned_into_a_link_is_not_emptied() {
        let d = dir("tree");
        let (server, theirs) = (d.join("server"), d.join("theirs"));
        for file in [
            theirs.join("deep").join("save.dat"),
            d.join("old").join("deep").join("module.py"),
        ] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "x").unwrap();
        }
        if junction(&server, &theirs) {
            // (listed before anything could look at what it is)
            for listed in std::fs::read_dir(&server).unwrap().flatten() {
                assert!(remove_user_tree(&listed.path()).is_err());
            }
            assert!(theirs.join("deep").join("save.dat").is_file());
            remove_user_tree(&server).unwrap();
            assert!(reparse_tag(&server) == 0 && theirs.join("deep").is_dir());
        }
        remove_user_tree(&d.join("old")).unwrap();
        assert!(!d.join("old").exists());
        remove_user_tree(&d.join("old")).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_a_users_own_file_is_read() {
        let d = dir("read");
        let (logs, theirs) = (d.join("logs"), d.join("theirs"));
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::create_dir_all(&theirs).unwrap();
        std::fs::write(theirs.join("app.log"), "secret").unwrap();
        std::fs::write(logs.join("app.log"), "one\ntwo\nthree\n").unwrap();
        let read = |file: PathBuf| read_user_file(&file, 6).map(|b| String::from_utf8(b).unwrap());
        assert_eq!(read(logs.join("app.log")).as_deref(), Some("three\n"));
        assert_eq!(read(logs.clone()), None);
        assert_eq!(read(logs.join("none.log")), None);
        std::fs::hard_link(theirs.join("app.log"), logs.join("second.log")).unwrap();
        assert_eq!(read(logs.join("second.log")), None);
        if junction(&d.join("link"), &theirs) {
            assert_eq!(read(d.join("link").join("app.log")), None);
            std::fs::remove_dir(d.join("link")).unwrap();
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_an_administrator_makes_belongs_to_the_administrators() {
        if !crate::win::install::run::is_admin() {
            return; // (CI's runner is one)
        }
        files_belong_to_administrators();
        let d = dir("owner");
        std::fs::write(d.join("file.txt"), "x").unwrap();
        assert!(admin_owned(&d) && admin_owned(&d.join("file.txt")));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// `C:\ProgramData` moved to another disk, with a junction in its place: putting `KafkaTTS` aside cures nothing.
    #[test]
    fn under_a_link_no_data_folder_is_made_or_put_aside() {
        let d = dir("data-behind");
        let (named, real) = (d.join("ProgramData"), d.join("moved"));
        std::fs::create_dir(&real).unwrap();
        if junction(&named, &real) {
            for _ in 0..2 {
                assert!(!admin_data_folder(&named.join("KafkaTTS")));
                assert_eq!(std::fs::read_dir(&real).unwrap().count(), 0);
            }
            // %TEMP% is the player's: a program of theirs could put another folder where the junction points
            let by_name = named.display().to_string();
            assert_eq!(past_a_link(by_name.clone()), by_name);
            std::fs::remove_dir(&named).unwrap();
        }
        assert_eq!(past_a_link(windows_dir()), windows_dir());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn where_only_administrators_can_change_it_a_moved_program_data_is_followed() {
        if !crate::win::install::run::is_admin() {
            return; // (CI's runner is one)
        }
        let top = PathBuf::from(folder::path_root(&windows_dir())).join(format!("kafka-moved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        create_admin_only_dir(&top).unwrap();
        let (named, real) = (top.join("ProgramData"), top.join("moved"));
        std::fs::create_dir(&real).unwrap();
        if junction(&named, &real) {
            let safe = open_parent(&top.display().to_string()).is_none();
            let followed = past_a_link(named.display().to_string());
            assert_eq!(
                folder::same_dir(&followed, &real.display().to_string()),
                safe,
                "{followed}"
            );
            std::fs::remove_dir(&named).unwrap();
        }
        std::fs::remove_dir_all(&top).unwrap();
    }
}

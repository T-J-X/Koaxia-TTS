//! Which folder the kit installs into, whether it may, and how an earlier kit's folder moves into it: the
//! decisions of `Get-InstallFolderProblem`, `Remove-KitCode` and the Koaxia rename's migration, made from
//! facts the Windows side reads (`win::install::sys`). Paths are Windows paths as text and compare without
//! regard to case.

use std::path::{Path, PathBuf};

use super::names::{APP_EXE, BRIDGE, INSTALL_DIR_NAME, KEPT_FOLDERS, LEGACY_INSTALL_DIR_NAME};
use super::ours;

/// A path without a trailing backslash (a drive's root keeps its own: `C:\`).
pub fn trim_dir(path: &str) -> String {
    let t = path.trim();
    if t.len() <= 3 && t.ends_with('\\') {
        return t.to_string();
    }
    t.trim_end_matches(['\\', '/']).to_string()
}

/// Two Windows paths name the same folder (case and a trailing backslash aside).
pub fn same_dir(a: &str, b: &str) -> bool {
    trim_dir(a).eq_ignore_ascii_case(&trim_dir(b))
}

/// `inner` is `outer` or inside it.
pub fn is_within(inner: &str, outer: &str) -> bool {
    let i = trim_dir(inner).to_lowercase();
    let o = trim_dir(outer).to_lowercase();
    i == o || i.starts_with(&format!("{}\\", o.trim_end_matches('\\')))
}

/// `exe` is the app of the kit in this folder: `<kit>\app\Koaxia TTS.exe`.
pub fn is_kits_app(exe: &str, kit: &str) -> bool {
    same_dir(exe, &format!(r"{}\app\{APP_EXE}", kit.trim_end_matches('\\')))
}

/// `C:\` for `C:\a\b`, `\\server\share\` for a UNC path.
pub fn path_root(path: &str) -> String {
    let p = path.trim();
    if let Some(rest) = p.strip_prefix(r"\\") {
        let mut parts = rest.splitn(3, '\\');
        let server = parts.next().unwrap_or("");
        let share = parts.next().unwrap_or("");
        return format!(r"\\{server}\{share}\");
    }
    match p.get(..2) {
        Some(d) if d.ends_with(':') => format!("{d}\\"),
        _ => String::new(),
    }
}

/// The path is a drive's root (`C:\`, `D:`).
pub fn is_drive_root(path: &str) -> bool {
    let root = path_root(path);
    !root.is_empty()
        && trim_dir(path)
            .trim_end_matches('\\')
            .eq_ignore_ascii_case(root.trim_end_matches('\\'))
}

/// Every folder above `path`, nearest first, up to and including its drive's root.
pub fn ancestors(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let root = path_root(path);
    let mut at = trim_dir(path);
    while let Some((up, _)) = at.rsplit_once('\\') {
        let up = if up.len() == 2 && up.ends_with(':') {
            format!("{up}\\")
        } else {
            up.to_string()
        };
        if up.is_empty() || same_dir(&up, &at) {
            break;
        }
        out.push(up.clone());
        if same_dir(&up, &root) {
            break;
        }
        at = up;
    }
    out
}

/// The install folder this install goes into (`Resolve-KitInstallDir`). One given (`--install-dir`, the setup
/// screen) wins. Else the folder an earlier kit registered, except the old default under Program Files, which
/// becomes the new one (`Program Files\Koaxia TTS`); with none registered, the new default.
pub fn resolve_install_dir(requested: Option<&str>, registered: Option<&str>, program_files: &str) -> String {
    if let Some(r) = requested.map(str::trim).filter(|r| !r.is_empty()) {
        return trim_dir(r);
    }
    let pf = trim_dir(program_files);
    let new_default = format!(r"{pf}\{INSTALL_DIR_NAME}");
    let legacy_default = format!(r"{pf}\{LEGACY_INSTALL_DIR_NAME}");
    match registered.map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) if !same_dir(r, &legacy_default) => trim_dir(r),
        _ => new_default,
    }
}

/// `Get-EarlierKitFolders`: earlier kits' folders an install into `target` takes over: the registered one, those a move left
/// something in (`moved_from`, HKLM `MovedFrom`), the folder around each (the installer's window of 0.13.4 and 0.13.5 made a second
/// install in there), and the old default under Program Files. Not `target` itself, and never a drive's root. One may be inside
/// the other: a player may choose a folder inside the one the kit is in now. They move in this order, the newest first: what it
/// brings stays, and the same by another one is named.
pub fn earlier_folders(
    target: &str,
    registered: Option<&str>,
    moved_from: &[String],
    program_files: &str,
) -> Vec<String> {
    let legacy_default = format!(r"{}\{LEGACY_INSTALL_DIR_NAME}", trim_dir(program_files));
    let known = registered
        .into_iter()
        .chain(moved_from.iter().map(String::as_str))
        .map(str::trim);
    let and_around = known.flat_map(|f| std::iter::once(f.to_string()).chain(ancestors(f).into_iter().next()));
    let mut out: Vec<String> = Vec::new();
    for f in and_around
        .chain([legacy_default])
        .filter(|f| !f.is_empty() && !is_drive_root(f))
    {
        if !same_dir(&f, target) && !out.iter().any(|o| same_dir(o, &f)) {
            out.push(trim_dir(&f));
        }
    }
    out
}

/// The install whose own folder (`models`, `server`...) a path is in, when it is in one: a kit there would be among that
/// install's files. `is_kit` says whether a folder has an install in it.
pub fn inside_an_install(full: &str, is_kit: impl Fn(&str) -> bool) -> Option<String> {
    let mut inner = trim_dir(full);
    for outer in ancestors(full) {
        let leaf = inner.rsplit('\\').next().unwrap_or_default();
        if ours::KIT_FOLDERS.iter().any(|k| k.eq_ignore_ascii_case(leaf)) && is_kit(&outer) {
            return Some(outer);
        }
        inner = outer;
    }
    None
}

/// Whether a folder has the kit's own name.
pub fn kits_name(full: &str) -> bool {
    let leaf = trim_dir(full);
    let leaf = leaf.rsplit('\\').next().unwrap_or_default();
    [INSTALL_DIR_NAME, LEGACY_INSTALL_DIR_NAME]
        .iter()
        .any(|name| name.eq_ignore_ascii_case(leaf))
}

/// The earlier folders without any that holds the unpacked kit or is inside it (install.ps1's `$moveFrom`).
pub fn without_kit(earlier: Vec<String>, kit: &str) -> Vec<String> {
    earlier
        .into_iter()
        .filter(|e| !is_within(kit, e) && !is_within(e, kit))
        .collect()
}

/// What the installer knows about a folder before it may install into it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderFacts {
    /// The folder or a folder on the way to it is a junction or link (or could not be read).
    pub link_on_way: bool,
    /// In Program Files, with its permissions: one there that was opened to users (some games do that to theirs) is a folder
    /// like any other.
    pub in_program_files: bool,
    /// It is the folder an earlier kit installed into (HKLM `InstallDir`, which only an administrator writes) or the usual
    /// one, not one that is only named on the command line.
    pub known: bool,
    /// It is the one HKLM `InstallDir` names: an install writes that before the first thing moves into the folder, so one that
    /// stopped then goes on, whatever is in it by then.
    pub registered: bool,
    /// On another computer, which says itself who owns what.
    pub remote: bool,
    /// `NTFS`, `ReFS`, `FAT32`, `exFAT`... (empty when unknown).
    pub drive_format: String,
    pub is_file: bool,
    pub exists: bool,
    /// Owned by Administrators, SYSTEM or TrustedInstaller (`sys::admin_owned`).
    pub admin_owned: bool,
    /// The kit's own files are in it (`Test-KitFolder`: `kafka_sapi.dll`, `kit-version.txt` or `server\kafka_server.py`).
    pub kit_marks: bool,
    /// The kit has left it, but for a file that was in use and what marks it: no install any more.
    pub left: bool,
    /// Without the kit in it: the names in it that are not what an install keeps ([`ours::not_kept`]). When the kit has left it,
    /// those that no kit put there.
    pub not_kept: Vec<String>,
    /// It is in a folder of another install ([`inside_an_install`]).
    pub inside_install: Option<String>,
    /// It already has Program Files' kind of permissions.
    pub admin_only_acl: bool,
    /// Other programs' folders in it, and links (only looked for when it is not admin-only: it would be locked).
    pub other_folders: Vec<String>,
    pub links_inside: Vec<String>,
    /// A folder above it that a user who is not an administrator could rename or replace (outside Program
    /// Files only): the first one found.
    pub open_parent: Option<String>,
}

/// The registered install folder when its disk is still there (`disk_there` gets the drive's root, `D:\`): an earlier
/// kit's folder on a disk that was replaced or unplugged is no place to install into, nor one to move from.
pub fn registered_here(registered: Option<&str>, disk_there: impl Fn(&str) -> bool) -> Option<&str> {
    registered.filter(|r| {
        let root = path_root(r);
        !root.is_empty() && disk_there(&root)
    })
}

/// `Get-InstallFolderProblem`: why the installer must not install into `full` ('' when it may), from its facts.
///
/// In Program Files too, a folder that is there without the kit in it, or that the kit has left, is refused when it holds somebody
/// else's things: the kit would write over them. Not one by the kit's own name, or one with only what an install keeps.
///
/// The folder an earlier kit registered, and the usual one, are taken where they are, as install.ps1 takes them: with a
/// folder above that the player could rename (also `C:\Program Files` itself, once they made it theirs), or made by the
/// player's own account. The installer holds it in place while it works in it, gives it Program Files' permissions first,
/// and keeps no code it finds there (`steps::protect_install_folder`). One that is only named on the command line gets none
/// of that: any program can start the installer with it.
pub fn install_folder_problem(full: &str, f: &FolderFacts) -> Option<String> {
    let full = trim_dir(full);
    if is_drive_root(&full) {
        return Some(format!(
            r"is a drive's root: install Koaxia TTS into a folder of its own (for example {full}\{INSTALL_DIR_NAME})"
        ));
    }
    if f.link_on_way {
        return Some("is, or is inside, a link to another folder: choose another folder".into());
    }
    if f.is_file {
        return Some("is a file: choose a folder".into());
    }
    if let Some(outer) = &f.inside_install {
        return Some(format!(
            "is inside {outer}, where Koaxia TTS is installed: choose that folder, or one outside it"
        ));
    }
    let kit = (f.kit_marks && !f.left) || f.registered || kits_name(&full);
    if f.exists && !kit && !f.not_kept.is_empty() {
        return Some(format!(
            r"has other things in it ({}): choose a new or empty folder (for example {full}\{INSTALL_DIR_NAME})",
            ours::join_names(&f.not_kept, 3)
        ));
    }
    // The deferred item of PR #57: a folder above it that its user could rename would let them put a link in its
    // place after these checks.
    if let Some(parent) = f.open_parent.as_ref().filter(|_| !f.known) {
        return Some(format!(
            "is inside {parent}, which a user who is not an administrator can rename or replace: choose a folder in Program Files or one at a drive's root"
        ));
    }
    if f.in_program_files {
        return None;
    }
    if f.remote && !f.known {
        return Some("is on another computer: choose a folder on this PC".into());
    }
    if !f.drive_format.is_empty() && !matches!(f.drive_format.as_str(), "NTFS" | "ReFS") {
        return Some(format!(
            "is on a {} drive, which keeps no permissions: choose a folder on an NTFS drive (Program Files is best)",
            f.drive_format
        ));
    }
    if !f.exists {
        return None;
    }
    if !f.admin_owned && !(f.known && f.kit_marks) {
        return Some("was made by another account, which could change what runs from it: choose a new folder (Program Files is best)".into());
    }
    // Its whole tree would become read-only for users, a game's updater included
    if !f.admin_only_acl && !f.other_folders.is_empty() {
        return Some(format!(
            "has other folders in it, which would be locked with it: move them out, or choose a new folder ({})",
            ours::join_names(&f.other_folders, 3)
        ));
    }
    if !f.admin_only_acl && !f.links_inside.is_empty() {
        let first: Vec<&str> = f.links_inside.iter().take(3).map(String::as_str).collect();
        return Some(format!(
            "has links to other folders in it, which the installer would follow: remove them (what they point at stays) and run Install Kafka again: {}",
            first.join(", ")
        ));
    }
    None
}

/// The rights in an access mask that let someone change a folder or what is in it (`Test-AdminOnlyAcl`'s
/// `$writes`): create files and folders, write attributes, delete, delete a child, change permissions or the
/// owner, and generic write or all.
pub const WRITE_RIGHTS: u32 =
    0x0002 | 0x0004 | 0x0010 | 0x0040 | 0x0100 | 0x0001_0000 | 0x0004_0000 | 0x0008_0000 | 0x4000_0000 | 0x1000_0000;
/// The rights on a folder above the install folder that would let a user rename or replace what is below it:
/// delete it, delete a child, change its permissions or owner, generic write or all.
pub const RENAME_RIGHTS: u32 = 0x0040 | 0x0001_0000 | 0x0004_0000 | 0x0008_0000 | 0x4000_0000 | 0x1000_0000;
/// SIDs that may hold those rights: SYSTEM, Administrators, TrustedInstaller.
pub const TRUSTED_SIDS: [&str; 3] = [
    "S-1-5-18",
    "S-1-5-32-544",
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
];
/// Inherit-only templates that apply to what is made inside, never to the folder itself: CREATOR OWNER and
/// CREATOR GROUP.
pub const TEMPLATE_SIDS: [&str; 2] = ["S-1-3-0", "S-1-3-1"];

/// One allow entry of a folder's permissions, as the Windows side reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ace {
    pub sid: String,
    pub mask: u32,
    /// It applies to the folder itself (not inherit-only).
    pub applies_here: bool,
}

/// A folder above a custom install folder is safe when it is owned by SYSTEM, Administrators or
/// TrustedInstaller (an owner may always change the permissions; the player's own account is not enough, since
/// a program they run unelevated has the same SID) and no one else may rename or replace what is in it. A
/// drive's root may be owned by anyone (it cannot be renamed) but still must not let others delete a child.
pub fn parent_is_safe(owner_sid: &str, aces: &[Ace], is_root: bool) -> bool {
    if !is_root && !TRUSTED_SIDS.contains(&owner_sid) {
        return false;
    }
    let mask = if is_root {
        0x0040 | 0x4000_0000 | 0x1000_0000
    } else {
        RENAME_RIGHTS
    };
    !aces.iter().any(|a| {
        a.applies_here
            && a.mask & mask != 0
            && !TRUSTED_SIDS.contains(&a.sid.as_str())
            && !TEMPLATE_SIDS.contains(&a.sid.as_str())
    })
}

/// Whether only administrators, SYSTEM and TrustedInstaller may change a file or folder: it is owned by one of them (an
/// owner may always change the permissions) and no one else has a right that changes it.
pub fn admins_only_write(owner_sid: &str, aces: &[Ace]) -> bool {
    TRUSTED_SIDS.contains(&owner_sid)
        && !aces
            .iter()
            .any(|a| a.applies_here && a.mask & WRITE_RIGHTS != 0 && !TRUSTED_SIDS.contains(&a.sid.as_str()))
}

/// Whether only administrators, SYSTEM and TrustedInstaller may put a file into a folder. (Into a drive's root others often
/// may put folders, which is not that.)
pub fn admins_only_add_files(owner_sid: &str, aces: &[Ace]) -> bool {
    const ADD_FILE: u32 = 0x0002 | 0x0004_0000 | 0x0008_0000 | 0x4000_0000 | 0x1000_0000;
    TRUSTED_SIDS.contains(&owner_sid)
        && !aces
            .iter()
            .any(|a| a.applies_here && a.mask & ADD_FILE != 0 && !TRUSTED_SIDS.contains(&a.sid.as_str()))
}

/// `Test-AdminOnlyAcl` from facts: protected from inheritance, owned by Administrators, and nobody but
/// Administrators and SYSTEM may change anything in it.
pub fn admin_only(protected: bool, owner_sid: &str, aces: &[Ace]) -> bool {
    protected
        && owner_sid == "S-1-5-32-544"
        && !aces
            .iter()
            .any(|a| a.mask & WRITE_RIGHTS != 0 && !matches!(a.sid.as_str(), "S-1-5-18" | "S-1-5-32-544"))
}

/// The permissions `New-AdminOnlyAcl` gives, as SDDL: owner Administrators, not inherited, SYSTEM and
/// Administrators full control, Users read and run, inherited by what is inside.
pub const ADMIN_ONLY_SDDL: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";
/// What a folder and a file in it then have from it.
pub const INHERITED_FOLDER_SDDL: &str = "O:BAD:ARAI(A;OICIID;FA;;;SY)(A;OICIID;FA;;;BA)(A;OICIID;0x1200a9;;;BU)";
pub const INHERITED_FILE_SDDL: &str = "O:BAD:ARAI(A;ID;FA;;;SY)(A;ID;FA;;;BA)(A;ID;0x1200a9;;;BU)";

/// The Koaxia rename's migration (`Move-EarlierKitFolder`): what an earlier kit's folder holds that is kept, in the
/// order it moves (`$KitKeptItems`): the voice models, Piper, the reference clips, the kit's Python and venv, the
/// bridge DLL, the lexicon (edited or not), and what a lock set aside.
pub fn kept_items() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = KEPT_FOLDERS.to_vec();
    v.extend([
        "kafka_sapi.dll",
        r"server\lexicon.txt",
        r"server\lexicon.default.txt",
        ours::SET_ASIDE,
    ]);
    v
}

/// Voice engines added by hand (docs/ADD_AN_ENGINE.md), in an install: the player's, never the kit's. No installer has
/// put one there, so an update keeps the folder whole and looks at nothing in it.
pub const ENGINES: &str = r"server\engines";
/// What makes a folder in it an engine: without this file both supervisors pass the folder by.
pub const ENGINE_FILE: &str = "engine.json";

/// The name `engine.json` gets to turn an engine off: the first of `engine.json.off`, `engine.json.off2`... that is
/// not `taken`.
pub fn engine_off_name(taken: impl Fn(&str) -> bool) -> String {
    (1..)
        .map(|n| match n {
            1 => format!("{ENGINE_FILE}.off"),
            n => format!("{ENGINE_FILE}.off{n}"),
        })
        .find(|name| !taken(name))
        .unwrap_or_default()
}

/// Whether two files hold the same, compared to their ends: a copy that was cut short has the whole size already.
pub fn same_file(one: &Path, other: &Path) -> bool {
    use std::io::Read as _;
    let open = |path: &Path| -> Option<(std::fs::File, u64)> {
        let file = std::fs::File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        meta.is_file().then_some((file, meta.len()))
    };
    let (Some((mut a, size)), Some((mut b, other_size))) = (open(one), open(other)) else {
        return false;
    };
    let (mut left, mut right) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    let mut at = 0;
    while size == other_size && at < size {
        let n = usize::try_from(size - at).unwrap_or(usize::MAX).min(left.len());
        if a.read_exact(&mut left[..n]).is_err() || b.read_exact(&mut right[..n]).is_err() || left[..n] != right[..n] {
            return false;
        }
        at += n as u64;
    }
    size == other_size
}

/// `Get-LostWith`: what would be lost with `old`, a file or a folder: each file, link or folder in it that `new`, the same one of
/// this install, does not have by that path, or has with something else in it. What `new` has through a link does not count:
/// that may lead back into `old`. A folder that cannot be read counts as lost.
pub fn lost_with(old: &Path, new: &Path, is_link: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let direct = |path: &Path| !path.ancestors().any(|p| !p.as_os_str().is_empty() && is_link(p));
    // (of a link, only another one to the same place is a copy, or that place itself: what it points at stays, but it may be all
    // that leads there)
    let leads = |path: &Path| std::fs::read_link(path).ok();
    let place = |path: &Path| std::fs::canonicalize(path).ok();
    let same = |path: &Path, there: &Path| match is_link(path) {
        true => {
            leads(path).is_some_and(|to| leads(there) == Some(to))
                || place(path).is_some_and(|to| place(there) == Some(to))
        }
        false => direct(there) && same_file(path, there),
    };
    if is_link(old) || !old.is_dir() {
        return if same(old, new) {
            Vec::new()
        } else {
            vec![old.to_path_buf()]
        };
    }
    // What huggingface_hub keeps beside a model it downloaded is not the player's: here, beside the kit's own
    let name = old
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let folder = old.parent().and_then(Path::parent);
    let kits_model = ours::kit_brings(&format!(r"models\{name}")) && folder.is_some_and(ours::kit_model);
    let left_by_a_download = |name: &str| kits_model && [".cache", ".gitattributes", "README.md"].contains(&name);
    let mut lost = Vec::new();
    let mut todo = vec![(old.to_path_buf(), new.to_path_buf())];
    while let Some((folder, here)) = todo.pop() {
        let read = std::fs::read_dir(&folder).and_then(|entries| entries.collect::<std::io::Result<Vec<_>>>());
        let Ok(entries) = read else {
            lost.push(folder);
            continue;
        };
        if !entries.is_empty() && (!here.is_dir() || !direct(&here)) {
            lost.push(folder);
            continue;
        }
        for entry in entries {
            let (path, there) = (entry.path(), here.join(entry.file_name()));
            let name = entry.file_name().to_string_lossy().into_owned();
            if ours::of_windows(&name) || (folder == *old && left_by_a_download(&name)) {
                continue;
            }
            if !is_link(&path) && entry.file_type().is_ok_and(|t| t.is_dir()) {
                todo.push((path, there));
            } else if !same(&path, &there) {
                lost.push(path);
            }
        }
    }
    lost.sort();
    lost
}

/// `Test-LexiconLost`: the lexicon in the old folder has edits that would be lost with it: it is not the one in the new
/// folder, nor the unedited one of either kit.
pub fn lexicon_lost(from: &Path, to: &Path) -> bool {
    let read = |dir: &Path, name: &str| std::fs::read(dir.join("server").join(name)).ok();
    let (yours, default) = ("lexicon.txt", "lexicon.default.txt");
    let old = read(from, yours);
    old.is_some() && ![read(from, default), read(to, yours), read(to, default)].contains(&old)
}

/// What runs by itself, or is loaded by what runs (`$CodeExtensions`).
const CODE_EXTENSIONS: [&str; 20] = [
    "exe", "dll", "com", "scr", "ps1", "psm1", "psd1", "ps1xml", "cmd", "bat", "vbs", "js", "wsf", "hta", "lnk", "py",
    "pyw", "pyc", "pyd", "pth",
];

/// What tells a Python where its code is, when it is beside its exe or one folder above it. In an install folder that is
/// above the kit's Python, and no kit puts one there.
pub const PYTHON_HOME_FILE: &str = "pyvenv.cfg";

/// A file beside the app that goes when anyone could change the folder until now: code, whatever its name (the kit's own
/// is copied again). Not the bridge DLL: it is WoW's voice until the new one is in its place.
pub fn open_code(name: &str) -> bool {
    let extension = name.rsplit_once('.').map(|(_, x)| x.to_ascii_lowercase());
    let code = extension.is_some_and(|x| CODE_EXTENSIONS.contains(&x.as_str()));
    (code && !name.eq_ignore_ascii_case(BRIDGE)) || name.eq_ignore_ascii_case(PYTHON_HOME_FILE)
}

/// Whether the whole earlier folder may be renamed into the new one: the new one is not there, the old one is the kit's alone
/// or has its name (`kits`: with a game's folder that has the kit in it, the game would move too), only administrators could
/// change it (`trusted`), and both are in Program Files on one drive. Else what is kept moves item by item.
pub fn whole_move_allowed(
    kits: bool,
    to_exists: bool,
    trusted: bool,
    from_in_pf: bool,
    to_in_pf: bool,
    from: &str,
    to: &str,
) -> bool {
    kits && !to_exists
        && trusted
        && from_in_pf
        && to_in_pf
        && !is_within(to, from)
        && path_root(from).eq_ignore_ascii_case(&path_root(to))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PF: &str = r"C:\Program Files";

    #[test]
    fn paths() {
        assert_eq!(trim_dir(r"C:\a\b\"), r"C:\a\b");
        assert_eq!(trim_dir(r"C:\"), r"C:\");
        assert!(same_dir(r"c:\program files\kafkatts\", r"C:\Program Files\KafkaTTS"));
        assert!(is_within(r"C:\K\models", r"C:\K"));
        // A kit may be in any folder, or at a drive's root (a USB stick)
        assert!(is_kits_app(r"c:\kits\K\APP\koaxia tts.exe", r"C:\Kits\K\"));
        assert!(is_kits_app(r"E:\app\Koaxia TTS.exe", r"E:\"));
        for (exe, kit) in [
            (r"C:\Program Files\Koaxia TTS\Koaxia TTS.exe", r"C:\"),
            (
                r"C:\Program Files\Koaxia TTS\Koaxia TTS.exe",
                r"C:\Program Files\Koaxia TTS",
            ),
            (r"D:\Koaxia TTS\Koaxia TTS.exe", r"D:\"),
            (r"D:\K\app\Koaxia TTS.exe", r"D:\"),
            (r"D:\K\app\Koaxia TTS.exe", r"D:\K\app"),
            (r"D:\K2\app\Koaxia TTS.exe", r"D:\K"),
            (r"D:\K\app\setup.exe", r"D:\K"),
        ] {
            assert!(!is_kits_app(exe, kit), "{exe} for {kit}");
        }
        assert!(!is_within(r"C:\K2", r"C:\K"));
        assert_eq!(path_root(r"D:\Games\K"), r"D:\");
        assert_eq!(path_root(r"\\nas\share\K"), r"\\nas\share\");
        assert!(is_drive_root(r"D:\"));
        assert!(is_drive_root("D:"));
        assert!(!is_drive_root(r"D:\K"));
        assert_eq!(
            ancestors(r"D:\Games\Koaxia TTS"),
            vec![r"D:\Games".to_string(), r"D:\".to_string()]
        );
        assert_eq!(ancestors(r"D:\K"), vec![r"D:\".to_string()]);
    }

    #[test]
    fn the_install_folder_moves_to_the_koaxia_name_unless_one_was_chosen() {
        assert_eq!(resolve_install_dir(None, None, PF), r"C:\Program Files\Koaxia TTS");
        assert_eq!(
            resolve_install_dir(None, Some(r"C:\Program Files\KafkaTTS\"), PF),
            r"C:\Program Files\Koaxia TTS"
        );
        assert_eq!(
            resolve_install_dir(None, Some(r"c:\program files\kafkatts"), PF),
            r"C:\Program Files\Koaxia TTS"
        );
        assert_eq!(
            resolve_install_dir(None, Some(r"D:\Games\KafkaTTS"), PF),
            r"D:\Games\KafkaTTS"
        );
        assert_eq!(
            resolve_install_dir(Some(r"E:\K\"), Some(r"D:\Games\KafkaTTS"), PF),
            r"E:\K"
        );
        assert_eq!(
            resolve_install_dir(Some("  "), None, PF),
            r"C:\Program Files\Koaxia TTS"
        );
    }

    #[test]
    fn earlier_folders_are_the_registered_and_the_old_default() {
        let to = r"C:\Program Files\Koaxia TTS";
        let around = r"C:\Program Files".to_string(); // (with no kit right in it, `steps::earlier_kit_folders` passes it by)
        assert_eq!(
            earlier_folders(to, Some(r"C:\Program Files\KafkaTTS"), &[], PF),
            vec![r"C:\Program Files\KafkaTTS".to_string(), around.clone()]
        );
        assert_eq!(
            earlier_folders(to, Some(r"D:\K"), &[], PF),
            vec![r"D:\K".to_string(), r"C:\Program Files\KafkaTTS".to_string()]
        );
        assert_eq!(
            earlier_folders(to, Some(to), &[], PF),
            vec![around.clone(), r"C:\Program Files\KafkaTTS".to_string()]
        );
        // The installer's window of 0.13.4 and 0.13.5 made a second install inside the one there was
        let second = r"D:\My Kafka\Koaxia TTS";
        assert_eq!(
            earlier_folders(second, Some(second), &[], PF),
            vec![r"D:\My Kafka".to_string(), r"C:\Program Files\KafkaTTS".into()]
        );
        // ... which counts too when that one was on a drive that was not there, and is only remembered
        assert_eq!(
            earlier_folders(r"E:\K", None, &[second.to_string()], PF)[..2],
            [second.to_string(), r"D:\My Kafka".into()]
        );
        assert!(earlier_folders(r"C:\Program Files\KafkaTTS", None, &[], PF).is_empty());
        // One inside the other: the player chose a folder inside the one the kit is in now
        assert_eq!(
            earlier_folders(r"C:\Program Files\KafkaTTS\sub", None, &[], PF),
            vec![r"C:\Program Files\KafkaTTS".to_string()]
        );
        // What a move left something in is looked at again; a drive's root never moves
        let moved = [r"E:\Old\".to_string(), r"d:\k".into(), r"F:\".into(), to.into()];
        assert_eq!(
            earlier_folders(to, Some(r"D:\K"), &moved, PF),
            vec![
                r"D:\K".to_string(),
                r"E:\Old".into(),
                around,
                r"C:\Program Files\KafkaTTS".into()
            ],
            "the old default is the oldest"
        );
    }

    /// install.ps1's `$moveFrom`: moving or deleting the folder the kit runs from would take the kit away under the
    /// installer.
    #[test]
    fn an_earlier_folder_that_holds_the_kit_is_left_alone() {
        let all = || vec![r"C:\Program Files\KafkaTTS".to_string(), r"D:\K".to_string()];
        assert_eq!(without_kit(all(), r"C:\Users\Public\kit"), all());
        assert_eq!(
            without_kit(all(), r"c:\program files\kafkatts\unzipped\KafkaTTS_0.14.0"),
            vec![r"D:\K".to_string()]
        );
        assert_eq!(
            without_kit(all(), r"D:\K\"),
            vec![r"C:\Program Files\KafkaTTS".to_string()]
        );
        // The other way round: an old install inside the unpacked kit
        assert_eq!(without_kit(vec![r"E:\kit\old".into()], r"E:\kit"), Vec::<String>::new());
        assert_eq!(
            without_kit(vec![r"E:\kit2".into()], r"E:\kit"),
            vec![r"E:\kit2".to_string()]
        );
    }

    #[test]
    fn folder_problems_as_get_install_folder_problem() {
        let ok = FolderFacts {
            drive_format: "NTFS".into(),
            ..Default::default()
        };
        assert_eq!(install_folder_problem(r"D:\New", &ok), None);
        assert!(install_folder_problem(r"D:\", &ok).unwrap().contains("drive's root"));
        let link = FolderFacts {
            link_on_way: true,
            in_program_files: true,
            ..Default::default()
        };
        assert!(
            install_folder_problem(r"C:\Program Files\K", &link)
                .unwrap()
                .contains("link")
        );
        let pf = FolderFacts {
            in_program_files: true,
            exists: true,
            ..Default::default()
        };
        assert_eq!(install_folder_problem(r"C:\Program Files\K", &pf), None, "an empty one");
        let fat = FolderFacts {
            drive_format: "exFAT".into(),
            ..Default::default()
        };
        assert!(install_folder_problem(r"E:\K", &fat).unwrap().contains("exFAT"));
        let open = FolderFacts {
            open_parent: Some(r"D:\Shared".into()),
            ..ok.clone()
        };
        assert!(
            install_folder_problem(r"D:\Shared\K", &open)
                .unwrap()
                .contains("rename or replace")
        );
        let file = FolderFacts {
            is_file: true,
            ..ok.clone()
        };
        assert!(install_folder_problem(r"D:\K", &file).unwrap().contains("is a file"));
        let theirs = FolderFacts {
            exists: true,
            admin_owned: false,
            ..ok.clone()
        };
        assert!(
            install_folder_problem(r"D:\K", &theirs)
                .unwrap()
                .contains("another account")
        );
        let full = FolderFacts {
            exists: true,
            admin_owned: true,
            not_kept: ["Data", "Game.exe", "a", "b"].map(String::from).to_vec(),
            ..ok.clone()
        };
        assert!(
            install_folder_problem(r"D:\Games", &full)
                .unwrap()
                .starts_with(r"has other things in it (Data, Game.exe, a and 1 more): choose a new or empty folder")
        );
        let kit = FolderFacts {
            kit_marks: true,
            ..full.clone()
        };
        assert_eq!(install_folder_problem(r"D:\K", &kit), None);
        let links = FolderFacts {
            links_inside: vec!["a".into(), "b".into(), "c".into(), "d".into()],
            ..kit.clone()
        };
        assert!(install_folder_problem(r"D:\K", &links).unwrap().ends_with("a, b, c"));
        let locked = FolderFacts {
            admin_only_acl: true,
            ..links
        };
        assert_eq!(install_folder_problem(r"D:\K", &locked), None);
        // The kit in a game's folder that users can change: locking it would lock the game
        let mixed = FolderFacts {
            other_folders: vec!["Data".into(), "_retail_".into()],
            ..kit.clone()
        };
        assert!(
            install_folder_problem(r"D:\Games", &mixed)
                .unwrap()
                .ends_with("(Data, _retail_)")
        );
        let locked = FolderFacts {
            admin_only_acl: true,
            ..mixed
        };
        assert_eq!(install_folder_problem(r"D:\Games", &locked), None);
    }

    /// Every kit up to 0.13.5 took any folder in Program Files, another program's too, and uninstall took it away whole.
    #[test]
    fn another_programs_folder_is_refused_in_program_files_too() {
        let game = FolderFacts {
            in_program_files: true,
            exists: true,
            not_kept: vec!["_retail_".into(), "Game.exe".into()],
            ..Default::default()
        };
        let problem = |full: &str, f: &FolderFacts| install_folder_problem(full, f);
        assert!(
            problem(r"C:\Program Files\Some Game", &game)
                .unwrap()
                .starts_with("has other things in it (_retail_, Game.exe)")
        );
        // An install that is in one already can still be updated, and one that stopped goes on: HKLM names the folder before the
        // first thing moves into it
        let kit = FolderFacts {
            kit_marks: true,
            ..game.clone()
        };
        assert_eq!(problem(r"C:\Program Files\Some Game", &kit), None);
        let stopped = FolderFacts {
            registered: true,
            ..game.clone()
        };
        assert_eq!(problem(r"C:\Program Files\Some Game", &stopped), None);
        // One that the kit has left is the game's again, also with a mark still there because a file was in use
        let left = FolderFacts {
            left: true,
            ..kit.clone()
        };
        assert!(problem(r"C:\Program Files\Some Game", &left).is_some());
        let alone = FolderFacts {
            not_kept: Vec::new(),
            ..left
        };
        assert_eq!(problem(r"C:\Program Files\Some Game", &alone), None);
        // One by the kit's own name is the kit's, whatever an uninstall left in it
        for name in ["Koaxia TTS", "kafkatts"] {
            assert_eq!(problem(&format!(r"C:\Program Files\{name}"), &game), None);
        }
        let inside = FolderFacts {
            inside_install: Some(r"C:\Program Files\Koaxia TTS".into()),
            in_program_files: true,
            ..Default::default()
        };
        assert!(
            problem(r"C:\Program Files\Koaxia TTS\models\New one", &inside)
                .unwrap()
                .starts_with(r"is inside C:\Program Files\Koaxia TTS, where Koaxia TTS is installed")
        );
    }

    #[test]
    fn a_folder_among_an_installs_own_files_is_found() {
        let is_kit = |folder: &str| same_dir(folder, r"D:\Koaxia TTS");
        let inside = |full: &str| inside_an_install(full, is_kit);
        for one in [
            r"D:\Koaxia TTS\models\New one",
            r"D:\Koaxia TTS\Server",
            r"d:\koaxia tts\venv\a\b",
        ] {
            assert!(
                inside(one).is_some_and(|outer| same_dir(&outer, r"D:\Koaxia TTS")),
                "{one}"
            );
        }
        for fine in [
            r"D:\Koaxia TTS",
            r"D:\Koaxia TTS\Another",
            r"D:\models\K",
            r"D:\Other\models\K",
        ] {
            assert_eq!(inside(fine), None, "{fine}");
        }
    }

    /// A folder an earlier kit installed into is updated where it is: install.ps1 took it with the player's own folder
    /// above it, or as a folder they had made. What it holds is not believed; the installer locks it first.
    #[test]
    fn the_registered_install_folder_is_kept_where_the_player_put_it() {
        let games = FolderFacts {
            drive_format: "NTFS".into(),
            known: true,
            exists: true,
            kit_marks: true,
            admin_owned: true,
            admin_only_acl: true,
            open_parent: Some(r"D:\Games".into()),
            ..Default::default()
        };
        let problem = |f: &FolderFacts| install_folder_problem(r"D:\Games\Koaxia TTS", f);
        assert_eq!(problem(&games), None);
        // Made with New folder in Explorer: the player's account owns it (kits before 0.13.0 left it so)
        let theirs = FolderFacts {
            admin_owned: false,
            admin_only_acl: false,
            ..games.clone()
        };
        assert_eq!(problem(&theirs), None);
        // Deleted since: it is made again there
        let gone = FolderFacts {
            exists: false,
            kit_marks: false,
            ..games.clone()
        };
        assert_eq!(problem(&gone), None);
        // The same folder, only named on a command line: any program can start the installer with one
        for f in [&games, &theirs, &gone] {
            let given = FolderFacts {
                known: false,
                ..f.clone()
            };
            assert!(problem(&given).unwrap().contains("rename or replace"));
        }
        // Registered or not, what is not the kit's is not taken over, and links are not followed
        let problem = |f: &FolderFacts| install_folder_problem(r"D:\Games\Mine", f);
        let full = FolderFacts {
            kit_marks: false,
            admin_owned: true,
            not_kept: vec!["Game.exe".into()],
            ..theirs.clone()
        };
        assert!(problem(&full).unwrap().contains("other things"));
        let other = FolderFacts {
            admin_owned: false,
            not_kept: Vec::new(),
            ..full.clone()
        };
        assert!(problem(&other).unwrap().contains("another account"));
        // An install that stopped goes on in the folder HKLM names by then, whatever is in it
        let stopped = FolderFacts {
            registered: true,
            ..full.clone()
        };
        assert_eq!(problem(&stopped), None);
        let links = FolderFacts {
            links_inside: vec![r"D:\Games\Koaxia TTS\models".into()],
            ..theirs.clone()
        };
        assert!(problem(&links).unwrap().contains("links"));
        let link = FolderFacts {
            link_on_way: true,
            ..games.clone()
        };
        assert!(problem(&link).unwrap().contains("link"));
    }

    /// A folder in Program Files is only as safe as what is above it: some games let every user change theirs.
    #[test]
    fn a_new_folder_inside_a_game_that_users_can_change_is_refused() {
        let game = FolderFacts {
            in_program_files: true,
            open_parent: Some(r"C:\Program Files (x86)\Game".into()),
            ..Default::default()
        };
        let problem = |f: &FolderFacts| install_folder_problem(r"C:\Program Files (x86)\Game\K", f);
        assert!(problem(&game).unwrap().contains("rename or replace"));
        let registered = FolderFacts { known: true, ..game };
        assert_eq!(problem(&registered), None);
        // The usual folder, when the player has made Program Files itself theirs: there is no better place
        let theirs = FolderFacts {
            in_program_files: true,
            known: true,
            open_parent: Some(r"C:\Program Files".into()),
            ..Default::default()
        };
        assert_eq!(install_folder_problem(r"C:\Program Files\Koaxia TTS", &theirs), None);
        // Right in Program Files, where only an administrator makes one: whoever owns it now, it is locked first
        let odd = FolderFacts {
            in_program_files: true,
            exists: true,
            not_kept: vec!["my clips".into()],
            ..Default::default()
        };
        assert_eq!(install_folder_problem(r"C:\Program Files\Koaxia TTS", &odd), None);
    }

    #[test]
    fn a_new_folder_on_another_computer_is_refused() {
        let share = FolderFacts {
            drive_format: "NTFS".into(),
            remote: true,
            ..Default::default()
        };
        assert!(
            install_folder_problem(r"\\nas\games\K", &share)
                .unwrap()
                .contains("another computer")
        );
    }

    /// The disk an earlier kit was on can be gone (replaced, unplugged, another letter): the kit goes to its usual place.
    #[test]
    fn a_registered_folder_on_a_disk_that_is_gone_is_forgotten() {
        let there = |root: &str| root.eq_ignore_ascii_case(r"C:\");
        assert_eq!(registered_here(Some(r"D:\Games\K"), there), None);
        assert_eq!(registered_here(Some(r"c:\K"), there), Some(r"c:\K"));
        assert_eq!(registered_here(None, there), None);
        assert_eq!(registered_here(Some("K"), there), None, "not a full path");
    }

    /// An engine other programs could change stays, turned off: both supervisors pass by a folder without engine.json.
    #[test]
    fn an_engine_is_turned_off_under_a_name_nothing_has() {
        assert_eq!(engine_off_name(|_| false), "engine.json.off");
        assert_eq!(engine_off_name(|n| n == "engine.json.off"), "engine.json.off2");
        assert_eq!(
            engine_off_name(|n| ["engine.json.off", "engine.json.off2"].contains(&n)),
            "engine.json.off3"
        );
    }

    #[test]
    fn parents_a_user_could_rename_are_refused() {
        let ace = |sid: &str, mask: u32| Ace {
            sid: sid.into(),
            mask,
            applies_here: true,
        };
        // Program Files style: only trusted SIDs may change it; users read
        assert!(parent_is_safe(
            "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
            &[ace("S-1-5-18", 0x1f01ff), ace("S-1-5-32-545", 0x1200a9)],
            false
        ));
        // The player's own folder: their SID owns it
        assert!(!parent_is_safe(
            "S-1-5-21-1-2-3-1001",
            &[ace("S-1-5-32-544", 0x1f01ff)],
            false
        ));
        // Authenticated Users may modify (delete) it
        assert!(!parent_is_safe("S-1-5-32-544", &[ace("S-1-5-11", 0x1301bf)], false));
        // CREATOR OWNER's template does not count; an inherit-only entry does not either
        assert!(parent_is_safe(
            "S-1-5-32-544",
            &[
                ace("S-1-3-0", 0x1f01ff),
                Ace {
                    sid: "S-1-5-11".into(),
                    mask: 0x1301bf,
                    applies_here: false
                }
            ],
            false
        ));
        // A drive's root (D:\ default): users may make folders there (not delete others'): safe, whoever owns it
        assert!(parent_is_safe(
            "S-1-5-21-9",
            &[ace("S-1-5-11", 0x0004 | 0x0020 | 0x0001), ace("S-1-5-32-545", 0x1200a9)],
            true
        ));
        assert!(!parent_is_safe("S-1-5-32-544", &[ace("S-1-1-0", 0x1f01ff)], true));
    }

    /// What the installer runs as administrator, or the app starts as one.
    #[test]
    fn only_administrators_can_change_a_program() {
        let ace = |sid: &str, mask: u32, applies_here: bool| Ace {
            sid: sid.into(),
            mask,
            applies_here,
        };
        // C:\Program Files: users read and run, CREATOR OWNER's entry is only a template
        let program_files = [
            ace("S-1-5-32-544", 0x1f01ff, true),
            ace("S-1-5-32-545", 0x1200a9, true),
            ace("S-1-3-0", 0x1000_0000, false),
        ];
        assert!(admins_only_write("S-1-5-32-544", &program_files));
        assert!(admins_only_write("S-1-5-18", &program_files));
        // Owned by the player: they may give themselves any right
        assert!(!admins_only_write("S-1-5-21-1-2-3-1001", &program_files));
        // Users may write it, or replace what is in it
        for mask in [0x0002, 0x0040, 0x0001_0000, 0x4000_0000] {
            assert!(
                !admins_only_write("S-1-5-32-544", &[ace("S-1-5-32-545", mask, true)]),
                "{mask:#x}"
            );
        }
    }

    /// The folder above a Python: one more file there (`pyvenv.cfg`) decides what that Python loads.
    #[test]
    fn a_folder_others_can_add_files_to_is_told_from_one_they_can_add_folders_to() {
        let ace = |sid: &str, mask: u32, applies_here: bool| Ace {
            sid: sid.into(),
            mask,
            applies_here,
        };
        // C:\ as Windows makes it: users may add folders, and files only in those
        let system = [
            ace("S-1-5-32-544", 0x1f01ff, true),
            ace("S-1-5-32-545", 0x1200a9, true),
            ace("S-1-5-11", 0x0004, true),
            ace("S-1-5-32-545", 0x0002, false),
            ace("S-1-5-11", 0x1301bf, false),
        ];
        assert!(admins_only_add_files("S-1-5-18", &system));
        assert!(!admins_only_add_files("S-1-5-21-1-2-3-1001", &system), "its owner may");
        // Any other disk: signed-in users may change everything
        for mask in [0x1301bf, 0x0002, 0x4000_0000, 0x1000_0000, 0x0004_0000] {
            assert!(
                !admins_only_add_files("S-1-5-32-544", &[ace("S-1-5-11", mask, true)]),
                "{mask:#x}"
            );
        }
    }

    #[test]
    fn admin_only_acl_as_test_admin_only_acl() {
        let ace = |sid: &str, mask: u32| Ace {
            sid: sid.into(),
            mask,
            applies_here: true,
        };
        let good = [
            ace("S-1-5-18", 0x1f01ff),
            ace("S-1-5-32-544", 0x1f01ff),
            ace("S-1-5-32-545", 0x1200a9),
        ];
        assert!(admin_only(true, "S-1-5-32-544", &good));
        assert!(!admin_only(false, "S-1-5-32-544", &good));
        assert!(!admin_only(true, "S-1-5-18", &good));
        assert!(!admin_only(true, "S-1-5-32-544", &[ace("S-1-5-11", 0x1301bf)]));
        assert!(!admin_only(true, "S-1-5-32-544", &[ace("S-1-5-32-545", 0x1000_0000)]));
    }

    #[test]
    fn moving_an_earlier_folder() {
        let from = r"C:\Program Files\KafkaTTS";
        let to = r"C:\Program Files\Koaxia TTS";
        assert!(whole_move_allowed(true, false, true, true, true, from, to));
        assert!(
            !whole_move_allowed(false, false, true, true, true, from, to),
            "a game's folder with the kit in it stays the game's"
        );
        assert!(
            !whole_move_allowed(true, true, true, true, true, from, to),
            "the new folder is there: item by item"
        );
        assert!(
            !whole_move_allowed(true, false, false, true, true, from, to),
            "a folder users could change never moves whole"
        );
        assert!(
            !whole_move_allowed(true, false, true, false, true, r"C:\Kafka", to),
            "only from Program Files"
        );
        assert!(
            !whole_move_allowed(true, false, true, true, false, from, r"D:\Koaxia"),
            "only into Program Files on one drive"
        );
        assert!(
            !whole_move_allowed(true, false, true, true, true, from, r"C:\Program Files\KafkaTTS\New"),
            "not into itself"
        );
        assert!(kept_items().contains(&"kafka_sapi.dll") && kept_items().contains(&r"server\lexicon.txt"));
        assert!(kept_items().iter().all(|i| !i.is_empty()));
    }

    /// A folder of its own with these files in it (their path and text).
    fn scratch(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kafka-folder-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, text) in files {
            let file = dir.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        dir
    }

    /// `Get-LostWith`: a copy an earlier update left half done, or the player's own file, keeps the old folder.
    #[test]
    fn what_only_the_old_folder_has_is_named() {
        let old = scratch(
            "lost-old",
            &[
                ("model/config.json", "{}"),
                ("model/sub/weights.bin", "all the weights"),
                ("refs/desktop.ini", "of Explorer"),
            ],
        );
        let new = scratch(
            "lost-new",
            &[("model/config.json", "{}"), ("model/sub/weights.bin", "all the we")],
        );
        let lost = |rel: &str| lost_with(&old.join(rel), &new.join(rel), &|p| p.is_symlink());
        let weights = "model/sub/weights.bin";
        assert_eq!(lost("model"), vec![old.join(weights)], "cut short in the new folder");
        std::fs::write(new.join(weights), "all the we\0\0\0\0\0").unwrap();
        assert_eq!(
            lost("model"),
            vec![old.join(weights)],
            "cut short, but as large as it will be"
        );
        std::fs::write(new.join(weights), "all the weights").unwrap();
        assert!(lost("model").is_empty());
        std::fs::remove_file(new.join("model/config.json")).unwrap();
        std::fs::remove_file(new.join(weights)).unwrap();
        assert_eq!(
            lost("model"),
            vec![old.join("model/config.json"), old.join(weights)],
            "all of it is named"
        );
        std::fs::write(new.join(weights), "all the weights").unwrap();
        std::fs::create_dir(new.join("model/config.json")).unwrap();
        assert_eq!(lost("model"), vec![old.join("model/config.json")], "a folder is not it");
        // One file, and what Explorer puts anywhere
        std::fs::create_dir_all(new.join("refs")).unwrap();
        assert!(lost("refs").is_empty() && lost(weights).is_empty());
        std::fs::write(old.join("refs/my_clip.wav"), "mine").unwrap();
        assert_eq!(lost("refs"), vec![old.join("refs/my_clip.wav")]);
        assert_eq!(lost("refs/my_clip.wav"), lost("refs"));
        std::fs::remove_file(old.join("refs/my_clip.wav")).unwrap();
        // What huggingface_hub keeps beside a model it downloaded is not the player's, beside the kit's own
        for (model, lost_with_it) in [("Qwen--Qwen3-TTS-12Hz-1.7B-Base", 0), ("My--Voice", 3)] {
            let model = format!("models/{model}");
            for (rel, text) in [
                ("model.safetensors", "the kit's"),
                (".cache/huggingface/x.metadata", "x"),
                (".gitattributes", "x"),
                ("README.md", "x"),
            ] {
                let file = old.join(&model).join(rel);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(file, text).unwrap();
            }
            std::fs::create_dir_all(new.join(&model)).unwrap();
            std::fs::write(new.join(&model).join("model.safetensors"), "the kit's").unwrap();
            assert_eq!(lost(&model).len(), lost_with_it, "{:?}", lost(&model));
        }
        assert_eq!(lost("gone"), vec![old.join("gone")], "what cannot be read counts");
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            // A link in the old folder is never looked behind, and only another one to the same place is a copy of it
            symlink(old.join("model"), old.join("refs/link")).unwrap();
            assert_eq!(lost("refs"), vec![old.join("refs/link")]);
            std::fs::create_dir(new.join("refs/link")).unwrap();
            assert_eq!(
                lost("refs"),
                vec![old.join("refs/link")],
                "nothing would lead there any more"
            );
            assert_eq!(lost("refs/link"), vec![old.join("refs/link")]);
            std::fs::remove_dir(new.join("refs/link")).unwrap();
            symlink(old.join("model"), new.join("refs/link")).unwrap();
            assert!(lost("refs").is_empty() && lost("refs/link").is_empty());
            // ... or that place itself: the player made room on the disk of the old one
            symlink(new.join("model"), old.join("bigger")).unwrap();
            assert_eq!(lost("bigger"), vec![old.join("bigger")]);
            std::fs::rename(new.join("model"), new.join("bigger")).unwrap();
            std::fs::remove_file(old.join("bigger")).unwrap();
            symlink(new.join("bigger"), old.join("bigger")).unwrap();
            assert!(lost("bigger").is_empty());
            std::fs::rename(new.join("bigger"), new.join("model")).unwrap();
            assert_eq!(lost("bigger"), vec![old.join("bigger")], "one that leads nowhere");
            std::fs::remove_file(old.join("bigger")).unwrap();
            // One in the new folder may lead back into the old one: it is no copy, a folder nor a file
            std::fs::remove_dir_all(new.join("model")).unwrap();
            symlink(old.join("model"), new.join("model")).unwrap();
            assert_eq!(lost("model"), vec![old.join("model")]);
            std::fs::remove_file(new.join("model")).unwrap();
            std::fs::create_dir_all(new.join("model/sub")).unwrap();
            std::fs::write(new.join("model/config.json"), "{}").unwrap();
            symlink(old.join(weights), new.join(weights)).unwrap();
            assert_eq!(lost("model"), vec![old.join(weights)]);
        }
        for d in [old, new] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    /// Two copies are the same only by what is in them, over the edge of what is read at once too.
    #[test]
    fn a_file_is_compared_to_its_end() {
        let dir = scratch("same", &[("a", "x"), ("empty", "")]);
        let big = vec![7u8; (2 << 20) + 5];
        let mut late = big.clone();
        *late.last_mut().unwrap() = 8;
        std::fs::write(dir.join("big"), &big).unwrap();
        std::fs::write(dir.join("copy"), &big).unwrap();
        std::fs::write(dir.join("late"), &late).unwrap();
        let same = |one: &str, other: &str| same_file(&dir.join(one), &dir.join(other));
        assert!(same("big", "copy") && same("empty", "empty"));
        assert!(!same("big", "late") && !same("a", "empty") && !same("a", "gone") && !same("gone", "gone"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `Test-LexiconLost`.
    #[test]
    fn lexicon_edits_only_the_old_folder_has_are_not_lost() {
        let old = scratch(
            "lexicon-old",
            &[
                ("server/lexicon.txt", "mine"),
                ("server/lexicon.default.txt", "old kit"),
            ],
        );
        let new = scratch(
            "lexicon-new",
            &[
                ("server/lexicon.txt", "this kit"),
                ("server/lexicon.default.txt", "this kit"),
            ],
        );
        assert!(lexicon_lost(&old, &new));
        std::fs::write(new.join("server/lexicon.txt"), "mine").unwrap();
        assert!(!lexicon_lost(&old, &new), "the new folder has the same edits");
        std::fs::write(new.join("server/lexicon.txt"), "other edits").unwrap();
        assert!(lexicon_lost(&old, &new));
        for unedited in ["old kit", "this kit"] {
            std::fs::write(old.join("server/lexicon.txt"), unedited).unwrap();
            assert!(!lexicon_lost(&old, &new), "{unedited}");
        }
        std::fs::remove_file(old.join("server/lexicon.txt")).unwrap();
        assert!(!lexicon_lost(&old, &new), "there is none");
        for d in [old, new] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn code_in_a_folder_anyone_could_change_goes_whatever_its_name() {
        for goes in [
            "Koaxia TTS.exe",
            "version.dll",
            "VERSION.DLL",
            "doctor.ps1",
            "a.b.pyc",
            "kafka_sapi.new.dll",
            "python312._pth.pth",
            "pyvenv.cfg",
        ] {
            assert!(open_code(goes), "{goes}");
        }
        for stays in [
            "kafka_sapi.dll",
            "KAFKA_SAPI.DLL",
            "kit-version.txt",
            "tutorial.html",
            "dll",
            "notes.txt",
        ] {
            assert!(!open_code(stays), "{stays}");
        }
    }
}

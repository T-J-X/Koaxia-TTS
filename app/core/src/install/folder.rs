//! Which folder the kit installs into, whether it may, and how an earlier kit's folder moves into it: the
//! decisions of `Get-InstallFolderProblem`, `Remove-KitCode` and the Koaxia rename's migration, made from
//! facts the Windows side reads (`win::install::fs`). Paths are Windows paths as text and compare without
//! regard to case.

use super::names::{INSTALL_DIR_NAME, KEPT_FOLDERS, LEGACY_INSTALL_DIR_NAME};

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

/// Earlier kits' folders an install into `target` takes over: the registered one, and the old default under
/// Program Files, when they are not `target` itself (nor inside it, nor around it).
pub fn earlier_folders(target: &str, registered: Option<&str>, program_files: &str) -> Vec<String> {
    let legacy_default = format!(r"{}\{LEGACY_INSTALL_DIR_NAME}", trim_dir(program_files));
    let mut out: Vec<String> = Vec::new();
    for f in registered
        .into_iter()
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .chain([legacy_default.as_str()])
    {
        if is_within(f, target) || is_within(target, f) || out.iter().any(|o| same_dir(o, f)) {
            continue;
        }
        out.push(trim_dir(f));
    }
    out
}

/// What the installer knows about a folder before it may install into it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderFacts {
    /// The folder or a folder on the way to it is a junction or link (or could not be read).
    pub link_on_way: bool,
    pub in_program_files: bool,
    /// `NTFS`, `ReFS`, `FAT32`, `exFAT`... (empty when unknown).
    pub drive_format: String,
    pub is_file: bool,
    pub exists: bool,
    /// Owned by Administrators, SYSTEM, TrustedInstaller or the account running the installer.
    pub admin_owned: bool,
    /// The kit's own files are in it (`kafka_sapi.dll`, `kit-version.txt`, `server\kafka_server.py`,
    /// `install\install.ps1`).
    pub kit_marks: bool,
    pub has_entries: bool,
    /// It already has Program Files' kind of permissions.
    pub admin_only_acl: bool,
    /// Links found inside it (only looked for when it is not admin-only).
    pub links_inside: Vec<String>,
    /// A folder above it that a user who is not an administrator could rename or replace (outside Program
    /// Files only): the first one found.
    pub open_parent: Option<String>,
}

/// `Get-InstallFolderProblem`: why the installer must not install into `full` ('' when it may), from its facts.
pub fn install_folder_problem(full: &str, f: &FolderFacts) -> Option<String> {
    let full = trim_dir(full);
    if is_drive_root(&full) {
        return Some(format!(
            r"is a drive's root: install Kafka into a folder of its own (for example {full}\{INSTALL_DIR_NAME})"
        ));
    }
    if f.link_on_way {
        return Some("is, or is inside, a link to another folder: choose another folder".into());
    }
    if f.in_program_files {
        return None;
    }
    if !f.drive_format.is_empty() && !matches!(f.drive_format.as_str(), "NTFS" | "ReFS") {
        return Some(format!(
            "is on a {} drive, which keeps no permissions: choose a folder on an NTFS drive (Program Files is best)",
            f.drive_format
        ));
    }
    // The deferred item of PR #57: a folder above it that its user could rename would let them put a link in its
    // place after these checks.
    if let Some(parent) = &f.open_parent {
        return Some(format!(
            "is inside {parent}, which a user who is not an administrator can rename or replace: choose a folder in Program Files or one at a drive's root"
        ));
    }
    if f.is_file {
        return Some("is a file: choose a folder".into());
    }
    if !f.exists {
        return None;
    }
    if !f.admin_owned {
        return Some("was made by another account, which could change what runs from it: choose a new folder (Program Files is best)".into());
    }
    if !f.kit_marks && f.has_entries {
        return Some(format!(
            r"has other things in it: choose a new or empty folder (for example {full}\{INSTALL_DIR_NAME})"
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

/// How an earlier kit's folder becomes the install folder (the Koaxia rename's migration).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Move {
    /// Nothing to move (no earlier folder, or not the kit's, or it is a link).
    Nothing(String),
    /// The whole folder is renamed (the new one does not exist yet, and both are on the same drive).
    Rename,
    /// Each kept item the new folder lacks is moved, then what is left of the old folder goes.
    Items(Vec<String>),
}

/// Facts about an earlier kit's folder and the new one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoveFacts {
    pub from_exists: bool,
    pub from_kit: bool,
    pub from_link_on_way: bool,
    pub to_exists: bool,
    /// The kept folders and lexicon files present in the old folder (relative names).
    pub from_items: Vec<String>,
    /// The same names present in the new folder.
    pub to_items: Vec<String>,
}

/// What moves from `from` into `to`.
pub fn plan_move(from: &str, to: &str, f: &MoveFacts) -> Move {
    if !f.from_exists {
        return Move::Nothing(format!("{from} is not there"));
    }
    if !f.from_kit {
        return Move::Nothing(format!("{from} does not look like the kit's: left as it is"));
    }
    if f.from_link_on_way {
        return Move::Nothing(format!("{from} is, or is inside, a link: left as it is"));
    }
    let same_drive = path_root(from).eq_ignore_ascii_case(&path_root(to));
    if !f.to_exists && same_drive {
        return Move::Rename;
    }
    Move::Items(
        f.from_items
            .iter()
            .filter(|i| !f.to_items.iter().any(|t| t.eq_ignore_ascii_case(i)))
            .cloned()
            .collect(),
    )
}

/// What an earlier kit's folder holds that is kept across an install: the voice models, Piper, the reference
/// clips, the kit's private Python and venv, and the lexicon (edited or not).
pub fn kept_items() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = KEPT_FOLDERS.to_vec();
    v.push(r"server\lexicon.txt");
    v.push(r"server\lexicon.default.txt");
    v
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
        assert_eq!(
            earlier_folders(to, Some(r"C:\Program Files\KafkaTTS"), PF),
            vec![r"C:\Program Files\KafkaTTS".to_string()]
        );
        assert_eq!(
            earlier_folders(to, Some(r"D:\K"), PF),
            vec![r"D:\K".to_string(), r"C:\Program Files\KafkaTTS".to_string()]
        );
        assert_eq!(
            earlier_folders(to, Some(to), PF),
            vec![r"C:\Program Files\KafkaTTS".to_string()]
        );
        assert!(earlier_folders(r"C:\Program Files\KafkaTTS", None, PF).is_empty());
        assert!(earlier_folders(r"C:\Program Files\KafkaTTS\sub", None, PF).is_empty());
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
            has_entries: true,
            ..Default::default()
        };
        assert_eq!(install_folder_problem(r"C:\Program Files\K", &pf), None);
        let fat = FolderFacts {
            drive_format: "exFAT".into(),
            ..Default::default()
        };
        assert!(install_folder_problem(r"E:\K", &fat).unwrap().contains("exFAT"));
        let open = FolderFacts {
            open_parent: Some(r"D:\Users\me".into()),
            ..ok.clone()
        };
        assert!(
            install_folder_problem(r"D:\Users\me\K", &open)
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
            has_entries: true,
            ..ok.clone()
        };
        assert!(
            install_folder_problem(r"D:\Games", &full)
                .unwrap()
                .contains("other things")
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
        let base = MoveFacts {
            from_exists: true,
            from_kit: true,
            from_items: vec!["models".into(), "venv".into(), r"server\lexicon.txt".into()],
            ..Default::default()
        };
        assert_eq!(plan_move(from, to, &base), Move::Rename);
        assert!(matches!(
            plan_move(
                from,
                to,
                &MoveFacts {
                    from_kit: false,
                    ..base.clone()
                }
            ),
            Move::Nothing(_)
        ));
        assert!(matches!(
            plan_move(
                from,
                to,
                &MoveFacts {
                    from_link_on_way: true,
                    ..base.clone()
                }
            ),
            Move::Nothing(_)
        ));
        assert!(matches!(
            plan_move(
                from,
                to,
                &MoveFacts {
                    from_exists: false,
                    ..base.clone()
                }
            ),
            Move::Nothing(_)
        ));
        let both = MoveFacts {
            to_exists: true,
            to_items: vec!["MODELS".into()],
            ..base.clone()
        };
        assert_eq!(
            plan_move(from, to, &both),
            Move::Items(vec!["venv".into(), r"server\lexicon.txt".into()])
        );
        // Another drive: item by item
        assert_eq!(
            plan_move(r"D:\KafkaTTS", to, &base),
            Move::Items(base.from_items.clone())
        );
        assert!(kept_items().contains(&r"server\lexicon.txt"));
    }
}

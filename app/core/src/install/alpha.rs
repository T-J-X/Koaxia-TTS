//! B5.8. Retire only the Alpha runtime and its bundled model after the new voice has spoken.
//! The installer holds the protected install folder throughout. No old interpreter is run.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

use super::names::{APP_EXE, BRIDGE};
use super::{folder, ours, rules};
#[cfg(windows)]
use crate::win::install::sys;

#[derive(Debug, Default)]
pub struct Cleanup {
    pub removed: Vec<PathBuf>,
    pub notes: Vec<String>,
}

struct Launchers {
    python: &'static str,
    pythonw: &'static str,
    redirector: &'static str,
    redirectorw: &'static str,
}

// All three releases pin the same CPython 3.12.16 archive in tools/kit.py.
// SHA-256 of python/{python,pythonw}.exe and python/Lib/venv/scripts/nt/{python,pythonw}.exe.
// venv copies the latter pair into Scripts. Their hashes differ from the top-level pair.
const ALPHA_LAUNCHERS: Launchers = Launchers {
    python: "F3A0A263CDA467691712962156C8F319ED33CFCDD82738E81D19B52049FAC21C",
    pythonw: "82B72F9BDD02F8B362028EECEDD7F877C835129D997E7C081C53544B50140968",
    redirector: "2ACB778F9CB77E28BE45D6D611347017A83C068F5AC7D5749EEEFAA76461761A",
    redirectorw: "0787E4AE0D52CAB9C8CF97C7DB1402CADC69289AD9D44FA8A480E48BDDC24660",
};
// The larger of the two redirectors. Reject oversized files before hashing them.
const MAX_REDIRECTOR_BYTES: u64 = 262_144;

/// The caller confirms a successful line from the new main voice. A failed or skipped check,
/// including one where only the backup spoke, must leave the working Alpha untouched.
pub fn after_speech(install: &Path, confirmed: bool) -> Cleanup {
    cleanup(install, confirmed, &ALPHA_LAUNCHERS)
}

fn cleanup(install: &Path, confirmed: bool, launchers: &Launchers) -> Cleanup {
    let mut result = Cleanup::default();
    if !confirmed {
        return result;
    }
    let Ok(_root) = direct(install) else {
        result
            .notes
            .push("Could not verify the install folder. Kept the Alpha files.".into());
        return result;
    };
    if ![APP_EXE, BRIDGE].iter().all(|name| plain_file(&install.join(name))) {
        result
            .notes
            .push("Could not verify the installed app and bridge. Kept the Alpha files.".into());
        return result;
    }
    if python(install, &mut result, launchers).is_err() {
        result.notes.push(format!(
            "Some Python files in {} could not be verified or removed. They stay in place.",
            install.display()
        ));
    }
    if let Err(e) = qwen(install, &mut result)
        && e.kind() != io::ErrorKind::NotFound
    {
        result
            .notes
            .push("Could not verify or remove the complete Alpha model. Its files stay in place.".into());
    }
    if let Some(note) = models_note(install) {
        result.notes.push(note);
    }
    result
}

/// For the player's own KafkaTTS state folder, supplied by the installer. The elevated account
/// can be different. Nothing under this path is ever a candidate for cleanup.
pub fn downloaded_note(state_dir: &Path) -> Option<String> {
    let _state = direct(state_dir).ok()?;
    models_note(state_dir)
}

fn models_note(parent: &Path) -> Option<String> {
    let models = parent.join("models");
    let mut bytes = 0u64;
    let mut any = false;
    let scan = visit(&models, |_, meta| {
        any = true;
        if meta.is_file() {
            bytes = bytes.saturating_add(meta.len());
        }
        Ok(())
    });
    let size = match scan {
        Err(e) if !any && e.kind() == io::ErrorKind::NotFound => return None,
        Err(_) => "size unavailable".to_string(),
        Ok(()) if !any => return None,
        Ok(()) if bytes >= 1_000_000_000 => format!("{:.2} GB", bytes as f64 / 1e9),
        Ok(()) if bytes >= 1_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        Ok(()) => format!("{bytes} bytes"),
    };
    Some(format!(
        "Your remaining model files are in {} ({size}).",
        models.display()
    ))
}

fn verified(ok: bool) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::other("unverified Alpha files"))
    }
}

/// Check from the drive down, so even looking for the next component never traverses a link.
fn direct(dir: &Path) -> io::Result<Folder> {
    verified(dir.is_absolute() && dir.parent().is_some())?;
    for part in dir.components() {
        match part {
            Component::Normal(_) | Component::RootDir => {}
            #[cfg(windows)]
            Component::Prefix(p)
                if matches!(
                    p.kind(),
                    std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
                ) => {}
            _ => return Err(io::Error::other("not a local folder")),
        }
    }
    for parent in dir.ancestors().skip(1).collect::<Vec<_>>().into_iter().rev() {
        verified(ordinary(&fs::symlink_metadata(parent)?)?.is_dir())?;
    }
    Folder::open(dir)
}

fn ordinary(meta: &fs::Metadata) -> io::Result<&fs::Metadata> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        verified(meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)?;
    }
    verified(meta.is_dir() || meta.is_file())?;
    Ok(meta)
}

fn plain_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| ordinary(&m).is_ok() && m.is_file())
}

fn present(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

struct Folder {
    path: PathBuf,
    #[cfg(windows)]
    pin: sys::Held,
}

impl Folder {
    fn open(path: &Path) -> io::Result<Self> {
        verified(ordinary(&fs::symlink_metadata(path)?)?.is_dir())?;
        Ok(Self {
            path: path.to_owned(),
            #[cfg(windows)]
            pin: sys::pin_dir(path)?,
        })
    }

    fn remove(self, last: &[&str], result: &mut Cleanup) -> io::Result<()> {
        #[cfg(windows)]
        sys::remove_pinned(&self.path, self.pin, last, sys::InUse::KeepsAll)?;
        #[cfg(not(windows))]
        {
            let _ = last;
            fs::remove_dir_all(&self.path)?;
        }
        result.removed.push(self.path);
        Ok(())
    }
}

/// An unreadable entry or a reparse point makes the whole tree uncertain. Keep it all.
fn visit(dir: &Path, mut check: impl FnMut(&Path, &fs::Metadata) -> io::Result<()>) -> io::Result<()> {
    let mut pending = vec![dir.to_owned()];
    while let Some(at) = pending.pop() {
        let _held = Folder::open(&at)?;
        for entry in fs::read_dir(&at)? {
            let entry = entry?;
            let path = entry.path();
            let meta = entry.metadata()?;
            check(&path, ordinary(&meta)?)?;
            if meta.is_dir() {
                pending.push(path);
            }
        }
    }
    Ok(())
}

fn single_name(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    if meta.is_file() {
        #[cfg(windows)]
        // A handle to the file itself checks its place and link count without reading its data.
        verified(sys::read_user_file(path, 0).is_some())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let _ = path;
            verified(meta.nlink() == 1)?;
        }
    }
    Ok(())
}

/// A package can generate bytecode after installation. Only count that as its own if
/// the corresponding Python source is itself one of the kit's files.
fn cached_source(path: &Path) -> Option<PathBuf> {
    let parent = path.parent()?;
    if parent.file_name()? != "__pycache__" {
        return None;
    }
    let file = path.file_name()?.to_str()?.strip_suffix(".pyc")?;
    let (stem, mode) = file.rsplit_once(".cpython-312")?;
    let dir = parent.parent()?;
    matches!(mode, "" | ".opt-1" | ".opt-2").then(|| dir.join(format!("{stem}.py")))
}

/// Reuse a buffer across the many small files of a Python installation.
fn digest(path: &Path, buffer: &mut [u8]) -> io::Result<[u8; 32]> {
    let mut file = fs::File::open(path)?;
    let mut sum = Sha256::new();
    loop {
        let bytes = file.read(buffer)?;
        if bytes == 0 {
            return Ok(sum.finalize().into());
        }
        sum.update(&buffer[..bytes]);
    }
}

/// Wheel RECORD hashes are URL-safe Base64, with the trailing padding omitted.
fn wheel_hash(digest: [u8; 32]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::with_capacity(43);
    let mut bits = 0u16;
    let mut remaining = 0;
    for byte in digest {
        bits = bits << 8 | u16::from(byte);
        remaining += 8;
        while remaining >= 6 {
            remaining -= 6;
            text.push(ALPHABET[((bits >> remaining) & 63) as usize] as char);
        }
    }
    text.push(ALPHABET[((bits << (6 - remaining)) & 63) as usize] as char);
    text
}

/// A wheel's RECORD describes installed files relative to Lib/site-packages. These names
/// only go into a set for comparison. No path from a package is ever opened or removed.
fn package(record: &Path, own: &Path, installed: &mut HashMap<PathBuf, (u64, String)>) -> io::Result<()> {
    let (name, version) = record
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .and_then(rules::dist_info_name)
        .ok_or_else(|| io::Error::other("unknown Python package"))?;
    // The release inventory includes pip as well as the distributions in the lock file.
    let package = name.replace('-', "_");
    let known = include_str!("../../../../tools/kit-inputs/kit-files.sha256")
        .lines()
        .filter_map(|line| line.split_whitespace().nth(2))
        .filter_map(|file| file.strip_prefix("wheels/")?.strip_suffix(".whl"))
        .any(|wheel| {
            let mut fields = wheel.split('-');
            fields.next().is_some_and(|p| p.eq_ignore_ascii_case(&package)) && fields.next() == Some(version.as_str())
        });
    verified(known)?;
    verified(fs::symlink_metadata(record)?.len() <= 32 * 1024 * 1024)?;
    let mut seen = false;
    for line in fs::read_to_string(record)?.lines() {
        // The hash and size columns do not contain commas. A file name can.
        let bad = || io::Error::other("incomplete package record");
        let mut parts = line.rsplitn(3, ',');
        let size = parts.next().ok_or_else(bad)?;
        let hash = parts.next().ok_or_else(bad)?;
        let name = parts.next().ok_or_else(bad)?;
        let mut relative = PathBuf::from("Lib/site-packages");
        for part in Path::new(name.trim_matches('"')).components() {
            match part {
                Component::Normal(n) => relative.push(n),
                Component::ParentDir if relative.pop() => (),
                _ => return Err(io::Error::other("unexpected path in package record")),
            }
        }
        // RECORD cannot carry its own digest. Generated bytecode has no digest,
        // and still needs a recognized source file in the package.
        if relative == own {
            verified(!seen && size.is_empty() && hash.is_empty())?;
            seen = true;
            continue;
        }
        if hash.is_empty() && size.is_empty() && cached_source(&relative).is_some() {
            continue;
        }
        let size = size.parse::<u64>().map_err(io::Error::other)?;
        let hash = hash.strip_prefix("sha256=").filter(|s| s.len() == 43).ok_or_else(bad)?;
        if let Some((bytes, prior)) = installed.insert(relative, (size, hash.to_owned())) {
            verified(size == bytes && hash == prior)?;
        }
    }
    verified(seen)
}

const VENV_SCRIPTS: [(&str, &str); 6] = [
    ("nt", "python.exe"),
    ("nt", "pythonw.exe"),
    ("common", "Activate.ps1"),
    ("common", "activate"),
    ("nt", "activate.bat"),
    ("nt", "deactivate.bat"),
];

fn environment_files(root: &Path) -> io::Result<()> {
    let mut installed = HashMap::new();
    let mut files = Vec::new();
    let mut empty = HashSet::new();
    visit(root, |path, meta| {
        single_name(path, meta)?;
        let relative = path.strip_prefix(root).map_err(io::Error::other)?;
        if let Some(parent) = relative.parent() {
            empty.remove(parent);
        }
        if meta.is_dir() {
            if path.parent() == Some(root) {
                verified(
                    ["Scripts", "Lib", "Include", "share", "etc"]
                        .iter()
                        .any(|n| relative == Path::new(n)),
                )?;
            }
            if !["Lib", "Lib/site-packages", "Scripts", "Include"]
                .iter()
                .any(|n| relative == Path::new(n))
            {
                empty.insert(relative.to_owned());
            }
            return Ok(());
        }
        if path.parent() == Some(root) {
            return verified(
                ["pyvenv.cfg", ours::VENV_MADE, ours::VENV_OK]
                    .iter()
                    .any(|n| relative == Path::new(n)),
            );
        }
        if relative.parent() == Some(Path::new("Scripts"))
            && VENV_SCRIPTS.iter().any(|(_, name)| relative.ends_with(name))
        {
            return Ok(());
        }
        // Alpha installs exact versions with pip --find-links. A direct or editable
        // install could carry the same version while pointing at a player's work.
        let name = relative
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        verified(name != "direct_url.json" && !name.starts_with("__editable__") && !name.ends_with(".egg-link"))?;
        if relative.ends_with("RECORD")
            && relative.parent().and_then(Path::parent) == Some(Path::new("Lib/site-packages"))
        {
            return package(path, relative, &mut installed);
        }
        files.push((relative.to_owned(), meta.len()));
        Ok(())
    })?;
    verified(empty.is_empty())?;
    let mut buffer = vec![0; 1 << 20];
    for (path, size) in files {
        if let Some((expected, hash)) = installed.get(&path) {
            verified(size == *expected && wheel_hash(digest(&root.join(path), &mut buffer)?) == *hash)?;
        } else {
            verified(cached_source(&path).is_some_and(|source| installed.contains_key(&source)))?;
        }
    }
    Ok(())
}

/// The last three Alphas shared the same pinned CPython 3.12.16 archive (tools/kit.py).
/// For a marked environment, the launchers alone may remain after an interrupted install.
/// With any more than those, require the complete archive, including the top-level files.
fn private_files(root: &Path, launchers: &Launchers) -> io::Result<bool> {
    let mut files = BTreeMap::new();
    let mut caches = Vec::new();
    let mut buffer = vec![0; 1 << 20];
    visit(root, |path, meta| {
        single_name(path, meta)?;
        let name = path.strip_prefix(root).map_err(io::Error::other)?;
        let key = |p: &Path| p.to_string_lossy().replace('\\', "/");
        if meta.is_dir() {
            if !name.ends_with("__pycache__") {
                verified(files.insert(format!("{}/", key(name)), String::new()).is_none())?;
            }
        } else if let Some(source) = cached_source(name) {
            caches.push(key(&source));
        } else {
            let hash = rules::hex_upper(&digest(path, &mut buffer)?);
            verified(files.insert(key(name), hash).is_none())?;
        }
        Ok(())
    })?;
    verified(caches.iter().all(|source| files.contains_key(source)))?;
    if files
        .keys()
        .all(|name| matches!(name.as_str(), "python.exe" | "pythonw.exe"))
    {
        verified(files.get("python.exe").is_some_and(|hash| hash == launchers.python))?;
        verified(files.get("pythonw.exe").is_none_or(|hash| hash == launchers.pythonw))?;
        return Ok(false);
    }

    // SHA-256 over sorted entries below python/, excluding __pycache__. Each entry
    // is its UTF-8 path, NUL, uppercase SHA-256 and LF. Directories end with a slash
    // and have an empty hash. This includes empty folders left by another program.
    let mut sum = Sha256::new();
    for (name, hash) in files {
        sum.update(format!("{name}\0{hash}\n"));
    }
    verified(rules::hex_upper(&sum.finalize()) == "3AE95B1FB8609E261694AA6B9C40D3C49CB1B28C401DB2F48B14220B0AF3FFFE")?;
    Ok(true)
}

/// In the pinned Windows templates, only activate and activate.bat have substitutions.
/// The former uses Python's shlex.quote convention. These strings are never executed.
fn activation(template: &str, dir: &str, shell: bool) -> String {
    let quote = |value: &str| {
        if shell
            && !value
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&c))
        {
            format!("'{}'", value.replace('\'', "'\"'\"'"))
        } else {
            value.to_owned()
        }
    };
    template
        .replace("__VENV_DIR__", &quote(dir))
        .replace("__VENV_PROMPT__", &quote("(venv) "))
        .replace("__VENV_BIN_NAME__", "Scripts")
}

/// The launchers and activation files are created by venv, outside any wheel RECORD.
/// Check the redirectors even if the interpreter is missing. Read activation
/// templates only from an interpreter whose complete archive matched.
fn scripts(venv: &Path, base: Option<&Path>, launchers: &Launchers) -> io::Result<()> {
    for (subfolder, name) in VENV_SCRIPTS {
        let path = venv.join("Scripts").join(name);
        let pin = match name {
            "python.exe" => Some(launchers.redirector),
            "pythonw.exe" => Some(launchers.redirectorw),
            _ => None,
        };
        if pin.is_none() && !present(&path)? {
            continue;
        }
        verified(plain_file(&path))?;
        if let Some(pin) = pin {
            verified(fs::symlink_metadata(&path)?.len() <= MAX_REDIRECTOR_BYTES && rules::file_sha256(&path)? == pin)?;
            if base.is_none() {
                continue;
            }
        }
        let base = base.ok_or_else(|| io::Error::other("missing activation template"))?;
        let template = base.join("Lib/venv/scripts").join(subfolder).join(name);
        let expected = if matches!(name, "activate" | "activate.bat") {
            let dir = venv.to_str().ok_or_else(|| io::Error::other("unknown venv path"))?;
            activation(&fs::read_to_string(template)?, dir, name == "activate").into_bytes()
        } else {
            fs::read(template)?
        };
        verified(fs::symlink_metadata(&path)?.len() == expected.len() as u64 && fs::read(path)? == expected)?;
    }
    Ok(())
}

/// The installer's own mark identifies its environment. Its home identifies the
/// private interpreter. Never follow that setting to another Python.
fn python(install: &Path, result: &mut Cleanup, launchers: &Launchers) -> io::Result<()> {
    let venv = install.join("venv");
    let private = install.join("python");
    if !present(&venv)? && !present(&private)? {
        return Ok(());
    }
    let environment = Folder::open(&venv)?;
    verified(
        [ours::VENV_OK, ours::VENV_MADE]
            .iter()
            .any(|name| plain_file(&venv.join(name))),
    )?;
    environment_files(&venv)?;
    let cfg = venv.join("pyvenv.cfg");
    verified(plain_file(&cfg) && fs::symlink_metadata(&cfg)?.len() <= 64 * 1024)?;
    let text = fs::read_to_string(cfg)?;
    let home = rules::venv_home(&text).ok_or_else(|| io::Error::other("no Python home"))?;
    let mut homes = 0;
    for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
        if key.trim().eq_ignore_ascii_case("home") {
            homes += 1;
        } else if key.trim().eq_ignore_ascii_case("version") {
            verified(value.trim() == "3.12.16")?;
        } else if key.trim().eq_ignore_ascii_case("include-system-site-packages") {
            verified(value.trim().eq_ignore_ascii_case("false"))?;
        }
    }
    verified(homes == 1 && private.to_str().is_some_and(|dir| folder::same_dir(&home, dir)))?;
    if present(&private)? {
        let base = Folder::open(&private)?;
        let complete = private_files(&private, launchers)?;
        scripts(&venv, complete.then_some(&private), launchers)?;
        verified(plain_file(&private.join("python.exe")))?;
        // The environment says whose the Python is. Keep that evidence until it is gone.
        base.remove(&[], result)?;
    } else {
        scripts(&venv, None, launchers)?;
    }
    environment.remove(&ours::VENV_MARKS, result)
}

/// Only paths and hashes shipped in the Alpha. The uninstall heuristics for half copies
/// and same-sized weights are deliberately insufficient here. Check even the sidecars.
fn qwen(install: &Path, result: &mut Cleanup) -> io::Result<()> {
    let _models = Folder::open(&install.join("models"))?;
    let dir = ours::under(install, ours::KIT_MODEL);
    let model = Folder::open(&dir)?;
    let mut files = 0;
    visit(&dir, |path, meta| {
        if meta.is_dir() {
            return verified(path == dir.join("speech_tokenizer"));
        }
        single_name(path, meta)?;
        let signed = include_str!("../../../../tools/kit-inputs/kit-files.sha256")
            .lines()
            .find_map(|line| {
                let mut parts = line.split_whitespace();
                let digest = parts.next()?;
                let bytes = parts.next()?.parse::<u64>().ok()?;
                let name = parts.next()?;
                (meta.len() == bytes && install.join(name) == path).then_some(digest)
            });
        let digest = signed.ok_or_else(|| io::Error::other("unrecognized model file"))?;
        verified(rules::file_sha256(path)?.eq_ignore_ascii_case(digest))?;
        files += 1;
        Ok(())
    })?;
    verified(files != 0)?;
    model.remove(&[], result)
}

#[cfg(test)]
mod tests;

//! B5.8. Retire only the Alpha runtime and its bundled model after the new voice has spoken.
//! The installer holds the protected install folder throughout. No old interpreter is run.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use super::names::{APP_EXE, BRIDGE};
use super::{folder, ours, rules};
#[cfg(windows)]
use crate::win::install::sys;

#[derive(Debug, Default)]
pub struct Cleanup {
    pub removed: Vec<PathBuf>,
    pub notes: Vec<String>,
}

/// The caller confirms a successful line from the new main voice. A failed or skipped check,
/// including one where only the backup spoke, must leave the working Alpha untouched.
pub fn after_speech(install: &Path, confirmed: bool) -> Cleanup {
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
    if python(install, &mut result).is_err() {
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

/// A wheel's RECORD describes installed files relative to Lib/site-packages. These names
/// only go into a set for comparison. No path from a package is ever opened or removed.
fn package(record: &Path, installed: &mut HashSet<PathBuf>) -> io::Result<()> {
    let (name, version) = record
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .and_then(rules::dist_info_name)
        .ok_or_else(|| io::Error::other("unknown Python package"))?;
    // The release inventory includes pip as well as the distributions in the lock file.
    let wheel = format!("wheels/{}-{version}-", name.replace('-', "_"));
    let known = include_str!("../../../../tools/kit-inputs/kit-files.sha256")
        .lines()
        .filter_map(|line| line.split_whitespace().nth(2))
        .any(|file| file.ends_with(".whl") && rules::strip_prefix_ci(file, &wheel).is_some());
    verified(known)?;
    verified(fs::symlink_metadata(record)?.len() <= 32 * 1024 * 1024)?;
    for line in fs::read_to_string(record)?.lines() {
        // The hash and size columns do not contain commas. A file name can.
        let name = line
            .rsplitn(3, ',')
            .nth(2)
            .ok_or_else(|| io::Error::other("incomplete package record"))?;
        let mut relative = PathBuf::from("Lib/site-packages");
        for part in Path::new(name.trim_matches('"')).components() {
            match part {
                Component::Normal(n) => relative.push(n),
                Component::ParentDir if relative.pop() => (),
                _ => return Err(io::Error::other("unexpected path in package record")),
            }
        }
        installed.insert(relative);
    }
    Ok(())
}

fn environment_files(root: &Path) -> io::Result<()> {
    let mut installed = HashSet::new();
    let mut files = Vec::new();
    visit(root, |path, meta| {
        single_name(path, meta)?;
        let relative = path.strip_prefix(root).map_err(io::Error::other)?;
        if meta.is_dir() {
            if path.parent() == Some(root) {
                verified(
                    ["Scripts", "Lib", "Include", "share", "etc"]
                        .iter()
                        .any(|n| relative == Path::new(n)),
                )?;
            }
            return Ok(());
        }
        if path.parent() == Some(root) {
            return verified(
                ["pyvenv.cfg", ours::VENV_MADE, ours::VENV_OK, ".gitignore"]
                    .iter()
                    .any(|n| relative == Path::new(n)),
            );
        }
        if relative.parent() == Some(Path::new("Scripts"))
            && [
                "python.exe",
                "pythonw.exe",
                "activate",
                "activate.bat",
                "Activate.ps1",
                "deactivate.bat",
            ]
            .iter()
            .any(|n| relative.ends_with(n))
        {
            return Ok(());
        }
        if relative.ends_with("RECORD")
            && relative.parent().and_then(Path::parent) == Some(Path::new("Lib/site-packages"))
        {
            package(path, &mut installed)?;
        }
        files.push(relative.to_owned());
        Ok(())
    })?;
    verified(
        files.iter().all(|path| {
            installed.contains(path) || cached_source(path).is_some_and(|source| installed.contains(&source))
        }),
    )
}

/// All three final Alphas used the same pinned CPython 3.12.16 archive (tools/kit.py).
/// An interpreter can be left on its own by an interrupted install. If its libraries
/// are present, require their complete inventory and contents before retiring them.
fn private_files(root: &Path) -> io::Result<()> {
    use sha2::{Digest, Sha256};
    let mut files = BTreeMap::new();
    let mut caches = Vec::new();
    visit(root, |path, meta| {
        single_name(path, meta)?;
        if path.parent() == Some(root) {
            let name = path.file_name().unwrap_or_default();
            let expected: &[&str] = if meta.is_dir() {
                &["DLLs", "include", "Lib", "libs", "Scripts", "tcl"]
            } else {
                &[
                    "python.exe",
                    "pythonw.exe",
                    "python3.dll",
                    "python312.dll",
                    "vcruntime140.dll",
                    "vcruntime140_1.dll",
                    "python.pdb",
                    "pythonw.pdb",
                    "python3.pdb",
                    "python312.pdb",
                    "LICENSE.txt",
                ]
            };
            return verified(expected.iter().any(|entry| name.eq_ignore_ascii_case(entry)));
        }
        if meta.is_file() {
            let name = path.strip_prefix(root).map_err(io::Error::other)?;
            let key = |p: &Path| p.to_string_lossy().replace('\\', "/");
            if let Some(source) = cached_source(name) {
                caches.push(key(&source));
            } else {
                verified(files.insert(key(name), rules::file_sha256(path)?).is_none())?;
            }
        }
        Ok(())
    })?;
    verified(caches.iter().all(|source| files.contains_key(source)))?;
    if !files.is_empty() {
        // SHA-256 over the sorted nested files in the archive, excluding __pycache__.
        // Each entry is its UTF-8 path below python/, NUL, uppercase SHA-256 and LF.
        let mut sum = Sha256::new();
        for (name, hash) in files {
            sum.update(format!("{name}\0{hash}\n"));
        }
        verified(
            rules::hex_upper(&sum.finalize()) == "27EC6FF71A7B0C3AA16E80FB91D5D036301D4419229CF8D916948D16AF751C37",
        )?;
    }
    Ok(())
}

/// The installer's own mark identifies its environment. Its home identifies the
/// private interpreter. Never follow that setting to another Python.
fn python(install: &Path, result: &mut Cleanup) -> io::Result<()> {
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
    verified(
        ["python.exe", "pythonw.exe"]
            .iter()
            .all(|name| plain_file(&venv.join("Scripts").join(name))),
    )?;
    let cfg = venv.join("pyvenv.cfg");
    verified(plain_file(&cfg) && fs::symlink_metadata(&cfg)?.len() <= 64 * 1024)?;
    let text = fs::read_to_string(cfg)?;
    let home = rules::venv_home(&text).ok_or_else(|| io::Error::other("no Python home"))?;
    verified(
        text.lines()
            .filter_map(|l| l.split_once('='))
            .filter(|(key, _)| key.trim().eq_ignore_ascii_case("home"))
            .count()
            == 1,
    )?;
    if present(&private)? {
        verified(folder::same_dir(&home, &private.display().to_string()))?;
        let base = Folder::open(&private)?;
        private_files(&private)?;
        verified(plain_file(&private.join("python.exe")))?;
        // The environment says whose the Python is. Keep that evidence until it is gone.
        base.remove(&[], result)?;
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

//! Stages the UI for the exe: `app/ui` (without its `dev/` previews) and the art listed in `ui-assets.txt`
//! from `install/assets` go into `ui-dist/` (git-ignored), which is `frontendDist` in `tauri.conf.json`.
//! Files are only written when their bytes change, so a build that changes nothing stays fresh.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let ui = manifest.join("..").join("ui");
    let assets = manifest.join("..").join("..").join("install").join("assets");
    let dist = manifest.join("ui-dist");

    println!("cargo:rerun-if-changed=ui-assets.txt");
    println!("cargo:rerun-if-changed=../ui");
    if let Err(e) = stage(&ui, &assets, &manifest.join("ui-assets.txt"), &dist) {
        panic!("staging the UI into {} failed: {e}", dist.display());
    }
    // The installer (`--install`) may run elevated from a folder the player can write: the imports Windows
    // resolves before `main` come from System32 only (LOAD_LIBRARY_SEARCH_SYSTEM32), never a DLL planted beside
    // the exe. MSVC's linker knows the flag (the exe players get is built with it); MinGW's does not.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
    tauri_build::build();
}

fn stage(ui: &Path, assets: &Path, list: &Path, dist: &Path) -> io::Result<()> {
    let mut wanted: Vec<(PathBuf, PathBuf)> = Vec::new();
    collect_ui(ui, ui, &mut wanted)?;

    let patterns: Vec<String> = fs::read_to_string(list)?
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect();
    for pattern in &patterns {
        let (folder, name) = pattern.rsplit_once('/').unwrap_or(("", pattern));
        let dir = assets.join(folder);
        // A file added to the folder that matches must restage too.
        println!("cargo:rerun-if-changed={}", dir.display());
        let mut found = false;
        let mut entries: Vec<_> = fs::read_dir(&dir)?.collect::<Result<_, _>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let file = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type()?.is_file() && glob_match(name, &file) {
                let rel = Path::new("assets").join(folder).join(&file);
                println!("cargo:rerun-if-changed={}", entry.path().display());
                wanted.push((entry.path(), rel));
                found = true;
            }
        }
        if !found {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("no file in install/assets matches {pattern}"),
            ));
        }
    }

    let mut keep = BTreeSet::new();
    for (src, rel) in &wanted {
        let dest = dist.join(rel);
        let bytes = fs::read(src)?;
        if fs::read(&dest).ok().as_deref() != Some(bytes.as_slice()) {
            fs::create_dir_all(dest.parent().expect("a parent"))?;
            fs::write(&dest, &bytes)?;
        }
        keep.insert(dest);
    }
    prune(dist, &keep)?;
    Ok(())
}

/// Every file under `ui` but the `dev/` previews.
fn collect_ui(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, PathBuf)>) -> io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let rel = path.strip_prefix(root).expect("under the root").to_path_buf();
        if rel == Path::new("dev") {
            continue;
        }
        if entry.file_type()?.is_dir() {
            collect_ui(root, &path, out)?;
        } else {
            out.push((path, rel));
        }
    }
    Ok(())
}

/// Removes what is in `dir` but no longer staged (a file deleted from app/ui), and empty folders.
fn prune(dir: &Path, keep: &BTreeSet<PathBuf>) -> io::Result<bool> {
    let mut empty = true;
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            if prune(&path, keep)? {
                fs::remove_dir(&path)?;
            } else {
                empty = false;
            }
        } else if keep.contains(&path) {
            empty = false;
        } else {
            fs::remove_file(&path)?;
        }
    }
    Ok(empty)
}

/// `*` matches any run of characters; everything else matches itself.
fn glob_match(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((head, tail)) => {
            let Some(rest) = name.strip_prefix(head) else {
                return false;
            };
            (0..=rest.len())
                .filter(|&i| rest.is_char_boundary(i))
                .any(|i| glob_match(tail, &rest[i..]))
        }
    }
}

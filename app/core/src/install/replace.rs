//! Same-volume replacements for a native update. The installer holds the
//! protected folder in place. A failed registration or voice test can put
//! the old files back without freeing either model or launching old tools.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

struct Saved {
    path: PathBuf,
    previous: Option<PathBuf>,
    replacement: bool,
}

#[derive(Default)]
pub struct Changes {
    installed: Vec<Saved>,
    created_dirs: Vec<PathBuf>,
}

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    return crate::win::install::sys::patiently(|| fs::rename(from, to));
    #[cfg(not(windows))]
    fs::rename(from, to)
}

/// Reject junctions and symlinks, including broken ones, at every level.
/// This is also used at preflight, before acquiring the install folder.
pub fn check(root: &Path, name: &str) -> io::Result<()> {
    let mut path = root.to_owned();
    let mut components = name.split('/').peekable();
    let invalid = || {
        io::Error::other(format!(
            "{} is not a safe place for a kit file",
            root.join(name).display()
        ))
    };
    while let Some(part) = components.next() {
        if matches!(part, "" | "." | "..") || part.contains(['\\', ':']) || part.ends_with(['.', ' ']) {
            return Err(invalid());
        }
        path.push(part);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt as _;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(invalid());
            }
        }
        let expected = if components.peek().is_some() {
            meta.is_dir()
        } else {
            meta.is_file()
        };
        if !expected {
            return Err(invalid());
        }
    }
    Ok(())
}

impl Changes {
    /// Both the rollback folder and the incoming files belong to this run
    /// alone. A previous file always goes to safety before the new one moves.
    pub fn place(&mut self, root: &Path, rollback: &Path, name: &str, incoming: Option<&Path>) -> io::Result<()> {
        check(root, name)?;
        let path = root.join(name);
        let previous = if path.try_exists()? {
            let old = rollback.join(name);
            if let Some(dir) = old.parent() {
                fs::create_dir_all(dir)?;
            }
            if old.try_exists()? {
                return Err(io::Error::other("A kit file was listed twice."));
            }
            rename(&path, &old)?;
            Some(old)
        } else {
            None
        };
        self.installed.push(Saved {
            path: path.clone(),
            previous,
            replacement: false,
        });
        if let Some(src) = incoming {
            let mut dir = root.to_owned();
            for component in name.split('/').take(name.matches('/').count()) {
                dir.push(component);
                if !dir.try_exists()? {
                    fs::create_dir(&dir)?;
                    self.created_dirs.push(dir.clone());
                }
            }
            rename(src, &path)?;
            self.installed.last_mut().unwrap().replacement = true;
        }
        Ok(())
    }

    /// Keep trying other files if one is in use. The caller must keep the
    /// rollback folder and name it to the player if anything failed.
    pub fn restore(&mut self) -> io::Result<()> {
        let mut problem = None;
        for saved in self.installed.drain(..).rev() {
            if saved.replacement
                && let Err(e) = fs::remove_file(&saved.path)
                && e.kind() != io::ErrorKind::NotFound
            {
                problem.get_or_insert(e);
                continue;
            }
            if let Some(old) = saved.previous
                && let Err(e) = rename(&old, &saved.path)
            {
                problem.get_or_insert(e);
            }
        }
        for dir in self.created_dirs.drain(..).rev() {
            let _ = fs::remove_dir(dir); // only when empty
        }
        problem.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_upgrade_restores_the_launch_point_and_any_changed_files() {
        let root = std::env::temp_dir().join(format!("koaxia-replace-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("server")).unwrap();
        fs::write(root.join("server/kafka_server.py"), "previous server").unwrap();
        fs::write(root.join("server/lexicon.txt"), "custom").unwrap();
        fs::write(root.join("app.exe"), "previous app").unwrap();
        fs::write(root.join("new.exe"), "new app").unwrap();
        fs::write(root.join("voice.bin"), "voice").unwrap();
        let rollback = root.join("old");
        let mut changes = Changes::default();
        changes
            .place(&root, &rollback, "app.exe", Some(&root.join("new.exe")))
            .unwrap();
        changes
            .place(&root, &rollback, "voices/new/voice.bin", Some(&root.join("voice.bin")))
            .unwrap();
        changes.place(&root, &rollback, "server/kafka_server.py", None).unwrap();
        assert_eq!(fs::read(root.join("app.exe")).unwrap(), b"new app");
        assert!(!root.join("server/kafka_server.py").exists());
        assert!(
            changes
                .place(&root, &rollback, "server/lexicon.txt", Some(&root.join("missing")))
                .is_err()
        );
        changes.restore().unwrap();
        assert_eq!(fs::read(root.join("app.exe")).unwrap(), b"previous app");
        assert_eq!(
            fs::read(root.join("server/kafka_server.py")).unwrap(),
            b"previous server"
        );
        assert_eq!(fs::read(root.join("server/lexicon.txt")).unwrap(), b"custom");
        assert!(!root.join("voices").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_preexisting_directory_cannot_be_taken_for_a_file() {
        let dir = std::env::temp_dir();
        for name in [
            "../outside",
            "new/sub/../../../outside",
            "drive:stream",
            r"new\folder",
            "new//name",
            "a./b",
        ] {
            assert!(check(&dir, name).is_err());
        }
        assert!(check(dir.parent().unwrap(), dir.file_name().unwrap().to_str().unwrap()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_in_the_install_cannot_redirect_a_copy() {
        let root = std::env::temp_dir().join(format!("koaxia-replace-link-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        std::os::unix::fs::symlink(root.join("absent"), root.join("voices")).unwrap();
        assert!(check(&root, "voices/new/voice.bin").is_err());
        assert!(check(&root, "voices").is_err());
        fs::remove_dir_all(root).unwrap();
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! A partial dictionary set can crash espeak-ng on a change of script.
//! Check the native build and the installed copy before giving any of it to C.

use sha2::{Digest, Sha256};
use std::{fmt::Write, fs, path::Path};

const FILES: &str = include_str!("../native/data.sha256");

pub fn valid(dir: &Path) -> bool {
    // Reject extra files too. For instance, espeak-ng would read a local "config".
    if !fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir())
        || !fs::read_dir(dir).is_ok_and(|entries| entries.count() == FILES.lines().count())
    {
        return false;
    }
    FILES.lines().all(|row| {
        let Some((hash, name)) = row.split_once("  ") else {
            return false;
        };
        let path = dir.join(name);
        fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() < 1024 * 1024)
            && fs::read(path).is_ok_and(|bytes| {
                let mut actual = String::with_capacity(64);
                for byte in Sha256::digest(bytes) {
                    let _ = write!(actual, "{byte:02x}");
                }
                actual == hash
            })
    })
}

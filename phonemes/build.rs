// SPDX-License-Identifier: GPL-3.0-or-later
use std::{env, path::PathBuf};

#[path = "src/data.rs"]
mod data;

fn main() {
    println!("cargo:rerun-if-env-changed=KOAXIA_PHONEMES_NATIVE");
    println!("cargo:rerun-if-env-changed=CARGO_TARGET_DIR");
    println!("cargo:rerun-if-changed=native/data.sha256");
    println!("cargo:rerun-if-changed=src/data.rs");
    let root = env::var_os("KOAXIA_PHONEMES_NATIVE").map_or_else(
        || PathBuf::from(env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into())).join("native"),
        PathBuf::from,
    );
    let lib = root.join("lib");
    let files = root.join("share/espeak-ng-data");
    println!("cargo:rerun-if-changed={}", lib.display());
    println!("cargo:rerun-if-changed={}", files.display());
    if !lib.is_dir() || !data::valid(&files) {
        panic!("Build the pinned espeak-ng libraries and English data first (phonemes/README.md)");
    }
    println!("cargo:rustc-link-search=native={}", lib.display());
    println!("cargo:rustc-link-lib=static=espeak-ng");
    println!("cargo:rustc-link-lib=static=ucd");
    if env::var_os("CARGO_CFG_WINDOWS").is_some() {
        println!("cargo:rustc-link-lib=advapi32"); // espeak_ng_InitializePath
    }
    println!("cargo:rustc-env=ENGLISH_DATA={}", files.display()); // used only by the process tests
}

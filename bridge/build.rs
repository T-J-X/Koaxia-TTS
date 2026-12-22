//! Puts a fingerprint of the bridge's source into the DLL (`KAFKA_SAPI_SOURCE`; its first log line shows it). The
//! kit ships the committed `dist/kafka_sapi.dll`, and `tools/bridge_dll.py` tells by it whether that file was built
//! from the source beside it. The two compute it the same way; keep them together.

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo::rerun-if-changed=src");
    let mut files: Vec<PathBuf> = ["Cargo.toml", "Cargo.lock", ".cargo/config.toml", "build.rs"]
        .iter()
        .inspect(|name| println!("cargo::rerun-if-changed={name}"))
        .map(PathBuf::from)
        .collect();
    rust_files(Path::new("src"), &mut files);
    let mut files: Vec<(String, PathBuf)> = files.into_iter().map(|p| (with_slashes(&p), p)).collect();
    files.sort();

    // FNV-1a, 64 bits: each file's path, a NUL, its shipped text, a NUL.
    let mut value: u64 = 0xcbf2_9ce4_8422_2325;
    for (name, path) in &files {
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{name}: {e}"));
        for byte in [name.as_bytes(), b"\0", shipped_text(name, &text).as_bytes(), b"\0"].concat() {
            value = (value ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    println!("cargo::rustc-env=KAFKA_SAPI_SOURCE={value:016x}");
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("the source folder") {
        let path = entry.expect("a folder entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn with_slashes(path: &Path) -> String {
    path.to_str().expect("an ASCII path").replace('\\', "/")
}

/// The part of a file that ends up in the DLL: LF line ends, and in a `.rs` file nothing from its test module on.
fn shipped_text(name: &str, text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    match text.split_once("\n#[cfg(test)]\nmod tests {") {
        Some((before, _)) if name.ends_with(".rs") => before.to_string(),
        _ => text,
    }
}

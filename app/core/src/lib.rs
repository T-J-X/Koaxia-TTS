//! Koaxia TTS app logic, without Tauri: it builds and tests on Linux and Windows. The Tauri binary
//! (`app/shell`) calls into it; Windows-only code lives in [`win`].

pub mod checks;
pub mod health;
pub mod install;
pub mod kit_progress;
pub mod launch;
pub mod mailbox;
pub mod models;
pub mod paths;
pub mod rest;
pub mod server;
pub mod server_api;
pub mod setup;
pub mod speech;
pub mod supervise;
pub mod sysstats;
pub mod tools;
pub mod tray;
pub mod update;
pub mod version;
pub mod wow;

#[cfg(windows)]
pub mod win;

/// The app's name as the player sees it: the tray menu's header and window, and the app's message boxes (the
/// window's own title is in `tauri.conf.json`, the tray items and balloon in `tray.rs`). The brand is Koaxia TTS
/// (owner, 2026-12-15): the exe (`Koaxia TTS.exe`), its file details (`productName` in `tauri.conf.json`), its
/// Start menu entry and the install folder carry it too (R3, `install::names`); the settings, tasks and the SAPI
/// voice keep their names, so updates and WoW keep working.
pub const PRODUCT_NAME: &str = "Koaxia TTS";
/// The author, as the window's footer and About show it.
pub const AUTHOR: &str = "TJX";
pub const GITHUB_URL: &str = "https://github.com/T-J-X/Koaxia-TTS";
/// This build's version (the crate's), not the kit's.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The web pages the app opens in the browser (the footer, CurseForge, Hugging Face). Anything else a
/// page asks to open is refused. Each entry is a prefix that ends at a path boundary.
pub const LINKS: &[&str] = &[
    "https://github.com/T-J-X/Koaxia-TTS",
    "https://github.com/T-J-X/True-Kafka-TTS",
    "https://www.curseforge.com/wow/addons/spoken-players-chat-tts",
];

/// Whether `url` is one of [`LINKS`] or a page under one.
pub fn link_allowed(url: &str) -> bool {
    // RFC 3986 characters only: no quotes, spaces, angle brackets or backslashes.
    let url_char = |b: u8| b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=%".contains(&b);
    if url.len() > 2048 || !url.bytes().all(url_char) {
        return false;
    }
    LINKS.iter().any(|prefix| {
        url.strip_prefix(prefix).is_some_and(|rest| {
            // No "." or ".." segment, plain or %-encoded: the browser would resolve it out of the prefix.
            let path = rest
                .split(['?', '#'])
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
                .replace("%2e", ".");
            (rest.is_empty() || rest.starts_with(['/', '?', '#']))
                && !path.split('/').any(|seg| seg == "." || seg == "..")
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_links_open() {
        assert!(link_allowed("https://github.com/T-J-X/Koaxia-TTS"));
        assert!(link_allowed("https://github.com/T-J-X/Koaxia-TTS/releases"));
        assert!(!link_allowed("https://github.com/T-J-X/Koaxia-TTS-evil"));
        assert!(link_allowed("https://github.com/T-J-X/True-Kafka-TTS"));
        assert!(link_allowed("https://github.com/T-J-X/True-Kafka-TTS/releases"));
        assert!(!link_allowed("https://github.com/T-J-X/True-Kafka-TTS-evil"));
        assert!(!link_allowed("https://github.com/T-J-X/True-Kafka-TTS.evil.example"));
        assert!(!link_allowed("http://github.com/T-J-X/True-Kafka-TTS"));
        assert!(!link_allowed("file:///C:/Windows/System32/calc.exe"));
        assert!(!link_allowed("https://github.com/T-J-X/True-Kafka-TTS/a b"));
        assert!(!link_allowed("https://github.com/T-J-X/True-Kafka-TTS/\"&calc"));
        assert!(!link_allowed(
            "https://github.com/T-J-X/True-Kafka-TTS/../../attacker/repo"
        ));
        assert!(!link_allowed(
            "https://github.com/T-J-X/True-Kafka-TTS/%2e%2e/%2E%2E/attacker"
        ));
        assert!(!link_allowed("https://github.com/T-J-X/True-Kafka-TTS/./x"));
        assert!(link_allowed(
            "https://github.com/T-J-X/True-Kafka-TTS/releases?q=a..b#x"
        ));
        assert!(link_allowed(
            "https://www.curseforge.com/wow/addons/spoken-players-chat-tts"
        ));
        assert!(!link_allowed(
            "https://www.curseforge.com/wow/addons/spoken-players-chat-tts-evil"
        ));
        assert!(!link_allowed("https://www.curseforge.com/wow/addons/other-addon"));
    }
}

//! WoW process names, addon detection, Spoken Players paths (C4).

/// WoW's process names, all flavours (`$WowProcessNames` in `install/common.ps1`).
pub const PROCESS_NAMES: &[&str] = &[
    "Wow",
    "WowT",
    "WowB",
    "WowClassic",
    "WowClassicT",
    "WowClassicB",
];

/// Whether an exe's file name (`Wow.exe`, any case) is one of WoW's.
pub fn is_wow_exe(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    lower.strip_suffix(".exe").is_some_and(|stem| {
        PROCESS_NAMES
            .iter()
            .any(|name| name.eq_ignore_ascii_case(stem))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wow_exes_by_file_name() {
        for name in [
            "Wow.exe",
            "WOW.EXE",
            "WowClassic.exe",
            "wowclassict.exe",
            "WowB.exe",
        ] {
            assert!(is_wow_exe(name), "{name}");
        }
        for name in [
            "True Kafka TTS.exe",
            "Wow",
            "WowLauncher.exe",
            "Battle.net.exe",
            "wow.exe.bak",
        ] {
            assert!(!is_wow_exe(name), "{name}");
        }
    }
}

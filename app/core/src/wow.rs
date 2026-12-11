//! WoW process names, addon detection, Spoken Players paths (C4).

/// WoW's processes, by name without `.exe` (`$WowProcessNames` in `install/common.ps1`): Quit asks first
/// while one runs, and the installer waits for them.
pub const WOW_PROCESS_NAMES: &[&str] = &["Wow", "WowT", "WowB", "WowClassic", "WowClassicT", "WowClassicB"];

/// Whether a process's image name (`Wow.exe`, any case) is one of WoW's (`Get-Process -Name`).
pub fn is_wow_process(image_name: &str) -> bool {
    let n = image_name.len();
    let exe = n >= 4 && image_name.is_char_boundary(n - 4) && image_name[n - 4..].eq_ignore_ascii_case(".exe");
    let name = if exe { &image_name[..n - 4] } else { image_name };
    WOW_PROCESS_NAMES.iter().any(|w| w.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wow_processes() {
        for name in ["Wow.exe", "wow.exe", "WOW.EXE", "WowClassic.exe", "WowClassicB.Exe", "WowT"] {
            assert!(is_wow_process(name), "{name}");
        }
        for name in ["WowLauncher.exe", "Battle.net.exe", "wow64.exe", "", ".exe"] {
            assert!(!is_wow_process(name), "{name}");
        }
    }
}

//! Where the registry says WoW is: the `InstallPath` values Battle.net writes (`Find-WowSpokenPlayers`).

use std::path::PathBuf;

use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;

use super::settings::read_string;
use crate::wow;

/// WoW's main folders on this PC: the registry's `InstallPath`s, then the usual folders, those that exist.
pub fn roots() -> Vec<PathBuf> {
    let install_paths: Vec<String> = wow::INSTALL_PATH_KEYS
        .iter()
        .filter_map(|key| read_string(HKEY_LOCAL_MACHINE, key, wow::INSTALL_PATH_VALUE))
        .collect();
    wow::candidate_roots(&install_paths, &wow::usual_roots(), |p| p.exists())
}

#[cfg(test)]
mod tests {
    #[test]
    fn roots_are_folders_that_exist() {
        assert!(super::roots().iter().all(|r| r.is_dir()));
    }
}

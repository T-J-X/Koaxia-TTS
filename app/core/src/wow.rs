//! WoW: its process names, where it is installed, and whether the Spoken Players addon is in any flavour's
//! `Interface\AddOns` (`Find-WowSpokenPlayers` and `Update-WowAddonDetection` in `install/helper-ui.ps1`),
//! with the words step 01 of the WoW tab shows for what was found.

use std::path::{Path, PathBuf};

use serde::Serialize;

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

/// The `HKLM` keys whose `InstallPath` value says where WoW is (32-bit view first, as Battle.net writes it).
pub const INSTALL_PATH_KEYS: &[&str] = &[
    r"SOFTWARE\WOW6432Node\Blizzard Entertainment\World of Warcraft",
    r"SOFTWARE\Blizzard Entertainment\World of Warcraft",
];
pub const INSTALL_PATH_VALUE: &str = "InstallPath";

/// The drives and folders WoW is often in when the registry does not say.
pub const USUAL_DRIVES: &[&str] = &["C:", "D:", "E:", "F:"];
pub const USUAL_FOLDERS: &[&str] = &[
    r"Program Files (x86)\World of Warcraft",
    r"Program Files\World of Warcraft",
    "World of Warcraft",
    r"Games\World of Warcraft",
    r"Battle.net\World of Warcraft",
];

/// WoW's flavour folders under its main folder, in the order they are named.
pub const FLAVOURS: &[&str] = &[
    "_retail_",
    "_forever_",
    "_classic_",
    "_classic_era_",
    "_cata_",
    "_anniversary_",
    "_ptr_",
];

/// The addon's page (step 01's button).
pub const CURSEFORGE_URL: &str = "https://www.curseforge.com/wow/addons/spoken-players-chat-tts";

/// WoW's main folder from a registry `InstallPath`: trailing slashes trimmed, and up one from a flavour
/// folder (`...\World of Warcraft\_retail_\` is often what is written). `None` for an empty value.
pub fn root_from_install_path(install_path: &str) -> Option<String> {
    let trimmed = install_path.trim().trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return None;
    }
    let (parent, leaf) = match trimmed.rfind(['\\', '/']) {
        Some(i) => (&trimmed[..i], &trimmed[i + 1..]),
        None => ("", trimmed),
    };
    let flavour = leaf.len() >= 2 && leaf.starts_with('_') && leaf.ends_with('_');
    Some(
        if flavour && !parent.is_empty() {
            parent
        } else {
            trimmed
        }
        .to_string(),
    )
}

/// Every usual folder on every usual drive (`C:\Program Files (x86)\World of Warcraft`, ...).
pub fn usual_roots() -> Vec<String> {
    USUAL_DRIVES
        .iter()
        .flat_map(|drive| {
            USUAL_FOLDERS
                .iter()
                .map(move |rel| format!(r"{drive}\{rel}"))
        })
        .collect()
}

/// WoW's main folders to look in: the registry's `InstallPath`s that exist (as their main folder), then the
/// usual folders that exist, each once (Windows paths: case does not matter).
pub fn candidate_roots(
    install_paths: &[String],
    usual: &[String],
    exists: impl Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let mut roots: Vec<String> = Vec::new();
    let mut add = |root: String| {
        if !roots.iter().any(|r| r.eq_ignore_ascii_case(&root)) {
            roots.push(root);
        }
    };
    for path in install_paths {
        if exists(Path::new(path))
            && let Some(root) = root_from_install_path(path)
        {
            add(root);
        }
    }
    for root in usual {
        if exists(Path::new(root)) {
            add(root.clone());
        }
    }
    roots.into_iter().map(PathBuf::from).collect()
}

/// Whether an AddOns folder's name is Spoken Players' (`'Spoken.*Player|SpokenPlayers'`, any case).
pub fn is_spoken_players_dir(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower
        .find("spoken")
        .is_some_and(|i| lower[i + "spoken".len()..].contains("player"))
}

/// What was found: the flavours WoW is installed in, and those with Spoken Players in their AddOns.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Detection {
    pub wow_flavours: Vec<String>,
    pub addon_flavours: Vec<String>,
}

/// Looks in each root's flavour folders for WoW and, in `Interface\AddOns`, for Spoken Players.
pub fn detect(roots: &[PathBuf]) -> Detection {
    let mut found = Detection::default();
    for root in roots {
        for flavour in FLAVOURS {
            let dir = root.join(flavour);
            if !dir.is_dir() {
                continue;
            }
            let label = flavour.trim_matches('_').to_string();
            let addons = dir.join("Interface").join("AddOns");
            let has_addon = std::fs::read_dir(&addons).is_ok_and(|entries| {
                entries.flatten().any(|e| {
                    // Through a link too (a junction shared between flavours), as Get-ChildItem -Directory.
                    e.path().is_dir() && is_spoken_players_dir(&e.file_name().to_string_lossy())
                })
            });
            if has_addon && !found.addon_flavours.contains(&label) {
                found.addon_flavours.push(label.clone());
            }
            if !found.wow_flavours.contains(&label) {
                found.wow_flavours.push(label);
            }
        }
    }
    found
}

/// Step 01 of the WoW tab: the badge (a word in a tone: `ok` done, `warn` something to do, `muted` nothing
/// found), the title, the sentence, and the CurseForge button's word.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AddonStep {
    pub badge: &'static str,
    pub tone: &'static str,
    pub title: &'static str,
    pub text: String,
    pub button: &'static str,
}

/// What step 01 says before anything was looked for (the WPF window's first words).
pub fn checking_step() -> AddonStep {
    AddonStep {
        badge: "CHECKING",
        tone: "muted",
        title: "Install the addon",
        text: "Install Spoken Players - Chat TTS from CurseForge. If you use the Voicepack, install that first."
            .into(),
        button: "CURSEFORGE",
    }
}

/// What step 01 says about what was found (`Update-WowAddonDetection`).
pub fn addon_step(found: &Detection) -> AddonStep {
    if !found.addon_flavours.is_empty() {
        AddonStep {
            badge: "INSTALLED",
            tone: "ok",
            title: "Addon ready",
            text: format!(
                "Spoken Players is installed ({}). Restart WoW, then pick Kafka in /sp. After you install or update \
                 the Voicepack, re-run the True Kafka TTS installer once.",
                found.addon_flavours.join(", ")
            ),
            button: "ADDON PAGE",
        }
    } else if !found.wow_flavours.is_empty() {
        AddonStep {
            badge: "ADDON MISSING",
            tone: "warn",
            title: "Install the addon",
            text: format!(
                "WoW ({}) is here, but Spoken Players is not in Interface\\AddOns yet. Install it from CurseForge \
                 (Voicepack first if you use it), then restart WoW.",
                found.wow_flavours.join(", ")
            ),
            button: "INSTALL ADDON",
        }
    } else {
        AddonStep {
            badge: "ADDON NEEDED",
            tone: "muted",
            title: "Install the addon",
            text: "Install Spoken Players - Chat TTS from CurseForge. Already have it? Go to step 02, and re-run the \
                   True Kafka TTS installer once after you install or update the Voicepack."
                .into(),
            button: "CURSEFORGE",
        }
    }
}

/// Step 03's sentence, with the voice's exact name.
pub fn pick_step_text(voice_name: &str) -> String {
    format!(
        "Type /sp in WoW chat and select '{voice_name}'. It is also under Esc > Options > Accessibility > Text to Speech."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A folder of the test's own under the temp folder, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("kafka-wow-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }

        fn mkdir(&self, rel: &[&str]) -> PathBuf {
            let dir = rel.iter().fold(self.0.clone(), |p, part| p.join(part));
            fs::create_dir_all(&dir).unwrap();
            dir
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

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

    #[test]
    fn install_paths_lead_to_the_main_folder() {
        let main = r"C:\Program Files (x86)\World of Warcraft";
        for path in [
            r"C:\Program Files (x86)\World of Warcraft\_retail_\",
            r"C:\Program Files (x86)\World of Warcraft\_classic_era_",
            r"C:\Program Files (x86)\World of Warcraft\",
            r"C:\Program Files (x86)\World of Warcraft",
            r" C:\Program Files (x86)\World of Warcraft\\ ",
        ] {
            assert_eq!(
                root_from_install_path(path).as_deref(),
                Some(main),
                "{path}"
            );
        }
        // A folder that only looks like a flavour at the drive's root stays itself.
        assert_eq!(
            root_from_install_path(r"_retail_\").as_deref(),
            Some("_retail_")
        );
        assert_eq!(
            root_from_install_path(r"D:\Games\__\").as_deref(),
            Some(r"D:\Games")
        );
        assert_eq!(
            root_from_install_path(r"D:\Games\_\").as_deref(),
            Some(r"D:\Games\_")
        );
        assert_eq!(
            root_from_install_path(r"D:\Games\WoW_").as_deref(),
            Some(r"D:\Games\WoW_")
        );
        assert_eq!(root_from_install_path("  "), None);
        assert_eq!(root_from_install_path(r"\\"), None);
    }

    #[test]
    fn the_usual_folders_on_four_drives() {
        let usual = usual_roots();
        assert_eq!(usual.len(), 20);
        assert_eq!(usual[0], r"C:\Program Files (x86)\World of Warcraft");
        assert_eq!(usual[19], r"F:\Battle.net\World of Warcraft");
    }

    #[test]
    fn roots_from_the_registry_first_each_once() {
        let there = [
            r"D:\Games\World of Warcraft\_retail_\",
            r"C:\Program Files (x86)\World of Warcraft",
            r"C:\Program Files\World of Warcraft",
        ];
        let exists = |p: &Path| there.contains(&p.to_str().unwrap());
        let registry = vec![
            r"D:\Games\World of Warcraft\_retail_\".to_string(),
            r"E:\Gone\World of Warcraft".to_string(),
            r"d:\games\world of warcraft\_retail_\".to_string(),
        ];
        let roots = candidate_roots(&registry, &usual_roots(), exists);
        let roots: Vec<_> = roots.iter().map(|r| r.to_str().unwrap()).collect();
        assert_eq!(
            roots,
            [
                r"D:\Games\World of Warcraft",
                r"C:\Program Files (x86)\World of Warcraft",
                r"C:\Program Files\World of Warcraft",
            ]
        );
        assert!(candidate_roots(&[], &usual_roots(), |_| false).is_empty());
    }

    #[test]
    fn spoken_players_folder_names() {
        for name in [
            "SpokenPlayers",
            "spokenplayers",
            "Spoken_Players",
            "SpokenPlayers_Voicepack",
            "Spoken-Chat-Players",
        ] {
            assert!(is_spoken_players_dir(name), "{name}");
        }
        for name in ["Details", "Players", "Spoken", "PlayerSpoken", "TTS_Spoken"] {
            assert!(!is_spoken_players_dir(name), "{name}");
        }
    }

    #[test]
    fn the_addon_found_in_some_flavours() {
        let pc = Scratch::new("addon");
        let wow = pc.mkdir(&["World of Warcraft"]);
        pc.mkdir(&[
            "World of Warcraft",
            "_retail_",
            "Interface",
            "AddOns",
            "SpokenPlayers",
        ]);
        pc.mkdir(&[
            "World of Warcraft",
            "_retail_",
            "Interface",
            "AddOns",
            "Details",
        ]);
        pc.mkdir(&[
            "World of Warcraft",
            "_classic_",
            "Interface",
            "AddOns",
            "Details",
        ]);
        pc.mkdir(&[
            "World of Warcraft",
            "_classic_era_",
            "Interface",
            "AddOns",
            "spoken_players_voicepack",
        ]);
        pc.mkdir(&["World of Warcraft", "_ptr_"]);
        pc.mkdir(&["World of Warcraft", "WTF"]);
        // A file with the addon's name is not the addon.
        let anni = pc.mkdir(&["World of Warcraft", "_anniversary_", "Interface", "AddOns"]);
        fs::write(anni.join("SpokenPlayers"), b"").unwrap();
        let found = detect(&[wow]);
        assert_eq!(
            found.wow_flavours,
            ["retail", "classic", "classic_era", "anniversary", "ptr"]
        );
        assert_eq!(found.addon_flavours, ["retail", "classic_era"]);
        let step = addon_step(&found);
        assert_eq!(step.badge, "INSTALLED");
        assert_eq!(step.tone, "ok");
        assert_eq!(step.title, "Addon ready");
        assert_eq!(step.button, "ADDON PAGE");
        assert_eq!(
            step.text,
            "Spoken Players is installed (retail, classic_era). Restart WoW, then pick Kafka in /sp. After you \
             install or update the Voicepack, re-run the True Kafka TTS installer once."
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_addon_folder_reached_through_a_link() {
        let pc = Scratch::new("link");
        let shared = pc.mkdir(&["Shared", "SpokenPlayers"]);
        let addons = pc.mkdir(&["World of Warcraft", "_ptr_", "Interface", "AddOns"]);
        std::os::unix::fs::symlink(&shared, addons.join("SpokenPlayers")).unwrap();
        let found = detect(&[pc.0.join("World of Warcraft")]);
        assert_eq!(found.addon_flavours, ["ptr"]);
    }

    #[test]
    fn wow_without_the_addon() {
        let pc = Scratch::new("wow");
        let a = pc.mkdir(&["A", "World of Warcraft"]);
        let b = pc.mkdir(&["B", "World of Warcraft"]);
        pc.mkdir(&["A", "World of Warcraft", "_classic_"]);
        pc.mkdir(&[
            "B",
            "World of Warcraft",
            "_retail_",
            "Interface",
            "AddOns",
            "Details",
        ]);
        pc.mkdir(&["B", "World of Warcraft", "_classic_"]);
        let found = detect(&[a, b]);
        assert_eq!(found.wow_flavours, ["classic", "retail"]);
        assert!(found.addon_flavours.is_empty());
        let step = addon_step(&found);
        assert_eq!(
            (step.badge, step.tone, step.title, step.button),
            ("ADDON MISSING", "warn", "Install the addon", "INSTALL ADDON")
        );
        assert_eq!(
            step.text,
            "WoW (classic, retail) is here, but Spoken Players is not in Interface\\AddOns yet. Install it from \
             CurseForge (Voicepack first if you use it), then restart WoW."
        );
    }

    #[test]
    fn nothing_found() {
        let pc = Scratch::new("none");
        let empty = pc.mkdir(&["World of Warcraft"]);
        let missing = pc.0.join("Nowhere");
        for roots in [vec![], vec![empty, missing]] {
            let found = detect(&roots);
            assert_eq!(found, Detection::default());
            let step = addon_step(&found);
            assert_eq!(
                (step.badge, step.tone, step.button),
                ("ADDON NEEDED", "muted", "CURSEFORGE")
            );
            assert!(step.text.starts_with(
                "Install Spoken Players - Chat TTS from CurseForge. Already have it?"
            ));
        }
        let first = checking_step();
        assert_eq!(
            (first.badge, first.tone, first.title),
            ("CHECKING", "muted", "Install the addon")
        );
    }

    #[test]
    fn step_three_names_the_voice() {
        assert_eq!(
            pick_step_text("Spoken Players Kafka"),
            "Type /sp in WoW chat and select 'Spoken Players Kafka'. It is also under Esc > Options > Accessibility > Text to Speech."
        );
    }

    #[test]
    fn the_addon_page_is_one_the_app_opens() {
        assert!(crate::link_allowed(CURSEFORGE_URL));
    }
}

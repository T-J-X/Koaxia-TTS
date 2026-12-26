//! What the Setup screen says of this PC before anything is installed: the graphics card, the free space, World of
//! Warcraft. It only tells; the installer checks for itself.

use serde::Serialize;

use super::choices::{Drive, Folder};
use crate::wow::Detection;

/// One line with a tick, or an amber mark when it needs a look.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Probe {
    pub ok: bool,
    pub text: String,
}

/// All the Setup screen needs. Off Windows and in an update nothing is asked, and `asks` is false.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Info {
    /// "0.14.0": the kit's version, for the badge.
    pub version: String,
    /// A Beta kit with its voice included and no graphics card requirement.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub native: bool,
    /// The Setup screen comes first. Not in an update from the app, which is under way.
    pub asks: bool,
    /// Koaxia TTS is on this PC already.
    pub installed: bool,
    pub gpu: Probe,
    pub wow: Probe,
    pub folder: Folder,
    /// Drives with the room, when the folder's own has none.
    pub drives: Vec<Drive>,
    pub name: String,
    pub start_with_windows: bool,
}

/// The app chooses a device when it loads the voice. Setup does not probe graphics drivers.
pub fn native_voice() -> Probe {
    Probe {
        ok: true,
        text: "Tested on NVIDIA RTX. Kafka tries AMD or Intel before the processor.".into(),
    }
}

/// `cards`: the graphics cards as Windows lists them.
pub fn gpu(cards: &[String]) -> Probe {
    match cards.iter().find(|c| c.to_ascii_uppercase().contains("NVIDIA")) {
        Some(card) => Probe {
            ok: true,
            text: card.trim().to_string(),
        },
        None => Probe {
            ok: false,
            text: "No NVIDIA graphics card found (Kafka needs an RTX 20-series or newer)".into(),
        },
    }
}

pub fn wow(found: &Detection) -> Probe {
    let flavours = found.wow_flavours.join(", ");
    let ok = !flavours.is_empty();
    let text = if !ok {
        "World of Warcraft not found yet (the voice works once it is there)".into()
    } else if found.addon_flavours.is_empty() {
        format!("World of Warcraft found ({flavours})")
    } else {
        format!("World of Warcraft found ({flavours}), with Spoken Players")
    };
    Probe { ok, text }
}

/// The badge's version from the first line of `kit-version.txt` ("kit-v0.14.0 (abc1234)"): its number alone.
pub fn version(text: &str) -> String {
    let tag = text.split_whitespace().next().unwrap_or("");
    crate::version::format_kit_version(tag)
        .trim_start_matches("Alpha ")
        .trim_start_matches("Beta ")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_probes_say_what_is_there() {
        let cards = [
            "Intel(R) UHD Graphics".to_string(),
            "NVIDIA GeForce RTX 3070 Ti".to_string(),
        ];
        assert_eq!(gpu(&cards).text, "NVIDIA GeForce RTX 3070 Ti");
        assert!(gpu(&cards).ok && !gpu(&cards[..1]).ok && !gpu(&[]).ok);
        let mut found = Detection::default();
        assert!(!wow(&found).ok);
        found.wow_flavours = vec!["retail".into(), "classic".into()];
        assert_eq!(wow(&found).text, "World of Warcraft found (retail, classic)");
        found.addon_flavours = vec!["retail".into()];
        assert!(wow(&found).text.ends_with("with Spoken Players"));
    }

    #[test]
    fn the_badge_has_the_number_alone() {
        assert_eq!(version("kit-v0.14.0 (9cbd7fb)\r\n"), "0.14.0");
        assert_eq!(version("kit-v0.13.6"), "0.13.6");
        assert_eq!(version("kit-v0.100.0 (9cbd7fb)"), "0.1.0", "Beta 0.1.0");
    }
}

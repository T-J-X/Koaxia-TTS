//! The tray icon and the tray menu, as text and numbers: the icon's ring picture by state, the menu's header,
//! items and place on screen, and the one-time balloon. A port of `Get-TrayImage`, `New-TrayMenu`,
//! `Show-TrayMenu` and `Hide-AppWindow` in `install/helper-ui.ps1`. The window itself is `app/ui/tray.html`.

use serde::{Deserialize, Serialize};

use crate::health::StateColour;

/// Windows takes at most this many characters in a tray tip (more and the call fails).
pub const MAX_TIP_CHARS: usize = 63;

/// The balloon shown the first time the window is hidden to the tray (then `TrayHintShown` is set).
pub const BALLOON_TITLE: &str = "Koaxia TTS is still running";
pub const BALLOON_TEXT: &str =
    "Kafka's voice keeps working in WoW. Click the tray icon to open the app; right-click it to quit.";

/// The ring picture's name for a state: `kafka_ring_<name>.png` in `install/assets`.
pub fn ring_name(colour: StateColour) -> &'static str {
    match colour {
        StateColour::Green => "green",
        StateColour::Amber => "amber",
        StateColour::Red => "red",
        StateColour::Grey => "grey",
    }
}

/// The menu's header: `KOAXIA TTS  ·  ALPHA 0.12.2`, or the name alone when the kit's version is not
/// known.
pub fn menu_header(kit_version: &str) -> String {
    let name = crate::PRODUCT_NAME.to_uppercase();
    match kit_version.trim() {
        "" => name,
        kit => format!("{name}  \u{00B7}  {}", kit.to_uppercase()),
    }
}

/// What a menu item does. Its id is its snake_case name; the page sends it back with `tray_action`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayItem {
    Open,
    TestVoice,
    Server,
    FreeVram,
    CheckUpdates,
    Doctor,
    Logs,
    Quit,
}

impl TrayItem {
    pub const ALL: [TrayItem; 8] = [
        TrayItem::Open,
        TrayItem::TestVoice,
        TrayItem::Server,
        TrayItem::FreeVram,
        TrayItem::CheckUpdates,
        TrayItem::Doctor,
        TrayItem::Logs,
        TrayItem::Quit,
    ];

    /// The item's words; the server item says Start while no server answers. `sovits`: the voice picked may run on the
    /// processor, so nothing is said of VRAM.
    pub fn label(self, server_online: bool, sovits: bool) -> &'static str {
        match self {
            TrayItem::Open => "Open Koaxia TTS",
            TrayItem::TestVoice => "Test voice",
            TrayItem::Server if server_online => "Restart TTS server",
            TrayItem::Server => "Start TTS server",
            TrayItem::FreeVram if sovits => "Unload the voice now",
            TrayItem::FreeVram => "Free VRAM now",
            TrayItem::CheckUpdates => "Check for updates",
            TrayItem::Doctor => "Run Kafka Doctor",
            TrayItem::Logs => "Open logs folder",
            TrayItem::Quit => "Quit Koaxia TTS",
        }
    }

    /// A hairline goes before Quit (the one under the header is the page's own).
    pub fn rule_before(self) -> bool {
        self == TrayItem::Quit
    }
}

/// One menu item as the page draws it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MenuItem {
    pub id: TrayItem,
    pub label: &'static str,
    /// Open is bold.
    pub strong: bool,
    pub rule_before: bool,
}

/// The menu's items, in order.
pub fn menu_items(server_online: bool, sovits: bool) -> Vec<MenuItem> {
    TrayItem::ALL
        .into_iter()
        .map(|item| MenuItem {
            id: item,
            label: item.label(server_online, sovits),
            strong: item == TrayItem::Open,
            rule_before: item.rule_before(),
        })
        .collect()
}

/// A rectangle on screen in physical pixels (a monitor's work area).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Where the menu window goes (`Show-TrayMenu`): at the pointer and inside the work area, wherever the
/// taskbar is. Above the pointer when it fits, else below it; its right edge near the pointer. `slack` is
/// the window's clear margin round its card (10 device-independent pixels, in physical ones), which may
/// overlap the pointer. All in physical pixels; returns the window's top-left corner.
pub fn menu_position(pointer: (i32, i32), size: (i32, i32), work: Area, slack: i32) -> (i32, i32) {
    let (x, y) = pointer;
    let (w, h) = size;
    let left = (x - w + slack).min(work.right - w).max(work.left);
    let top = if y - h >= work.top { y - h + slack } else { y - slack };
    let top = top.min(work.bottom - h).max(work.top);
    (left, top)
}

/// Where the quit question goes: the middle of the work area.
pub fn centred(size: (i32, i32), work: Area) -> (i32, i32) {
    let left = work.left + ((work.right - work.left) - size.0) / 2;
    let top = work.top + ((work.bottom - work.top) - size.1) / 2;
    (left.max(work.left), top.max(work.top))
}

/// The tray icon's size in pixels: the ring pictures are 256 px, and Windows scales a 32 px icon down for the
/// tray better than a 256 px one (as `Get-TrayImage` did).
pub const ICON_PX: u32 = 32;

/// Scales an RGBA picture down to `size` x `size` by averaging the source pixels under each one, weighted by
/// their alpha (no dark fringes round the ring). Returns `size * size * 4` bytes.
pub fn downscale_rgba(rgba: &[u8], width: u32, height: u32, size: u32) -> Vec<u8> {
    let (w, h, n) = (width as usize, height as usize, size as usize);
    let mut out = vec![0u8; n * n * 4];
    if w == 0 || h == 0 || n == 0 || rgba.len() < w * h * 4 {
        return out;
    }
    for oy in 0..n {
        let (y0, y1) = (oy * h / n, ((oy + 1) * h / n).max(oy * h / n + 1));
        for ox in 0..n {
            let (x0, x1) = (ox * w / n, ((ox + 1) * w / n).max(ox * w / n + 1));
            let mut sum = [0u64; 4];
            for y in y0..y1.min(h) {
                for x in x0..x1.min(w) {
                    let p = &rgba[(y * w + x) * 4..][..4];
                    let a = u64::from(p[3]);
                    sum[0] += u64::from(p[0]) * a;
                    sum[1] += u64::from(p[1]) * a;
                    sum[2] += u64::from(p[2]) * a;
                    sum[3] += a;
                }
            }
            let count = ((y1.min(h) - y0) * (x1.min(w) - x0)) as u64;
            let o = &mut out[(oy * n + ox) * 4..][..4];
            for c in 0..3 {
                o[c] = (sum[c] + sum[3] / 2).checked_div(sum[3]).unwrap_or(0) as u8;
            }
            o[3] = (sum[3] + count / 2).checked_div(count).unwrap_or(0) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health;
    use serde_json::json;

    const SCREEN: Area = Area {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };

    #[test]
    fn every_tray_tip_fits_in_63_characters() {
        let answers = [
            None,
            Some(json!({"state": "idle"})),
            Some(json!({"state": "loading"})),
            Some(json!({"state": "error", "error": "x".repeat(400)})),
        ];
        for colour in [
            StateColour::Green,
            StateColour::Amber,
            StateColour::Red,
            StateColour::Grey,
        ] {
            for answer in &answers {
                let tip = health::tray_tip(colour, answer.as_ref());
                assert!(tip.chars().count() <= MAX_TIP_CHARS, "{tip}");
                assert!(
                    tip.starts_with("TTS server") || tip.starts_with("Checking the TTS server"),
                    "{tip}"
                );
            }
        }
        // And from any /health answer, however long its words.
        let long = json!({"state": "ready", "model_name": "m".repeat(300), "error": "e".repeat(300)});
        let status = health::live_status(Some(&long), 41729, &"n".repeat(200));
        assert!(status.tray_tip.chars().count() < 64);
    }

    #[test]
    fn each_state_has_its_ring_picture() {
        for colour in [
            StateColour::Green,
            StateColour::Amber,
            StateColour::Red,
            StateColour::Grey,
        ] {
            let name = ring_name(colour);
            // The picture is there, and its name is the state's own word.
            let png = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../install/assets")
                .join(format!("kafka_ring_{name}.png"));
            assert!(png.is_file(), "{}", png.display());
            assert_eq!(serde_json::to_value(colour).unwrap(), name);
        }
    }

    #[test]
    fn the_menu_reads_as_the_wpf_one() {
        assert_eq!(menu_header("Alpha 0.12.2"), "KOAXIA TTS  \u{00B7}  ALPHA 0.12.2");
        assert_eq!(menu_header(""), "KOAXIA TTS");
        let labels: Vec<_> = menu_items(true, false).iter().map(|i| i.label).collect();
        assert_eq!(
            labels,
            [
                "Open Koaxia TTS",
                "Test voice",
                "Restart TTS server",
                "Free VRAM now",
                "Check for updates",
                "Run Kafka Doctor",
                "Open logs folder",
                "Quit Koaxia TTS"
            ]
        );
        assert_eq!(menu_items(false, false)[2].label, "Start TTS server");
        assert_eq!(menu_items(true, true)[3].label, "Unload the voice now");
        let items = menu_items(true, false);
        assert!(items[0].strong && items.iter().filter(|i| i.strong).count() == 1);
        let ruled: Vec<_> = items.iter().filter(|i| i.rule_before).map(|i| i.id).collect();
        assert_eq!(ruled, [TrayItem::Quit]);
        // The ids the page sends back: snake_case names, and nothing else.
        let ids: Vec<_> = TrayItem::ALL.iter().map(|i| serde_json::to_value(i).unwrap()).collect();
        assert_eq!(
            ids,
            [
                "open",
                "test_voice",
                "server",
                "free_vram",
                "check_updates",
                "doctor",
                "logs",
                "quit"
            ]
        );
        for item in TrayItem::ALL {
            assert_eq!(
                serde_json::from_value::<TrayItem>(serde_json::to_value(item).unwrap()).unwrap(),
                item
            );
        }
        assert!(serde_json::from_str::<TrayItem>("\"format_c\"").is_err());
    }

    #[test]
    fn the_tray_calls_the_app_by_its_product_name() {
        // Koaxia TTS since the rename (owner, 2026-12-15); the server items and Kafka Doctor keep their names.
        assert_eq!(crate::PRODUCT_NAME, "Koaxia TTS");
        let name = crate::PRODUCT_NAME;
        for online in [true, false] {
            assert_eq!(TrayItem::Open.label(online, false), format!("Open {name}"));
            assert_eq!(TrayItem::Quit.label(online, false), format!("Quit {name}"));
        }
        assert_eq!(BALLOON_TITLE, format!("{name} is still running"));
        assert_eq!(TrayItem::Doctor.label(true, false), "Run Kafka Doctor");
        for item in TrayItem::ALL {
            assert!(!item.label(true, false).contains("True Kafka"), "{item:?}");
        }
    }

    #[test]
    fn the_menu_opens_above_the_pointer_on_a_bottom_taskbar() {
        // Pointer on the tray, bottom right: the menu's bottom right corner at the pointer (less the slack).
        assert_eq!(menu_position((1800, 1060), (260, 400), SCREEN, 10), (1550, 640));
        // Clamped into the work area, right and bottom.
        assert_eq!(menu_position((1915, 1075), (260, 400), SCREEN, 10), (1660, 640));
    }

    #[test]
    fn the_menu_opens_below_the_pointer_on_a_top_taskbar() {
        let work = Area {
            left: 0,
            top: 40,
            right: 1920,
            bottom: 1080,
        };
        assert_eq!(menu_position((1800, 20), (260, 400), work, 10), (1550, 40));
        assert_eq!(menu_position((1800, 100), (260, 400), work, 10), (1550, 90));
    }

    #[test]
    fn the_menu_stays_on_a_left_taskbar_and_a_second_monitor() {
        let work = Area {
            left: 60,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        assert_eq!(menu_position((30, 1000), (260, 400), work, 10), (60, 610));
        // A monitor left of the main one (negative coordinates).
        let left_screen = Area {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1040,
        };
        assert_eq!(menu_position((-100, 1060), (260, 400), left_screen, 10), (-350, 640));
        // Bigger than the screen: its top left stays on screen.
        assert_eq!(menu_position((100, 100), (3000, 3000), SCREEN, 10), (0, 0));
    }

    #[test]
    fn the_icon_is_scaled_down_by_averaging() {
        // 4x4: the left half opaque red, the right half clear.
        let mut px = Vec::new();
        for _y in 0..4 {
            for x in 0..4 {
                px.extend_from_slice(if x < 2 { &[255, 0, 0, 255] } else { &[0, 0, 255, 0] });
            }
        }
        assert_eq!(
            downscale_rgba(&px, 4, 4, 2),
            [255, 0, 0, 255, 0, 0, 0, 0, 255, 0, 0, 255, 0, 0, 0, 0]
        );
        // Half covered: the colour stays red (no blue from clear pixels), the alpha halves.
        assert_eq!(downscale_rgba(&px, 4, 4, 1), [255, 0, 0, 128]);
        assert_eq!(downscale_rgba(&px, 4, 4, 32).len(), 32 * 32 * 4);
        assert_eq!(downscale_rgba(&px[..8], 4, 4, 2), vec![0; 16], "too short: clear");
    }

    #[test]
    fn the_question_is_centred() {
        assert_eq!(centred((440, 240), SCREEN), (740, 400));
        assert_eq!(centred((4000, 240), SCREEN), (0, 400));
    }
}

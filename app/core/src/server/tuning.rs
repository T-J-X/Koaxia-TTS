//! How fast a SoVITS voice speaks and how long it pauses after a sentence: what the player chose, in a small file of
//! its own next to `voice-settings.json`. The app writes it, and the voice's worker looks at it before every line, so a
//! change is heard on the next one with no restart and no call to the server.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Deserialize;

use serde::Deserialize;

use super::pyjson::Json;

pub const FILE_NAME: &str = "own-voice.json";

/// The least and the most of each, and one press of its button.
pub const SPEED: (f32, f32, f32) = (0.7, 1.3, 0.05);
pub const PAUSE: (f32, f32, f32) = (0.0, 1.0, 0.1);

/// The Models tab sends one button press, never a path or a replacement settings file.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Slower,
    Faster,
    Shorter,
    Longer,
    Recipe,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tuning {
    /// A factor of the pace the voice was trained at.
    pub speed: f32,
    /// Seconds of silence after a sentence.
    pub pause: f32,
}

impl Tuning {
    /// What the voices were tuned with (docs/SOVITS_V2PRO.md).
    pub const RECIPE: Tuning = Tuning {
        speed: 0.95,
        pause: 0.3,
    };

    /// Within the limits and on a step, so that equal choices are equal numbers. What is no number is the recipe's.
    pub fn of(speed: f64, pause: f64) -> Tuning {
        let on_step = |v: f64, (least, most, step): (f32, f32, f32), recipe: f32| {
            if !v.is_finite() {
                return recipe;
            }
            // In steps from zero, divided again: 0.95 is then the very number the recipe has.
            let a_unit = (1.0 / f64::from(step)).round();
            ((v * a_unit).round() / a_unit).clamp(f64::from(least), f64::from(most)) as f32
        };
        Tuning {
            speed: on_step(speed, SPEED, Self::RECIPE.speed),
            pause: on_step(pause, PAUSE, Self::RECIPE.pause),
        }
    }
}

/// What the file says; the recipe for what it lacks or what cannot be read.
pub fn load(state_dir: &Path) -> Tuning {
    read(state_dir).unwrap_or(Tuning::RECIPE)
}

/// A missing file means the recipe. A read error must not reset the other control when a button is pressed.
pub fn read(state_dir: &Path) -> std::io::Result<Tuning> {
    match std::fs::read(state_dir.join(FILE_NAME)) {
        Ok(raw) => Ok(parse(&raw)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Tuning::RECIPE),
        Err(e) => Err(e),
    }
}

/// Read the current pair on every press. A change to the speed keeps the pause and vice versa.
pub fn change(state_dir: &Path, action: Change) -> std::io::Result<Tuning> {
    let current = read(state_dir)?;
    let (speed, pause) = (f64::from(current.speed), f64::from(current.pause));
    let next = match action {
        Change::Slower => Tuning::of(speed - f64::from(SPEED.2), pause),
        Change::Faster => Tuning::of(speed + f64::from(SPEED.2), pause),
        Change::Shorter => Tuning::of(speed, pause - f64::from(PAUSE.2)),
        Change::Longer => Tuning::of(speed, pause + f64::from(PAUSE.2)),
        Change::Recipe => Tuning::RECIPE,
    };
    save(state_dir, next)?;
    Ok(next)
}

fn parse(raw: &[u8]) -> Tuning {
    let data = Json::parse(String::from_utf8_lossy(raw).trim_start_matches('\u{feff}')).ok();
    let number = |key: &str| data.as_ref()?.get(key)?.py_float();
    Tuning::of(number("speed").unwrap_or(f64::NAN), number("pause").unwrap_or(f64::NAN))
}

/// Writes the file whole or not at all. The recipe is no file: a later recipe then holds for whoever chose nothing.
pub fn save(state_dir: &Path, tuning: Tuning) -> std::io::Result<()> {
    let path = state_dir.join(FILE_NAME);
    if tuning == Tuning::RECIPE {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    // Written by hand and short: `f32` prints as 0.95, and not as the f64 next to it.
    let text = format!("{{\"speed\": {}, \"pause\": {}}}\n", tuning.speed, tuning.pause);
    std::fs::create_dir_all(state_dir)?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)
}

/// Read the small pair before trusting a cached line. Two quick presses can
/// replace the file with another of the same size and timestamp.
pub struct TuningFile {
    dir: Option<PathBuf>,
    last: Mutex<Tuning>,
}

impl TuningFile {
    pub fn new(state_dir: Option<&Path>) -> TuningFile {
        TuningFile {
            dir: state_dir.map(Path::to_owned),
            last: Mutex::new(Tuning::RECIPE),
        }
    }

    pub fn get(&self) -> Tuning {
        let Some(dir) = &self.dir else {
            return Tuning::RECIPE;
        };
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        // A missing file restores the recipe. Retry a transient read error next line.
        if let Ok(current) = read(dir) {
            *last = current;
        }
        *last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_is_kept_within_its_limits_and_the_recipe_is_no_file() {
        let dir = std::env::temp_dir().join(format!("kafka-tuning-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = TuningFile::new(Some(&dir));
        assert_eq!((load(&dir), file.get()), (Tuning::RECIPE, Tuning::RECIPE));
        save(&dir, Tuning::RECIPE).unwrap(); // with nothing to remove
        let slow = Tuning::of(0.8, 0.5);
        save(&dir, slow).unwrap();
        assert_eq!((load(&dir), file.get()), (slow, slow));
        assert_eq!(
            std::fs::read_to_string(dir.join(FILE_NAME)).unwrap(),
            "{\"speed\": 0.8, \"pause\": 0.5}\n"
        );
        for (text, wanted) in [
            ("{\"speed\": 9, \"pause\": -3}", Tuning { speed: 1.3, pause: 0.0 }),
            ("{\"speed\": 1.1}", Tuning { speed: 1.1, pause: 0.3 }),
            ("{\"speed\": \"fast\", \"pause\": null}", Tuning::RECIPE),
            ("[]", Tuning::RECIPE),
            ("{", Tuning::RECIPE),
        ] {
            std::fs::write(dir.join(FILE_NAME), text).unwrap();
            assert_eq!(load(&dir), wanted, "{text}");
        }
        save(&dir, Tuning::RECIPE).unwrap();
        assert!(!dir.join(FILE_NAME).exists());
        assert_eq!(file.get(), Tuning::RECIPE);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn steps_come_back_to_the_recipe() {
        let up = Tuning::of(
            f64::from(Tuning::RECIPE.speed) + 0.05,
            f64::from(Tuning::RECIPE.pause) + 0.1,
        );
        assert_eq!(up, Tuning { speed: 1.0, pause: 0.4 });
        assert_eq!(
            Tuning::of(f64::from(up.speed) - 0.05, f64::from(up.pause) - 0.1),
            Tuning::RECIPE
        );
        assert_eq!(Tuning::of(f64::NAN, f64::INFINITY), Tuning::RECIPE);
    }

    #[test]
    fn a_repeated_timestamp_cannot_hide_a_pause_change() {
        let dir = std::env::temp_dir().join(format!("kafka-pause-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(FILE_NAME);
        let worker = TuningFile::new(Some(&dir));
        let first = change(&dir, Change::Longer).unwrap();
        assert_eq!(worker.get(), first);
        let when = path.metadata().unwrap().modified().unwrap();
        let second = change(&dir, Change::Longer).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(when)
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(worker.get(), second);
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert_eq!(worker.get(), second); // a transient read error
        std::fs::remove_dir(&path).unwrap();
        assert_eq!(worker.get(), Tuning::RECIPE);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_buttons_move_only_their_control_and_reset_both() {
        let dir = std::env::temp_dir().join(format!("kafka-tuning-buttons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let worker = TuningFile::new(Some(&dir));
        let press = |action| change(&dir, action).unwrap();
        assert_eq!(press(Change::Faster), Tuning::of(1.0, 0.3));
        assert_eq!(press(Change::Longer), Tuning::of(1.0, 0.4));
        assert_eq!(worker.get(), Tuning::of(1.0, 0.4));
        for _ in 0..15 {
            press(Change::Shorter);
            press(Change::Slower);
        }
        assert_eq!(read(&dir).unwrap(), Tuning { speed: 0.7, pause: 0.0 });
        for _ in 0..15 {
            press(Change::Faster);
            press(Change::Longer);
        }
        assert_eq!(read(&dir).unwrap(), Tuning { speed: 1.3, pause: 1.0 });
        assert_eq!(press(Change::Recipe), Tuning::RECIPE);
        assert_eq!(worker.get(), Tuning::RECIPE);
        assert!(!dir.join(FILE_NAME).exists());
        std::fs::create_dir(dir.join(FILE_NAME)).unwrap();
        assert!(change(&dir, Change::Slower).is_err());
        assert!(serde_json::from_str::<Change>(r#""other""#).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

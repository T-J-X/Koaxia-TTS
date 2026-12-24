//! How fast a SoVITS voice speaks and how long it pauses after a sentence: what the player chose, in a small file of
//! its own next to `voice-settings.json`. The app writes it, and the voice's worker looks at it before every line, so a
//! change is heard on the next one with no restart and no call to the server.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use super::pyjson::Json;

pub const FILE_NAME: &str = "own-voice.json";

/// The least and the most of each, and one press of its button.
pub const SPEED: (f32, f32, f32) = (0.7, 1.3, 0.05);
pub const PAUSE: (f32, f32, f32) = (0.0, 1.0, 0.1);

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
    std::fs::read(state_dir.join(FILE_NAME)).map_or(Tuning::RECIPE, |raw| parse(&raw))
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

/// The file as the worker reads it: again when it changed, which costs a look at its time before each line.
pub struct TuningFile {
    path: Option<PathBuf>,
    read: Mutex<(Option<SystemTime>, Tuning)>,
}

impl TuningFile {
    pub fn new(state_dir: Option<&Path>) -> TuningFile {
        TuningFile {
            path: state_dir.map(|dir| dir.join(FILE_NAME)),
            read: Mutex::new((None, Tuning::RECIPE)),
        }
    }

    pub fn get(&self) -> Tuning {
        let mut read = self.read.lock().unwrap_or_else(|e| e.into_inner());
        let Some(path) = &self.path else {
            return read.1;
        };
        match std::fs::metadata(path).and_then(|m| m.modified()) {
            Ok(changed) if read.0 == Some(changed) => {}
            // One that cannot be read just now is read on the next line.
            Ok(changed) => {
                if let Ok(raw) = std::fs::read(path) {
                    *read = (Some(changed), parse(&raw));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => *read = (None, Tuning::RECIPE),
            Err(_) => {}
        }
        read.1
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
}

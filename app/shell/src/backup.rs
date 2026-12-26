//! The --backup-voice child has its own CPU session. The app supplies the full paths to
//! both the runtime and the separate English phonemizer from the installed kit.

use std::ffi::OsString;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};

use kafka_app_core::server::backup::{self, Speaker};
use kafka_app_core::server::phoneme_client::PhonemeClient;
use kafka_lux::backup::BackupVoice;

struct Backup {
    voice: BackupVoice,
    helper: PhonemeClient,
}

impl Speaker for Backup {
    fn sentences(&mut self, text: &str) -> Result<Vec<String>, String> {
        self.helper
            .sentences(text)
            .map_err(|e| format!("reading the line: {e}"))
    }

    fn say(&mut self, phones: &str, speed: f64) -> Result<Vec<f32>, String> {
        self.voice.say(phones, speed).map_err(|e| e.to_string())
    }
}

fn helper(exe: &Path) -> Result<PathBuf, String> {
    let dir = exe
        .parent()
        .filter(|dir| dir.is_absolute())
        .ok_or("missing app folder")?;
    let name = if cfg!(windows) {
        kafka_app_core::launch::PHONEMES_IMAGE
    } else {
        "koaxia-phonemes"
    };
    Ok(dir.join("phonemes").join(name))
}

fn load(args: &[OsString]) -> Result<Backup, String> {
    let [flag, model] = args else {
        return Err("expected --piper and the backup model".into());
    };
    if flag != "--piper" || model.is_empty() {
        return Err("expected --piper and the backup model".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let model = backup::installed_model(&exe, Path::new(model))?;
    let runtime = super::sovits::runtime(Some(&exe))?;
    let voice = BackupVoice::load(&model, &runtime).map_err(|e| e.to_string())?;
    let helper = PhonemeClient::start(&helper(&exe)?).map_err(|e| format!("starting the phoneme helper: {e}"))?;
    Ok(Backup { voice, helper })
}

pub fn main(args: &[OsString]) -> i32 {
    let input = BufReader::new(io::stdin());
    match backup::serve(input, io::stdout().lock(), || load(args)) {
        Ok(()) => 0,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => 0,
        Err(error) => {
            eprintln!("backup voice: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_installed_helper_and_a_model_argument() {
        let exe = std::env::current_exe().unwrap();
        let path = helper(&exe).unwrap();
        assert_eq!(path.parent().unwrap(), exe.parent().unwrap().join("phonemes"));
        assert!(helper(Path::new("relative/Koaxia TTS.exe")).is_err());
        assert!(load(&[]).is_err());
        assert!(load(&["--helper".into(), "other.exe".into()]).is_err());
        assert!(load(&["--piper".into(), "".into()]).is_err());
    }
}

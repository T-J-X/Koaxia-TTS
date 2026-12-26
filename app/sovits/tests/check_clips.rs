//! The clip check must work before any model or ONNX Runtime is installed.

use std::path::Path;
use std::process::Command;

use kafka_lux::dsp::wav_bytes;

fn check() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sovits-say"));
    cmd.env("ORT_DYLIB_PATH", "missing-library").arg("--check-clips");
    cmd
}

#[test]
fn the_public_clips_need_no_model_and_their_names_stay_private() {
    let refs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../refs");
    let checked = check()
        .arg(refs.join("kafka_ref_clean.wav"))
        .arg(refs.join("kafka_ref_short.wav"))
        .output()
        .unwrap();
    assert!(checked.status.success());
    assert!(checked.stderr.is_empty());
    let report = String::from_utf8(checked.stdout).unwrap();
    assert!(!report.contains("kafka_ref"));
    assert!(report.contains("Clip 1  24000 Hz, 9.515 s, RMS -17.5 dBFS"));
    assert!(report.contains("Clip 2  24000 Hz, 4.750 s, RMS -16.9 dBFS"));
    assert_eq!(report.matches("0 samples near full scale, 0 flat peaks").count(), 2);
}

#[test]
fn warnings_are_advice_and_bad_files_do_not_hide_the_next_take_or_leak_paths() {
    let dir = std::env::temp_dir().join(format!("private clip check {}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("private take.wav");
    let wav = wav_bytes(&[0.0; 24_000], 8000);
    std::fs::write(&file, &wav).unwrap();
    let warned = check().arg(&file).output().unwrap();
    assert!(warned.status.success());
    assert!(String::from_utf8_lossy(&warned.stdout).contains("silent"));
    // A faster-rate clip is compared only to the first rate. A failed first file must never
    // silently make a different clip the baseline.
    let refs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../refs");
    let higher = refs.join("kafka_ref_short.wav");
    let pair = check().arg(&file).arg(&higher).output().unwrap();
    assert!(pair.status.success());
    assert!(String::from_utf8_lossy(&pair.stdout).contains("Power above 4000 Hz"));
    let bad = dir.join("private invalid.wav");
    std::fs::write(&bad, b"private").unwrap();
    let mixed = check()
        .arg(dir.join("private missing.wav"))
        .arg(&bad)
        .arg(&file)
        .arg(higher)
        .output()
        .unwrap();
    assert!(!mixed.status.success());
    let out = String::from_utf8(mixed.stdout).unwrap();
    assert!(out.contains("not a WAV") && out.contains("Clip 3  8000 Hz"));
    assert!(!out.contains("Power above"));
    assert!(!out.contains("private") && !String::from_utf8_lossy(&mixed.stderr).contains("private"));
    assert_eq!(std::fs::read(&file).unwrap(), wav);
    assert!(!check().arg("--model").arg(&dir).output().unwrap().status.success());
    assert!(!check().output().unwrap().status.success());
    std::fs::remove_dir_all(&dir).unwrap();
}

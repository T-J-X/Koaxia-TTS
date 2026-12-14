//! `luxtts-onnx.json`, written by `tools/export_luxtts_onnx.py` beside the graphs.

use std::path::Path;

use serde::Deserialize;

use crate::{Error, Result};

/// The settings the graphs were exported with, and the ones `LuxTTSBackend` speaks with.
#[derive(Debug, Clone, Deserialize)]
pub struct LuxConfig {
    pub format: u32,
    pub sample_rate: u32,
    pub n_fft: usize,
    pub hop_length: usize,
    pub n_mels: usize,
    pub feat_scale: f32,
    pub num_steps: usize,
    pub guidance_scale: f32,
    pub t_shift: f32,
    pub speed: f32,
    pub target_rms: f32,
    pub pad_id: i64,
    #[serde(default = "default_max_frames")]
    pub max_frames: usize,
}

fn default_max_frames() -> usize {
    8000
}

impl Default for LuxConfig {
    /// `LuxTTSBackend`'s defaults, for upstream graphs that come without a `luxtts-onnx.json`.
    fn default() -> Self {
        LuxConfig {
            format: 1,
            sample_rate: 24_000,
            n_fft: 1024,
            hop_length: 256,
            n_mels: 100,
            feat_scale: 0.1,
            num_steps: 4,
            guidance_scale: 3.0,
            t_shift: 0.5,
            speed: 1.15,
            target_rms: 0.1,
            pad_id: 0,
            max_frames: default_max_frames(),
        }
    }
}

impl LuxConfig {
    /// Reads `luxtts-onnx.json` from the model folder, or the defaults when it is not there.
    pub fn load(folder: &Path) -> Result<Self> {
        let path = folder.join("luxtts-onnx.json");
        if !path.is_file() {
            return Ok(LuxConfig::default());
        }
        let cfg: LuxConfig = serde_json::from_slice(&crate::read_file(&path)?)
            .map_err(|e| Error::Format(format!("{}: {e}", path.display())))?;
        if cfg.format != 1 {
            return Err(Error::Format(format!(
                "{}: unknown format {}",
                path.display(),
                cfg.format
            )));
        }
        if cfg.n_fft != 1024
            || cfg.hop_length != 256
            || cfg.n_mels != 100
            || cfg.sample_rate != 24_000
        {
            return Err(Error::Format(format!(
                "{}: only the 24 kHz Vocos head is supported",
                path.display()
            )));
        }
        if cfg.num_steps == 0 || cfg.num_steps > 64 {
            return Err(Error::Format(format!(
                "{}: num_steps {} is out of range",
                path.display(),
                cfg.num_steps
            )));
        }
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_exported_file() {
        let json = r#"{"format": 1, "sample_rate": 24000, "n_fft": 1024, "hop_length": 256, "n_mels": 100,
            "feat_scale": 0.1, "num_steps": 4, "guidance_scale": 3.0, "t_shift": 0.5, "speed": 1.15,
            "target_rms": 0.1, "pad_id": 0, "language": "en-us", "max_frames": 8000, "model": {}}"#;
        let cfg: LuxConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.num_steps, 4);
        assert_eq!(cfg.max_frames, 8000);
        assert_eq!(cfg.speed, 1.15);
    }

    #[test]
    fn missing_file_gives_the_backend_defaults() {
        let cfg = LuxConfig::load(Path::new("/nonexistent-lux-folder")).unwrap();
        assert_eq!(
            (cfg.num_steps, cfg.guidance_scale, cfg.t_shift, cfg.speed),
            (4, 3.0, 0.5, 1.15)
        );
    }
}

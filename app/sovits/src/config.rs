//! `sovits-onnx.json`, written by the export tool beside the graphs, and the folder's readiness for
//! `GET /models`.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{Error, Result, read_text};

/// The graphs that only read the reference clips (HuBERT, the quantizer, the speaker model and the reference
/// encoder). A voice file (`voice.json`, [`crate::engine::SovitsEngine::save_voice`]) holds what they give, so
/// a folder with one does not need them, nor their 450 MB.
pub const VOICE_GRAPHS: [&str; 4] = ["hubert", "vq_encode", "sv", "ref_ge"];
/// The graphs every line runs.
pub const LINE_GRAPHS: [&str; 3] = ["t2s_prefill", "t2s_decode", "vits"];
/// The encoded voice beside the graphs.
pub const VOICE_FILE: &str = "voice.json";

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SovitsConfig {
    pub format: u32,
    /// "v2Pro" or "v2ProPlus".
    pub version: String,
    pub sample_rate: u32,
    pub filter_length: usize,
    pub hop_length: usize,
    pub win_length: usize,
    /// The semantic vocabulary with the end token (1025); the end token is the last.
    pub vocab: usize,
    pub layers: usize,
    pub hidden: usize,
    /// VITS latent channels (the noise is (1, inter_channels, 2 * tokens)).
    pub inter_channels: usize,
    /// The voice embedding's size (gin_channels).
    #[serde(default = "gin")]
    pub gin_channels: usize,
    /// Upstream stops a line after 50 * max_sec tokens.
    pub max_sec: usize,
    #[serde(default = "half")]
    pub noise_scale: f32,
    /// The graphs' file suffix for weights quantised to int8 ("" when none were written).
    #[serde(default)]
    pub int8_suffix: String,
}

fn gin() -> usize {
    1024
}

fn half() -> f32 {
    0.5
}

impl SovitsConfig {
    pub fn load(folder: &Path) -> Result<Self> {
        let text = read_text(&folder.join("sovits-onnx.json"))?;
        let cfg: SovitsConfig =
            serde_json::from_str(&text).map_err(|e| Error::Format(format!("sovits-onnx.json: {e}")))?;
        if cfg.format != 1 {
            return Err(Error::Format(format!(
                "sovits-onnx.json format {} (this build reads 1)",
                cfg.format
            )));
        }
        if cfg.vocab < 2 || cfg.layers == 0 || cfg.hop_length == 0 {
            return Err(Error::Format("sovits-onnx.json has an empty model".into()));
        }
        Ok(cfg)
    }

    pub fn eos(&self) -> usize {
        self.vocab - 1
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OnnxStatus {
    pub engine: &'static str,
    pub ready: bool,
    /// The voice comes from `voice.json` (no reference graphs needed).
    pub voice_file: bool,
    pub missing: Vec<String>,
    pub error: Option<String>,
}

/// What `GET /models` shows for a folder of exported graphs. Ready means the line graphs, the front end's
/// data and the config are there, and either a voice file or the graphs that encode the clips.
pub fn onnx_status(folder: &Path) -> OnnxStatus {
    let file = |f: &str| folder.join(f).is_file();
    let mut missing: Vec<String> = LINE_GRAPHS
        .iter()
        .map(|g| format!("{g}.onnx"))
        .chain(crate::text::FILES.iter().map(|f| f.to_string()))
        .chain(std::iter::once("sovits-onnx.json".to_string()))
        .filter(|f| !file(f))
        .collect();
    let voice_file = file(VOICE_FILE);
    if !voice_file {
        missing.extend(VOICE_GRAPHS.iter().map(|g| format!("{g}.onnx")).filter(|f| !file(f)));
    }
    missing.sort();
    let error = if missing.is_empty() {
        SovitsConfig::load(folder).err().map(|e| e.to_string())
    } else {
        None
    };
    OnnxStatus {
        engine: "onnx",
        ready: missing.is_empty() && error.is_none(),
        voice_file,
        missing,
        error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_file_stands_in_for_the_reference_graphs() {
        let dir = std::env::temp_dir().join(format!("kafka-sovits-status-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = r#"{"format":1,"version":"v2Pro","sample_rate":32000,"filter_length":2048,"hop_length":640,
            "win_length":2048,"vocab":1025,"layers":24,"hidden":512,"inter_channels":192,"max_sec":54}"#;
        std::fs::write(dir.join("sovits-onnx.json"), cfg).unwrap();
        for f in LINE_GRAPHS
            .iter()
            .map(|g| format!("{g}.onnx"))
            .chain(crate::text::FILES.iter().map(|f| f.to_string()))
        {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let without = onnx_status(&dir);
        assert!(!without.ready && !without.voice_file);
        assert_eq!(without.missing.len(), VOICE_GRAPHS.len(), "{:?}", without.missing);
        std::fs::write(dir.join(VOICE_FILE), b"{}").unwrap();
        let with = onnx_status(&dir);
        assert!(with.ready && with.voice_file, "{with:?}");
        assert_eq!(SovitsConfig::load(&dir).unwrap().gin_channels, 1024);
        std::fs::remove_dir_all(&dir).ok();
    }
}

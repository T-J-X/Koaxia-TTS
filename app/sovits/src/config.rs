//! `sovits-onnx.json`, written by the export tool beside the graphs, and the folder's readiness for
//! `GET /models`.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{Error, Result, read_text};

/// The graphs, in the order the engine opens them. The first four only read the reference clip and are
/// closed again once it is encoded.
pub const GRAPHS: [&str; 7] = [
    "hubert",
    "vq_encode",
    "sv",
    "ref_ge",
    "t2s_prefill",
    "t2s_decode",
    "vits",
];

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
    /// Upstream stops a line after 50 * max_sec tokens.
    pub max_sec: usize,
    #[serde(default = "half")]
    pub noise_scale: f32,
    /// The graphs' file suffix for weights quantised to int8 ("" when none were written).
    #[serde(default)]
    pub int8_suffix: String,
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
    pub missing: Vec<String>,
    pub error: Option<String>,
}

/// What `GET /models` shows for a folder of exported graphs.
pub fn onnx_status(folder: &Path) -> OnnxStatus {
    let mut missing: Vec<String> = GRAPHS
        .iter()
        .map(|g| format!("{g}.onnx"))
        .chain(crate::text::FILES.iter().map(|f| f.to_string()))
        .chain(std::iter::once("sovits-onnx.json".to_string()))
        .filter(|f| !folder.join(f).is_file())
        .collect();
    missing.sort();
    let error = if missing.is_empty() {
        SovitsConfig::load(folder).err().map(|e| e.to_string())
    } else {
        None
    };
    OnnxStatus {
        engine: "onnx",
        ready: missing.is_empty() && error.is_none(),
        missing,
        error,
    }
}

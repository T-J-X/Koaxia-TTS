//! `sovits-onnx.json`, written by the export tool beside the graphs, and the folder's readiness for
//! `GET /models`.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::voice::Voice;
use crate::{Error, Result, read_text};

/// The decoder's graphs, which every line runs after the GPT's ([`crate::gpt`]): what makes a sentence's frames, and
/// what makes the sound of them.
const DECODER: [&str; 2] = ["vits_latent", "vits_sound"];
/// The decoder in a folder of format 2.
const DECODER_IN_ONE: [&str; 1] = ["vits"];
/// The graphs that only read reference clips (HuBERT, the quantizer, the speaker model and the reference
/// encoder), written with `--voice-graphs`. A folder with a voice file does not need them.
pub const VOICE_GRAPHS: [&str; 4] = ["hubert", "vq_encode", "sv", "ref_ge"];
/// The encoded voice beside the graphs ([`crate::voice::Voice`]).
pub const VOICE_FILE: &str = "voice.json";
/// The layout of the graphs' inputs and outputs that the export writes. This build also runs the one before it.
const FORMAT: u32 = 3;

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
    pub heads: usize,
    pub hidden: usize,
    /// The decoder's latent channels: the noise is (1, inter_channels, frames).
    pub inter_channels: usize,
    /// The voice embedding's size (gin_channels).
    pub gin_channels: usize,
    /// Upstream stops a line after 50 * max_sec tokens.
    pub max_sec: usize,
    #[serde(default = "half")]
    pub noise_scale: f32,
}

fn half() -> f32 {
    0.5
}

impl SovitsConfig {
    pub fn load(folder: &Path) -> Result<Self> {
        let text = read_text(&folder.join("sovits-onnx.json"))?;
        let cfg: SovitsConfig =
            serde_json::from_str(&text).map_err(|e| Error::Format(format!("sovits-onnx.json: {e}")))?;
        if !(FORMAT - 1..=FORMAT).contains(&cfg.format) {
            return Err(Error::Format(format!(
                "sovits-onnx.json has format {} and this build reads {} and {FORMAT}: export the model again",
                cfg.format,
                FORMAT - 1
            )));
        }
        // v2 Pro and Plus both give 640 samples per frame at 32 kHz. Even a small error
        // in the rate can make the resampler allocate a filter for thousands of phases.
        if !matches!(cfg.version.as_str(), "v2Pro" | "v2ProPlus")
            || cfg.sample_rate != 32_000
            || cfg.hop_length != 640
            || !(640..=8192).contains(&cfg.filter_length)
            || cfg.win_length != cfg.filter_length
        {
            return Err(Error::Format(
                "sovits-onnx.json does not describe v2 Pro or Plus audio at 32 kHz".into(),
            ));
        }
        // Bound the dimensions *before* allocating GPT caches or decoder noise. The cache
        // has a key and value per layer, each hidden units wide, at every position.
        if !(2..=4096).contains(&cfg.vocab)
            || !(1..=64).contains(&cfg.layers)
            || !(1..=64).contains(&cfg.heads)
            || !(1..=2048).contains(&cfg.hidden)
            || !cfg.hidden.is_multiple_of(cfg.heads)
            || cfg.layers * cfg.hidden > 2 * 24 * 512
            || !(1..=512).contains(&cfg.inter_channels)
            || !(1..=4096).contains(&cfg.gin_channels)
            || !(1..=3600).contains(&cfg.max_sec)
            || !cfg.noise_scale.is_finite()
            || cfg.noise_scale < 0.0
        {
            return Err(Error::Format(
                "unsupported model dimensions or noise in sovits-onnx.json".into(),
            ));
        }
        Ok(cfg)
    }

    pub fn eos(&self) -> usize {
        self.vocab - 1
    }

    /// The decoder's graphs, by the names of their files without the ending.
    pub fn decoder(&self) -> &'static [&'static str] {
        if self.format < FORMAT {
            &DECODER_IN_ONE
        } else {
            &DECODER
        }
    }

    /// The exact decoder files to load and include in the phrase cache's identity.
    pub fn decoder_files(&self, fp16: bool) -> Vec<String> {
        let end = if fp16 { "_fp16.onnx" } else { ".onnx" };
        self.decoder().iter().map(|graph| format!("{graph}{end}")).collect()
    }
}

/// [`SovitsConfig::decoder`] of a folder. One without a config that can be read should have what the export writes now.
pub(crate) fn decoder_of(folder: &Path) -> &'static [&'static str] {
    SovitsConfig::load(folder).map_or(&DECODER, |cfg| cfg.decoder())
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
/// data and a config this build reads are there (of the GPT, full precision or int8), and either a voice file that fits it or the graphs that encode
/// the clips.
pub fn onnx_status(folder: &Path) -> OnnxStatus {
    let file = |f: &str| folder.join(f).is_file();
    let mut missing: Vec<String> = std::iter::once(&"t2s")
        .chain(decoder_of(folder))
        .map(|g| format!("{g}.onnx"))
        .chain(crate::text::FILES.iter().map(|f| f.to_string()))
        .chain(std::iter::once("sovits-onnx.json".to_string()))
        .filter(|f| !file(f) && !(f == "t2s.onnx" && file("t2s_int8.onnx")))
        .collect();
    let voice_file = file(VOICE_FILE);
    if !voice_file {
        missing.extend(VOICE_GRAPHS.iter().map(|g| format!("{g}.onnx")).filter(|f| !file(f)));
    }
    missing.sort();
    let error = if missing.is_empty() {
        let check = || {
            let cfg = SovitsConfig::load(folder)?;
            if voice_file {
                Voice::read(&folder.join(VOICE_FILE))?.check(&cfg)?;
            }
            Ok(())
        };
        check().err().map(|e: Error| e.to_string())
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
pub(crate) mod tests {
    use super::*;

    pub const V2PRO: &str = r#"{"format":3,"version":"v2Pro","sample_rate":32000,"filter_length":2048,"hop_length":640,
        "win_length":2048,"vocab":1025,"layers":24,"heads":16,"hidden":512,"inter_channels":192,"gin_channels":1024,
        "max_sec":57}"#;

    /// The public v2 Pro model's config.
    pub fn v2pro() -> SovitsConfig {
        serde_json::from_str(V2PRO).unwrap()
    }

    #[test]
    fn audio_and_cache_dimensions_are_checked_before_loading_either_layout() {
        let dir = std::env::temp_dir().join(format!("kafka-sovits-sizes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |v: &serde_json::Value| std::fs::write(dir.join("sovits-onnx.json"), v.to_string()).unwrap();
        for format in [2, 3] {
            let mut ok = serde_json::json!(v2pro());
            ok["format"] = format.into();
            ok["version"] = "v2ProPlus".into();
            write(&ok);
            SovitsConfig::load(&dir).unwrap();
            for (field, value) in [
                ("sample_rate", 32_003),
                ("hop_length", 320),
                ("win_length", 1024),
                ("filter_length", 65536),
                ("hidden", 2048),
                ("layers", 65),
                ("heads", 0),
                ("inter_channels", 65536),
                ("gin_channels", 8192),
                ("max_sec", 0),
                ("vocab", 65536),
                ("noise_scale", -1),
            ] {
                let mut bad = ok.clone();
                bad[field] = value.into();
                write(&bad);
                assert!(matches!(SovitsConfig::load(&dir), Err(Error::Format(_))), "{field}");
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_voice_file_stands_in_for_the_reference_graphs() {
        let dir = std::env::temp_dir().join(format!("kafka-sovits-status-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("sovits-onnx.json"), V2PRO).unwrap();
        for f in ["t2s", "vits_latent", "vits_sound"]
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
        let broken = onnx_status(&dir);
        assert!(!broken.ready && broken.error.is_some(), "{broken:?}");
        crate::voice::tests::voice().write(&dir.join(VOICE_FILE)).unwrap();
        let with = onnx_status(&dir);
        assert!(with.ready && with.voice_file, "{with:?}");
        std::fs::rename(dir.join("t2s.onnx"), dir.join("t2s_int8.onnx")).unwrap();
        assert!(onnx_status(&dir).ready, "only the int8 GPT is enough");
        std::fs::remove_file(dir.join("t2s_int8.onnx")).unwrap();
        assert_eq!(onnx_status(&dir).missing, ["t2s.onnx"]);
        std::fs::write(dir.join("t2s.onnx"), b"").unwrap();
        let cfg = SovitsConfig::load(&dir).unwrap();
        assert_eq!(cfg.decoder_files(false), ["vits_latent.onnx", "vits_sound.onnx"]);
        assert_eq!(
            cfg.decoder_files(true),
            ["vits_latent_fp16.onnx", "vits_sound_fp16.onnx"]
        );
        assert_eq!((cfg.gin_channels, cfg.eos(), cfg.noise_scale), (1024, 1024, 0.5));
        // The format before has the decoder in one graph, and goes on speaking.
        std::fs::write(
            dir.join("sovits-onnx.json"),
            V2PRO.replace("\"format\":3", "\"format\":2"),
        )
        .unwrap();
        assert_eq!(onnx_status(&dir).missing, ["vits.onnx"]);
        std::fs::write(dir.join("vits.onnx"), b"").unwrap();
        assert!(onnx_status(&dir).ready && decoder_of(&dir) == ["vits"]);
        let old = SovitsConfig::load(&dir).unwrap();
        assert_eq!(old.decoder_files(false), ["vits.onnx"]);
        assert_eq!(old.decoder_files(true), ["vits_fp16.onnx"]);
        // Another layout, and sizes that make no model.
        for (from, to) in [
            ("\"format\":3", "\"format\":1"),
            ("\"format\":3", "\"format\":4"),
            ("\"heads\":16", "\"heads\":0"),
            ("\"heads\":16", "\"heads\":7"),
        ] {
            std::fs::write(dir.join("sovits-onnx.json"), V2PRO.replace(from, to)).unwrap();
            assert!(matches!(SovitsConfig::load(&dir), Err(Error::Format(_))), "{to}");
            assert!(!onnx_status(&dir).ready);
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}

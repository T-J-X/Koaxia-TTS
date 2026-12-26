//! Kafka's voice models: a port of `server/kafkatts/models.py`. The curated catalog (data, in [`CATALOG_TABLE`]),
//! the active model saved in `active-model.json`, the installed Hugging Face models, the Hugging Face search
//! scored against the PC, and downloads from Hugging Face in a thread of their own (`.part` files, the
//! `.kafka_downloading` and `.kafka_complete.json` markers, a disk space check with a 512 MB buffer, cancel,
//! and gated or private repositories refused with words the Models tab shows).
//!
//! Every dict the Python module returns is built here with the same keys, order and types, and every message
//! has the same words.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::{self, Write as _};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::cli::SOVITS;
use super::hardware::{disk_free_bytes, existing_ancestor};
use super::hf_http::{self, HttpError};
use super::hooks::{self, HF_SITE};
use super::pyjson::{Json, py_round};
use super::voices::OwnVoices;

/// The file name endings that count as model weights.
pub const WEIGHT_EXTENSIONS: &[&str] = &[".safetensors", ".bin", ".pt", ".pth", ".onnx"];
/// The safety buffer the disk must have free on top of a download.
/// How far past its stated size a downloaded file may run.
const SIZE_SLACK: u64 = 64 << 20;
pub const DISK_HEADROOM_BYTES: u64 = 512 * 1024 * 1024;
/// What `/hf/download` and `/hf/status` say (as "reason" and "error_kind") when a model needs a Hugging Face
/// login.
pub const NEEDS_HF_LOGIN: &str = "needs_hf_login";

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
const API_TIMEOUT: Duration = Duration::from_secs(10);
const FILE_TIMEOUT: Duration = Duration::from_secs(60);
const CHUNK: usize = 1 << 20;

/// The words the Models tab shows for a gated or private repository: Kafka downloads without a Hugging Face
/// account, so such a model cannot be fetched here at all.
pub fn hf_login_message(repo: &str) -> String {
    format!(
        "{repo} needs a Hugging Face login (it is gated or private). Kafka downloads models without \
         an account, so it cannot fetch this one: pick a model that is not gated."
    )
}

/// A gated or private repository: Hugging Face says so in the model's details ("gated"), or answers 401/403.
/// Its message is [`hf_login_message`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatedModelError {
    pub repo: String,
    /// What showed it (for the log), e.g. `HTTP 401 for model.safetensors`.
    pub detail: String,
}

impl GatedModelError {
    pub fn new(repo: &str, detail: impl Into<String>) -> Self {
        GatedModelError {
            repo: repo.to_string(),
            detail: detail.into(),
        }
    }

    pub fn message(&self) -> String {
        hf_login_message(&self.repo)
    }

    /// The JSON body of the refusal: the UI shows `error`, and can tell it apart by `reason`.
    pub fn payload(&self) -> Json {
        Json::obj()
            .with("ok", false)
            .with("gated", true)
            .with("needs_login", true)
            .with("reason", NEEDS_HF_LOGIN)
            .with("repo", self.repo.as_str())
            .with("url", format!("{HF_SITE}/{}", self.repo))
            .with("error", self.message())
    }
}

impl fmt::Display for GatedModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for GatedModelError {}

/// Why a Hugging Face search, plan or download failed, sorted as the Python code sorts its exceptions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HfError {
    /// A gated or private repository (`GatedModelError`).
    Gated(GatedModelError),
    /// `POST /hf/cancel` (`DownloadCancelled`).
    Cancelled,
    /// Python's `ValueError` (bad paths, no files, not enough disk space, JSON that does not parse).
    Invalid(String),
    /// Anything else: the Python exception's type name and `str(exc)`.
    Failed { kind: String, message: String },
}

impl HfError {
    fn failed(kind: &str, message: impl Into<String>) -> Self {
        HfError::Failed {
            kind: kind.to_string(),
            message: message.into(),
        }
    }

    /// `type(exc).__name__`.
    pub fn type_name(&self) -> &str {
        match self {
            HfError::Gated(_) => "GatedModelError",
            HfError::Cancelled => "DownloadCancelled",
            HfError::Invalid(_) => "ValueError",
            HfError::Failed { kind, .. } => kind,
        }
    }

    fn from_http(err: HttpError) -> Self {
        HfError::failed(err.python_type(), err.to_string())
    }

    /// An answer `urlopen` would raise `HTTPError` for.
    fn status(resp: &hf_http::Response) -> Self {
        HfError::failed("HTTPError", resp.error_text())
    }
}

impl From<io::Error> for HfError {
    fn from(err: io::Error) -> Self {
        match err.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => HfError::failed("TimeoutError", "timed out"),
            _ => HfError::failed("OSError", err.to_string()),
        }
    }
}

impl fmt::Display for HfError {
    /// `str(exc)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HfError::Gated(g) => f.write_str(&g.message()),
            HfError::Cancelled => f.write_str("cancelled"),
            HfError::Invalid(m) | HfError::Failed { message: m, .. } => f.write_str(m),
        }
    }
}

impl std::error::Error for HfError {}

// ---------------------------------------------------------------------------------------------------------
// The catalog

/// A model Kafka can run or download.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSpec {
    pub id: String,
    pub name: String,
    pub badge: String,
    pub tagline: String,
    pub repo: String,
    /// "qwen", "luxtts" or "sovits-v2pro" ([`SOVITS`]), or the id of an engine added by hand.
    pub backend: String,
    pub folder_name: String,
    pub size_gb: f64,
    pub vram_gb: f64,
    pub speed_hint: String,
    /// Empty: download the whole Hugging Face repository.
    pub files: Vec<String>,
    /// The files that prove the local folder is complete.
    pub required_files: Vec<String>,
    /// An engine added by hand (`server/engines/<folder>`, [`super::engines`]): its weights folder. Or the folder of a
    /// voice this exe speaks itself.
    pub engine: Option<PathBuf>,
    /// The commit downloaded (`main`: the repository's head). A curated model from a repository the kit does not
    /// control is fetched at one commit, and each of its files must have its SHA-256 ([`ModelSpec::sha256`]).
    pub revision: String,
    /// (file, SHA-256 in lowercase hex): checked before the file takes its place; a file not listed is not pinned.
    pub sha256: Vec<(String, String)>,
}

impl ModelSpec {
    /// GPT-SoVITS v2 Pro with the player's voice in `folder` ([`super::voices`]). Only this server lists it: the
    /// Python one could not start it.
    pub fn own_voice(folder: &Path, id: &str) -> ModelSpec {
        ModelSpec {
            id: id.into(),
            name: "GPT-SoVITS v2 Pro".into(),
            badge: "YOUR VOICE".into(),
            tagline: "Your own trained voice (GPT-SoVITS v2 Pro). It is on this PC only.".into(),
            repo: format!("voices/{id}"),
            backend: SOVITS.into(),
            folder_name: format!("voices--{}", id.replace(':', "-")),
            size_gb: 0.0,
            vram_gb: 0.0,
            speed_hint: String::new(),
            files: Vec::new(),
            required_files: vec!["voice.json".into()],
            engine: Some(folder.to_path_buf()),
            revision: "main".into(),
            sha256: Vec::new(),
        }
    }

    fn is_public_voice(&self) -> bool {
        self.id == SOVITS && self.repo == super::voices::PUBLIC_REPO
    }

    fn voice_error(&self) -> &'static str {
        if self.is_public_voice() {
            "The included voice is missing or incompatible. Reinstall Koaxia TTS to restore it."
        } else {
            VOICE_NOT_WHOLE
        }
    }

    /// What its card is called: the name, but for a voice of the player's own its folder's. That one is for the page
    /// only, never for a log or `/health`.
    pub fn label(&self) -> String {
        match &self.engine {
            Some(folder) if self.backend == SOVITS && !self.is_public_voice() => {
                folder.file_name().unwrap_or_default().to_string_lossy().into_owned()
            }
            _ => self.name.clone(),
        }
    }

    /// Where it is, for a log.
    pub fn place(&self, folder: &Path) -> String {
        if self.is_public_voice() {
            "the included voice".into()
        } else if self.backend == SOVITS {
            "a voice of the player's own".into()
        } else {
            folder.display().to_string()
        }
    }

    /// The SHA-256 `rel` must have, or `None` when it is not pinned (`pinned_sha256` in models.py).
    pub fn pinned_sha256(&self, rel: &str) -> Option<&str> {
        self.sha256
            .iter()
            .find(|(name, _)| name == rel)
            .map(|(_, h)| h.as_str())
    }
}

/// What a voice of the player's own says that this build cannot speak with.
pub const VOICE_NOT_WHOLE: &str = "Not complete, or made by another version. Make it again with the starter pack.";

const NO_DOWNLOADS: &str = "This kit uses the included voice and your own voices. Model downloads are unavailable.";

/// One row of [`CATALOG_TABLE`].
pub struct CatalogEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub badge: &'static str,
    pub tagline: &'static str,
    pub repo: &'static str,
    pub backend: &'static str,
    pub folder_name: &'static str,
    pub size_gb: f64,
    pub vram_gb: f64,
    pub speed_hint: &'static str,
    pub files: &'static [&'static str],
    pub required_files: &'static [&'static str],
    pub revision: &'static str,
    pub sha256: &'static [(&'static str, &'static str)],
}

/// The curated catalog, in the order the Models tab lists it (`CATALOG` in models.py).
pub const CATALOG_TABLE: &[CatalogEntry] = &[
    CatalogEntry {
        id: "qwen-1.7b",
        name: "Qwen3-TTS 1.7B",
        badge: "HERO QUALITY",
        tagline: "Richest Kafka likeness and emotional delivery (bundled default).",
        repo: "Qwen/Qwen3-TTS-12Hz-1.7B-Base",
        backend: "qwen",
        folder_name: "Qwen--Qwen3-TTS-12Hz-1.7B-Base",
        size_gb: 4.5,
        vram_gb: 4.2,
        speed_hint: "1.7x RT",
        files: &[],
        required_files: &["config.json", "model.safetensors"],
        // The repository's head on 23 Jan 2026: the same files and hashes as the kit's own (tools/kit-inputs).
        revision: "fd4b254389122332181a7c3db7f27e918eec64e3",
        sha256: &[
            (
                "config.json",
                "b4f01752d15a488abde3e1ab44723ae4f4b9e68a4037257b098b3737893cc1f9",
            ),
            (
                "generation_config.json",
                "f1b90b4513f3b34c62851049e2492d7b4c5940daf1276f89c82b8ef04127f3aa",
            ),
            (
                "merges.txt",
                "599bab54075088774b1733fde865d5bd747cbcc7a547c5bc12610e874e26f5e3",
            ),
            (
                "model.safetensors",
                "38fc7fc51c5e776e840414b6fd443962e9411b9654888fd7913e4da643cb857c",
            ),
            (
                "preprocessor_config.json",
                "efdde1022ea9d76928bf7a9cd53139138f5ba2e466e837f08f6105ab1af1c119",
            ),
            (
                "speech_tokenizer/config.json",
                "ee65bb901c876664ab8707c487157aa1a6ee57c65969b28fb5ec9dc211e68167",
            ),
            (
                "speech_tokenizer/configuration.json",
                "6bc26d64eb5024b4d1dab5a52371958b429256d6c9d59787f1f5294a54e0cebd",
            ),
            (
                "speech_tokenizer/model.safetensors",
                "836b7b357f5ea43e889936a3709af68dfe3751881acefe4ecf0dbd30ba571258",
            ),
            (
                "speech_tokenizer/preprocessor_config.json",
                "fcb3805e597e786d4067706e602f6688524640f8d3396790e2e09b5942fcbdfb",
            ),
            (
                "tokenizer_config.json",
                "dc3c31c3bdaedd5016382bb3cbe07323026775ad51f5a4fb564505992ae4a670",
            ),
            (
                "vocab.json",
                "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910",
            ),
        ],
    },
    CatalogEntry {
        id: "qwen-0.6b",
        name: "Qwen3-TTS 0.6B",
        badge: "HALF VRAM",
        tagline: "Same Qwen neural voice at half the GPU memory for 8 GB cards.",
        repo: "Qwen/Qwen3-TTS-12Hz-0.6B-Base",
        backend: "qwen",
        folder_name: "Qwen--Qwen3-TTS-12Hz-0.6B-Base",
        size_gb: 2.4,
        vram_gb: 2.2,
        speed_hint: "1.7x RT",
        files: &[],
        required_files: &["config.json", "model.safetensors"],
        // The repository's head on 29 Jan 2026 (Hugging Face's LFS hashes, and the small files' as downloaded).
        revision: "5d83992436eae1d760afd27aff78a71d676296fc",
        sha256: &[
            (
                "config.json",
                "2e714c787c8edb98b05432685cddb634add2de4d4e645f653d68251ef72ba011",
            ),
            (
                "generation_config.json",
                "f1b90b4513f3b34c62851049e2492d7b4c5940daf1276f89c82b8ef04127f3aa",
            ),
            (
                "merges.txt",
                "599bab54075088774b1733fde865d5bd747cbcc7a547c5bc12610e874e26f5e3",
            ),
            (
                "model.safetensors",
                "180b3b10eb1c9f1b4db7806d5475bae3071c0243c299d49926bab1da3b6946f6",
            ),
            (
                "preprocessor_config.json",
                "efdde1022ea9d76928bf7a9cd53139138f5ba2e466e837f08f6105ab1af1c119",
            ),
            (
                "speech_tokenizer/config.json",
                "ee65bb901c876664ab8707c487157aa1a6ee57c65969b28fb5ec9dc211e68167",
            ),
            (
                "speech_tokenizer/configuration.json",
                "6bc26d64eb5024b4d1dab5a52371958b429256d6c9d59787f1f5294a54e0cebd",
            ),
            (
                "speech_tokenizer/model.safetensors",
                "836b7b357f5ea43e889936a3709af68dfe3751881acefe4ecf0dbd30ba571258",
            ),
            (
                "speech_tokenizer/preprocessor_config.json",
                "fcb3805e597e786d4067706e602f6688524640f8d3396790e2e09b5942fcbdfb",
            ),
            (
                "tokenizer_config.json",
                "dc3c31c3bdaedd5016382bb3cbe07323026775ad51f5a4fb564505992ae4a670",
            ),
            (
                "vocab.json",
                "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910",
            ),
        ],
    },
    CatalogEntry {
        id: "luxtts",
        name: "LuxTTS Turbo",
        badge: "ULTRA FAST",
        tagline: "The fastest Kafka (~300 ms), and the kindest to WoW on small cards.",
        repo: "YatharthS/LuxTTS",
        backend: "luxtts",
        folder_name: "YatharthS--LuxTTS",
        size_gb: 0.6,
        vram_gb: 0.5,
        speed_hint: "6-9x RT",
        files: &["config.json", "tokens.txt", "model.pt", "vocoder/vocos.bin"],
        required_files: &["config.json", "tokens.txt", "model.pt", "vocoder/vocos.bin"],
        // The repository's head on 23 Jan 2026; the hashes are those Hugging Face lists for its LFS files and
        // those of config.json and tokens.txt as downloaded at that commit (the same in models.py).
        revision: "527f245a276a0eb42ea103a7a512bcfd771eb9b6",
        sha256: &[
            (
                "config.json",
                "6aa1712ffa270a6f01885bdb51b2f466cf758e9489f62146faeb4113fc27dfaf",
            ),
            (
                "tokens.txt",
                "ce98c1afc5f7a20c2484dffdd68a1fff0a4a2cc707328833750c4476c37cdbda",
            ),
            (
                "model.pt",
                "745855037478eb888cfa7a3603c1aa9f663f22a72d94cc1c37787228ff422095",
            ),
            (
                "vocoder/vocos.bin",
                "116b9875a0369d6a0156d752b4548121fe75fdc81d39943e81c46ac9bfa72d11",
            ),
        ],
    },
];

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// The catalog as [`ModelSpec`]s.
pub fn catalog() -> &'static [ModelSpec] {
    static CATALOG: OnceLock<Vec<ModelSpec>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        CATALOG_TABLE
            .iter()
            .map(|e| ModelSpec {
                id: e.id.into(),
                name: e.name.into(),
                badge: e.badge.into(),
                tagline: e.tagline.into(),
                repo: e.repo.into(),
                backend: e.backend.into(),
                folder_name: e.folder_name.into(),
                size_gb: e.size_gb,
                vram_gb: e.vram_gb,
                speed_hint: e.speed_hint.into(),
                files: strings(e.files),
                required_files: strings(e.required_files),
                engine: None,
                revision: e.revision.into(),
                sha256: e.sha256.iter().map(|(f, h)| (f.to_string(), h.to_string())).collect(),
            })
            .collect()
    })
}

fn catalog_by_id(id: &str) -> Option<&'static ModelSpec> {
    catalog().iter().find(|m| m.id == id)
}

/// `CATALOG_BY_REPO.get(repo.lower())`.
pub fn catalog_by_repo(repo: &str) -> Option<&'static ModelSpec> {
    let repo_l = repo.to_lowercase();
    catalog().iter().find(|m| m.repo.to_lowercase() == repo_l)
}

/// The catalog model with this id (trimmed, any case).
pub fn get_spec(model_id: &str) -> Option<ModelSpec> {
    catalog_by_id(&model_id.trim().to_lowercase()).cloned()
}

// ---------------------------------------------------------------------------------------------------------
// Names and paths

/// `<owner>/<repo>` with only `A-Za-z0-9._-` in each part and no `..`: the repository, trimmed.
pub fn validate_hf_repo(repo: &str) -> Result<String, String> {
    let clean = repo.trim();
    let ok_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    let Some((owner, name)) = clean
        .split_once('/')
        .filter(|(o, n)| !o.is_empty() && !n.is_empty() && o.chars().all(ok_char) && n.chars().all(ok_char))
    else {
        return Err(format!("invalid Hugging Face repo '{repo}' (expected <owner>/<repo>)"));
    };
    if owner.contains("..") || name.contains("..") || owner == "." || name == "." {
        return Err(format!("unsafe Hugging Face repo '{repo}'"));
    }
    Ok(clean.to_string())
}

/// `owner--name`, the folder a repository downloads into.
pub fn hf_folder_name(repo: &str) -> Result<String, String> {
    let clean = validate_hf_repo(repo)?;
    let (owner, name) = clean.split_once('/').unwrap_or((&clean, ""));
    Ok(format!("{owner}--{name}"))
}

/// Python's `Path.resolve()` (not strict): absolute, links in the part that exists followed, `..` taken away.
pub(crate) fn resolve_lenient(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|d| d.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut out = PathBuf::new();
    let mut real = true; // whether `out` still exists on disk
    for comp in abs.components() {
        match comp {
            Component::Prefix(_) | Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(name) => {
                out.push(name);
                if real {
                    match fs::canonicalize(&out) {
                        Ok(canon) => out = strip_verbatim(canon),
                        Err(_) => real = false,
                    }
                }
            }
        }
    }
    out
}

/// `\\?\C:\x` as `C:\x` (what Python's `resolve()` gives on Windows); other paths as they are.
fn strip_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\")
            && rest.as_bytes().get(1) == Some(&b':')
        {
            return PathBuf::from(rest);
        }
    }
    path
}

/// The model-details API's path for the spec's commit: "" for the repository's head (`revision_path` in models.py).
fn revision_path(spec: &ModelSpec) -> String {
    if spec.revision == "main" {
        String::new()
    } else {
        format!("/revision/{}", spec.revision)
    }
}

/// Lowercase hex of a digest.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// The SHA-256 of a file on disk (lowercase hex), read 1 MB at a time (`file_sha256` in models.py).
fn file_sha256(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut digest = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    loop {
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        digest.update(&buf[..n]);
    }
    Ok(hex(&digest.finalize()))
}

/// `dest_dir / rfilename` for a file named by Hugging Face, refused when it is absolute, names a drive, or
/// leaves `dest_dir`.
pub fn safe_dest_path(dest_dir: &Path, rfilename: &str) -> Result<PathBuf, String> {
    let unsafe_path = || format!("unsafe file path '{rfilename}'");
    let replaced = rfilename.replace('\\', "/");
    let rel = replaced.trim_matches('/');
    if rel.is_empty() || rfilename.starts_with(['/', '\\']) || rel.chars().nth(1) == Some(':') || rel.contains('\0') {
        return Err(unsafe_path());
    }
    let base = resolve_lenient(dest_dir);
    let target = resolve_lenient(&base.join(rel));
    if !target.starts_with(&base) {
        return Err(format!("path traversal rejected: '{rfilename}'"));
    }
    if target == base {
        return Err(unsafe_path());
    }
    Ok(target)
}

/// A file with something in it.
fn non_empty_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0)
}

/// `folder` holds every one of `spec`'s required files, none empty.
pub fn is_complete(folder: &Path, spec: &ModelSpec) -> bool {
    folder.is_dir() && spec.required_files.iter().all(|rel| non_empty_file(&folder.join(rel)))
}

/// Everything under `dir`, depth first: (path, file name, is a folder). Links to folders are not followed.
fn walk(dir: &Path, out: &mut Vec<(PathBuf, String, bool)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        let is_link_to_dir = entry.file_type().is_ok_and(|t| t.is_symlink()) && path.is_dir();
        out.push((path.clone(), name, is_dir || is_link_to_dir));
        if is_dir {
            walk(&path, out);
        }
    }
}

fn read_json_file(path: &Path) -> Option<Json> {
    let text = fs::read_to_string(path).ok()?;
    Json::parse(&text).ok()
}

/// `folder` holds a complete Hugging Face model: a `config.json`, no in-flight marker or `.part` file, every
/// file `.kafka_complete.json` lists and every shard an `*.index.json` names, and some weights.
pub fn is_hf_complete(folder: &Path) -> bool {
    if !folder.is_dir() || folder.join(".kafka_downloading").exists() {
        return false;
    }
    if !non_empty_file(&folder.join("config.json")) {
        return false;
    }
    let mut entries = Vec::new();
    walk(folder, &mut entries);
    if entries.iter().any(|(_, name, _)| name.ends_with(".part")) {
        return false;
    }

    let complete_marker = folder.join(".kafka_complete.json");
    if complete_marker.is_file() {
        let Some(meta) = read_json_file(&complete_marker) else {
            return false;
        };
        if let Some(Json::Array(files)) = meta.get("files")
            && !files.is_empty()
        {
            for rel in files {
                match safe_dest_path(folder, &rel.py_str()) {
                    Ok(p) if non_empty_file(&p) => {}
                    _ => return false,
                }
            }
        }
    }

    let Ok(top) = fs::read_dir(folder) else {
        return false;
    };
    for entry in top.flatten() {
        if !entry.file_name().to_string_lossy().ends_with(".index.json") {
            continue;
        }
        let Some(index) = read_json_file(&entry.path()) else {
            return false;
        };
        if let Some(Json::Object(weight_map)) = index.get("weight_map")
            && !weight_map.is_empty()
        {
            let shards: HashSet<String> = weight_map.iter().map(|(_, v)| v.py_str()).collect();
            for shard in shards {
                match safe_dest_path(folder, &shard) {
                    Ok(p) if non_empty_file(&p) => {}
                    _ => return false,
                }
            }
        }
    }

    entries.iter().any(|(path, name, is_dir)| {
        !is_dir && !name.ends_with(".part") && has_weight_extension(name) && non_empty_file(path)
    })
}

fn has_weight_extension(name: &str) -> bool {
    let lower = name.to_lowercase();
    WEIGHT_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
}

/// A folder's `config.json` when it is a JSON object (bad UTF-8 replaced).
pub fn read_config_json(folder: &Path) -> Option<Json> {
    let cfg = folder.join("config.json");
    if !cfg.is_file() {
        return None;
    }
    let bytes = fs::read(cfg).ok()?;
    match Json::parse(&String::from_utf8_lossy(&bytes)) {
        Ok(obj @ Json::Object(_)) => Some(obj),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------------------
// Python's loose reading of JSON

/// `str(v or "")`.
fn py_str_or_empty(v: Option<&Json>) -> String {
    v.filter(|v| v.truthy()).map(Json::py_str).unwrap_or_default()
}

/// `int(v or 0)`, 0 where Python raises.
fn py_int_or_zero(v: Option<&Json>) -> i64 {
    v.filter(|v| v.truthy()).and_then(Json::py_int).unwrap_or(0)
}

/// `[str(t) for t in (v or ())]`.
fn py_str_list(v: Option<&Json>) -> Vec<String> {
    match v {
        Some(Json::Array(items)) => items.iter().map(Json::py_str).collect(),
        Some(Json::Str(s)) => s.chars().map(String::from).collect(),
        Some(Json::Object(pairs)) => pairs.iter().map(|(k, _)| k.clone()).collect(),
        _ => Vec::new(),
    }
}

/// The dicts in `meta["siblings"]` (`for s in (meta.get("siblings") or ()) if isinstance(s, dict)`).
fn sibling_dicts(meta: &Json) -> impl Iterator<Item = &Json> {
    meta.get("siblings")
        .and_then(Json::as_array)
        .unwrap_or(&[])
        .iter()
        .filter(|s| matches!(s, Json::Object(_)))
}

/// `repr(s)` for a string.
fn py_repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || (0x7f..=0x9f).contains(&(c as u32)) => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

// ---------------------------------------------------------------------------------------------------------
// Runtime support and the fit on this PC

/// `(runtime_support, runtime_label)` for a Hugging Face TTS model: "native_luxtts", "native_qwen" or
/// "external_only", from its config (when there is one), its tags and its name.
pub fn classify_runtime_support(repo: &str, tags: &[String], config_data: Option<&Json>) -> (String, String) {
    const HOT_SWAP: &str = "1-Click Hot-Swap Supported";
    let repo_l = repo.to_lowercase();
    if repo_l == "yatharths/luxtts" {
        return ("native_luxtts".into(), HOT_SWAP.into());
    }

    if let Some(cfg) = config_data {
        let tts_type = py_str_or_empty(cfg.get("tts_model_type")).trim().to_lowercase();
        let model_type = py_str_or_empty(cfg.get("model_type")).trim().to_lowercase();
        if tts_type == "base" && (model_type.contains("qwen") || repo_l.contains("qwen") || model_type.is_empty()) {
            return ("native_qwen".into(), HOT_SWAP.into());
        }
        if !tts_type.is_empty() {
            return (
                "external_only".into(),
                format!("Downloadable (Qwen '{tts_type}', no zero-shot cloning)"),
            );
        }
    }

    let tags_l: HashSet<String> = tags.iter().map(|t| t.trim().to_lowercase()).collect();
    let is_qwen_tag = tags_l.contains("qwen3_tts")
        || tags_l.contains("qwen3-tts")
        || repo_l.contains("qwen3-tts")
        || repo_l.contains("qwen3_tts");
    if is_qwen_tag {
        const PRESETS: &[&str] = &[
            "customvoice",
            "custom_voice",
            "custom-voice",
            "voicedesign",
            "voice_design",
            "voice-design",
            "tokenizer",
        ];
        if PRESETS.iter().any(|tok| repo_l.contains(tok)) {
            return (
                "external_only".into(),
                "Downloadable (preset/tokenizer Qwen, no cloning)".into(),
            );
        }
        return ("native_qwen".into(), HOT_SWAP.into());
    }

    (
        "external_only".into(),
        "Downloadable (external/unsupported runtime)".into(),
    )
}

/// The weights' size in GB from a model's details: the weight files' sizes, else 2 bytes a parameter from
/// `safetensors.total`, else `None`.
pub fn estimate_weights_gb(meta: &Json) -> Option<f64> {
    let mut weight_bytes: i128 = 0;
    for sib in sibling_dicts(meta) {
        let rname = py_str_or_empty(sib.get("rfilename")).to_lowercase();
        if !WEIGHT_EXTENSIONS.iter().any(|ext| rname.ends_with(ext)) {
            continue;
        }
        let sz = py_int_or_zero(sib.get("size"));
        if sz > 0 {
            weight_bytes += i128::from(sz);
        }
    }
    if weight_bytes > 0 {
        return Some(py_round(weight_bytes as f64 / GIB, 2).max(0.01));
    }

    if let Some(st @ Json::Object(_)) = meta.get("safetensors") {
        let total_params = py_int_or_zero(st.get("total"));
        if total_params > 0 {
            return Some(py_round((i128::from(total_params) * 2) as f64 / GIB, 2).max(0.01));
        }
    }
    None
}

/// `(lightweight, zero_vram_candidate)` for small or CPU-friendly ONNX, Piper, Kokoro and similar models.
pub fn is_lightweight_model(repo: &str, tags: &[String], meta: &Json, weights_gb: Option<f64>) -> (bool, bool) {
    let repo_l = repo.to_lowercase();
    let tags_l: HashSet<String> = tags.iter().map(|t| t.trim().to_lowercase()).collect();
    let sib_names: Vec<String> = sibling_dicts(meta)
        .map(|s| py_str_or_empty(s.get("rfilename")).to_lowercase())
        .collect();
    let cpu_family = tags_l.contains("onnx")
        || repo_l.contains("onnx")
        || sib_names.iter().any(|n| n.ends_with(".onnx"))
        || ["piper", "kokoro", "vits", "sherpa"]
            .iter()
            .any(|tok| repo_l.contains(tok) || tags_l.contains(*tok));
    let small_weights = weights_gb.is_some_and(|w| w <= 0.35);
    let lightweight = small_weights || (cpu_family && weights_gb.is_none_or(|w| w <= 0.60));
    let zero_vram = lightweight && (cpu_family || small_weights);
    (lightweight, zero_vram)
}

fn compat_json(
    weights_gb: Option<f64>,
    est_vram_gb: Option<f64>,
    level: &str,
    label: &str,
    reason: String,
    lightweight: bool,
    zero_vram: bool,
) -> Json {
    Json::obj()
        .with("weights_gb", weights_gb)
        .with("est_vram_gb", est_vram_gb)
        .with("compat_level", level)
        .with("compat_label", label)
        .with("compat_reason", reason)
        .with("lightweight", lightweight)
        .with("zero_vram", zero_vram)
}

/// How a Hugging Face model fits this PC (`hardware` as `detect_hardware` gives it): `weights_gb`,
/// `est_vram_gb`, `compat_level` (fits, tight, cpu_only, too_large, unknown), `compat_label`,
/// `compat_reason`, `lightweight`, `zero_vram`.
pub fn evaluate_hf_compat(meta: &Json, hardware: &Json) -> Json {
    let repo = py_str_or_empty(meta.get("id").filter(|v| v.truthy()).or(meta.get("modelId")))
        .trim()
        .to_string();
    let tags = py_str_list(meta.get("tags"));
    let gated = meta.get("gated").is_some_and(Json::truthy);
    let weights_gb = estimate_weights_gb(meta);
    let est_vram_gb = weights_gb.map(|w| py_round(w * 1.25 + 0.4, 2).max(0.4));
    let est_ram_gb = weights_gb.map(|w| py_round(w * 1.5 + 0.5, 2).max(0.8));
    let (lightweight, zero_vram) = is_lightweight_model(&repo, &tags, meta, weights_gb);

    if gated {
        return compat_json(
            weights_gb,
            est_vram_gb,
            "too_large",
            "GATED",
            "Requires Hugging Face access approval / token".into(),
            lightweight,
            zero_vram,
        );
    }

    let (Some(weights_gb), Some(est_vram_gb), Some(est_ram_gb)) = (weights_gb, est_vram_gb, est_ram_gb) else {
        let reason = if zero_vram {
            "Hugging Face metadata omitted model weight sizes (lightweight/ONNX candidate)"
        } else {
            "Hugging Face metadata omitted model weight sizes"
        };
        return compat_json(
            None,
            None,
            "unknown",
            "SIZE UNKNOWN",
            reason.into(),
            lightweight,
            zero_vram,
        );
    };

    let empty = Json::obj();
    let section = |key: &str| match hardware.get(key) {
        Some(v @ Json::Object(_)) => v,
        _ => &empty,
    };
    let gpu = section("gpu");
    let ram = section("ram");
    let num = |obj: &Json, key: &str| {
        obj.get(key)
            .filter(|v| v.truthy())
            .and_then(Json::py_float)
            .unwrap_or(0.0)
    };
    let cuda_available = gpu.get("cuda_available").is_some_and(Json::truthy);
    let vram_total = num(gpu, "vram_total_gb");
    let vram_free = num(gpu, "vram_free_gb");
    let ram_avail = num(ram, "available_gb");
    let fits_vram = cuda_available && vram_total > 0.0 && est_vram_gb <= vram_free.max(vram_total * 0.72);

    if zero_vram && est_ram_gb <= ram_avail && (!cuda_available || weights_gb <= 0.35) {
        if fits_vram {
            return compat_json(
                Some(weights_gb),
                Some(est_vram_gb),
                "fits",
                "FITS (0-VRAM)",
                format!(
                    "Lightweight / 0-VRAM CPU-friendly (~{weights_gb:.2} GB weights; ideal alongside WoW — \
                     GPU neural TTS uses ~2+ GB VRAM for CUDA context + weights + KV cache)"
                ),
                true,
                true,
            );
        }
        return compat_json(
            Some(weights_gb),
            Some(est_vram_gb),
            "cpu_only",
            "0-VRAM CPU",
            format!(
                "0-VRAM CPU-friendly (~{weights_gb:.2} GB weights, ~{est_ram_gb:.1} GB RAM; \
                 no CUDA needed, ideal alongside WoW)"
            ),
            true,
            true,
        );
    }

    let (level, label, reason) = if fits_vram {
        (
            "fits",
            "FITS VRAM",
            format!(
                "~{est_vram_gb:.1} GB VRAM ({weights_gb:.2} GB weights + CUDA context/KV cache) \
                 fits {vram_total:.1} GB GPU with WoW headroom"
            ),
        )
    } else if cuda_available && vram_total > 0.0 && est_vram_gb <= vram_total * 0.95 {
        (
            "tight",
            "TIGHT WITH WOW",
            format!(
                "~{est_vram_gb:.1} GB VRAM ({weights_gb:.2} GB weights + CUDA context/KV cache) \
                 fits {vram_total:.1} GB GPU (tight alongside WoW)"
            ),
        )
    } else if est_ram_gb <= ram_avail {
        let reason = if !cuda_available {
            format!("No CUDA GPU detected; ~{est_ram_gb:.1} GB fits {ram_avail:.1} GB free RAM (CPU only)")
        } else {
            format!(
                "~{est_vram_gb:.1} GB VRAM (weights + CUDA context/KV cache) exceeds {vram_total:.1} GB VRAM; \
                 fits {ram_avail:.1} GB free RAM"
            )
        };
        ("cpu_only", "CPU / SLOW", reason)
    } else {
        (
            "too_large",
            "INSUFFICIENT RAM/VRAM",
            format!("Needs ~{est_vram_gb:.1} GB VRAM / ~{est_ram_gb:.1} GB RAM (exceeds available memory)"),
        )
    };
    compat_json(
        Some(weights_gb),
        Some(est_vram_gb),
        level,
        label,
        reason,
        lightweight,
        zero_vram,
    )
}

// ---------------------------------------------------------------------------------------------------------
// Search

/// `urllib.parse.quote(s, safe=safe)` (UTF-8, upper-case hex).
fn quote(s: &str, safe: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) || safe.as_bytes().contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// `urllib.parse.quote_plus(s)`: a space is `+`.
fn quote_plus(s: &str) -> String {
    s.split(' ').map(|part| quote(part, "")).collect::<Vec<_>>().join("+")
}

/// `urllib.parse.urlencode(params)`.
fn urlencode(params: &[(&str, String)]) -> String {
    params
        .iter()
        .map(|(k, v)| format!("{}={}", quote_plus(k), quote_plus(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// `GET` a Hugging Face API URL and read its JSON, as `json.loads(urlopen(url).read())` does.
fn get_json(url: &str) -> Result<Json, HfError> {
    let mut resp = hf_http::get(url, API_TIMEOUT).map_err(HfError::from_http)?;
    if !resp.is_success() {
        return Err(HfError::status(&resp));
    }
    let text = resp.text()?;
    Json::parse(&text).map_err(HfError::Invalid)
}

/// Searches Hugging Face's text-to-speech models (most downloaded first, `limit` clamped to 1..=50, 0 meaning
/// 15) and scores each against `hardware`. Each result: repo, author, name, downloads, likes, tags, gated,
/// the [`evaluate_hf_compat`] fields, runtime_support, runtime_label, installed, active, downloading,
/// download_pct, local_id. The error's `Display` is `str(exc)` for `f"Hugging Face search failed: {exc}"`.
pub fn search_hf_models(
    query: &str,
    hardware: &Json,
    limit: i64,
    installed_repos: &BTreeSet<String>,
    active_repo: Option<&str>,
    downloading_repo: Option<&str>,
    download_pct: i64,
) -> Result<Vec<Json>, HfError> {
    let lim = if limit == 0 { 15 } else { limit }.clamp(1, 50);
    let mut params: Vec<(&str, String)> = vec![
        ("pipeline_tag", "text-to-speech".into()),
        ("sort", "downloads".into()),
        ("direction", "-1".into()),
        ("limit", lim.to_string()),
    ];
    let clean_q = query.trim();
    if !clean_q.is_empty() {
        params.push(("search", clean_q.into()));
    }
    params.push(("full", "true".into()));
    let url = format!("{}/api/models?{}", hooks::hf_base(), urlencode(&params));
    let Json::Array(payload) = get_json(&url)? else {
        return Ok(Vec::new());
    };

    let installed_l: HashSet<String> = installed_repos.iter().map(|r| r.to_lowercase()).collect();
    let active_l = active_repo.unwrap_or("").to_lowercase();
    let downloading_l = downloading_repo.unwrap_or("").to_lowercase();

    let mut results = Vec::new();
    for item in &payload {
        if !matches!(item, Json::Object(_)) {
            continue;
        }
        let repo = py_str_or_empty(item.get("id").filter(|v| v.truthy()).or(item.get("modelId")))
            .trim()
            .to_string();
        let Some((owner, name)) = repo.split_once('/') else {
            continue;
        };
        let author = item
            .get("author")
            .filter(|v| v.truthy())
            .map_or_else(|| owner.to_string(), Json::py_str)
            .trim()
            .to_string();
        let name = name.trim().to_string();
        let tags = py_str_list(item.get("tags"));
        let compat = evaluate_hf_compat(item, hardware);
        let (rt_support, rt_label) = classify_runtime_support(&repo, &tags, None);
        let repo_l = repo.to_lowercase();
        let local_id = catalog_by_repo(&repo).map_or_else(|| format!("hf:{repo}"), |c| c.id.clone());
        let is_dl = !downloading_l.is_empty() && repo_l == downloading_l;
        let is_inst = installed_l.contains(&repo_l);
        let field = |key: &str| compat.get(key).cloned().unwrap_or(Json::Null);
        results.push(
            Json::obj()
                .with("repo", repo.as_str())
                .with("author", author)
                .with("name", name)
                .with("downloads", py_int_or_zero(item.get("downloads")))
                .with("likes", py_int_or_zero(item.get("likes")))
                .with("tags", tags)
                .with("gated", item.get("gated").is_some_and(Json::truthy))
                .with("weights_gb", field("weights_gb"))
                .with("est_vram_gb", field("est_vram_gb"))
                .with("compat_level", field("compat_level"))
                .with("compat_label", field("compat_label"))
                .with("compat_reason", field("compat_reason"))
                .with("lightweight", field("lightweight"))
                .with("zero_vram", field("zero_vram"))
                .with("runtime_support", rt_support)
                .with("runtime_label", rt_label)
                .with("installed", is_inst)
                .with("active", !active_l.is_empty() && repo_l == active_l)
                .with("downloading", is_dl)
                .with(
                    "download_pct",
                    if is_dl {
                        download_pct
                    } else if is_inst {
                        100
                    } else {
                        0
                    },
                )
                .with("local_id", local_id),
        );
    }
    Ok(results)
}

// ---------------------------------------------------------------------------------------------------------
// The manager

/// What runs when a download finishes (the supervisor switches to the model).
pub type OnReady = Box<dyn FnOnce(ModelSpec) + Send>;

/// The files to fetch and the sizes Hugging Face gives (in its order).
#[derive(Debug, Clone, Default)]
struct Plan {
    wanted: Vec<String>,
    sizes: HashMap<String, i64>,
}

impl Plan {
    fn size(&self, name: &str) -> i64 {
        self.sizes.get(name).copied().unwrap_or(0)
    }
}

#[derive(Debug, Default)]
struct State {
    active_id: String,
    downloading_id: Option<String>,
    downloading_repo: Option<String>,
    pct: i64,
    status: String,
    error: String,
    /// The model it is about: only that one's row in `/models` has it.
    error_id: String,
    /// [`NEEDS_HF_LOGIN`], or "" for any other error.
    error_kind: String,
}

impl State {
    fn clear_download(&mut self) {
        self.downloading_id = None;
        self.downloading_repo = None;
        self.pct = 0;
        self.status.clear();
    }
}

#[derive(Debug, Default)]
struct Shared {
    state: Mutex<State>,
    cancel: AtomicBool,
}

/// Tracks installed models, keeps the active choice, and downloads models from Hugging Face. Cheap to clone
/// (the clones share one state); `Send + Sync`. The lock is never held across file or network I/O.
#[derive(Debug, Clone)]
pub struct ModelManager {
    state_dir: PathBuf,
    models_dir: PathBuf,
    state_file: PathBuf,
    bundled_checkpoint: Option<PathBuf>,
    bundled_models_dir: Option<PathBuf>,
    /// `<server>/engines` (the engines added by hand) and the log their warnings go to
    /// ([`ModelManager::with_engines`]).
    engines: Option<EngineSource>,
    /// The voices this exe speaks itself ([`ModelManager::with_voices`]).
    voices: OwnVoices,
    /// Present only for a kit without Python. Its catalog consists of this voice and the player's own.
    public_voice: Option<Arc<ModelSpec>>,
    shared: Arc<Shared>,
}

/// Where the engines added by hand are (`<server>/engines`), and the log a skipped one is reported to.
#[derive(Clone)]
struct EngineSource {
    dir: PathBuf,
    log: Arc<super::log::Log>,
}

impl fmt::Debug for EngineSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineSource")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

/// `size` of the file at `path` when it is a file.
fn file_size(path: &Path) -> Option<u64> {
    fs::metadata(path).ok().filter(|m| m.is_file()).map(|m| m.len())
}

/// `path.unlink(missing_ok=True)`.
fn remove_if_there(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// Removes every `*.part` file under `dst`.
fn cleanup_part_files(dst: &Path) {
    let mut entries = Vec::new();
    walk(dst, &mut entries);
    for (path, name, is_dir) in entries {
        if !is_dir && name.ends_with(".part") {
            let _ = fs::remove_file(path);
        }
    }
}

/// Refuses a download of `needed_bytes` (plus [`DISK_HEADROOM_BYTES`]) that the disk holding `dst` has no
/// room for.
fn check_disk_space(dst: &Path, needed_bytes: i128) -> Result<(), HfError> {
    let probe = existing_ancestor(dst);
    let free = disk_free_bytes(&probe)?;
    let required = needed_bytes.max(0) + i128::from(DISK_HEADROOM_BYTES);
    if i128::from(free) < required {
        let need_gb = required as f64 / GIB;
        let free_gb = free as f64 / GIB;
        return Err(HfError::Invalid(format!(
            "insufficient disk space: need ~{need_gb:.2} GB (including 512 MB buffer), have {free_gb:.2} GB free"
        )));
    }
    Ok(())
}

/// `_folder_complete`: a downloaded Hugging Face model by [`is_hf_complete`] (LuxTTS by its own files), a
/// catalog model by its required files.
fn folder_complete(folder: &Path, spec: &ModelSpec) -> bool {
    if spec.id.starts_with("hf:") {
        if spec.backend == "luxtts"
            && let Some(lux) = catalog_by_id("luxtts")
        {
            return is_complete(folder, lux);
        }
        return is_hf_complete(folder);
    }
    is_complete(folder, spec)
}

/// The bytes still to fetch: files not already there at their full size.
fn remaining_bytes(dst: &Path, plan: &Plan) -> Result<i128, HfError> {
    let mut remaining: i128 = 0;
    for rel in &plan.wanted {
        let target = safe_dest_path(dst, rel).map_err(HfError::Invalid)?;
        let want = plan.size(rel);
        if want > 0 && file_size(&target) == Some(want as u64) {
            continue;
        }
        remaining += i128::from(want);
    }
    Ok(remaining)
}

fn pct_of(done: i128, total: i128) -> i64 {
    (done * 100 / total.max(1)).clamp(2, 98) as i64
}

impl ModelManager {
    /// The manager for `state_dir` (`%LOCALAPPDATA%\KafkaTTS`): models in `<state_dir>/models`, the active
    /// model in `<state_dir>/active-model.json`. `bundled_checkpoint` is the kit's Qwen 1.7B folder;
    /// `bundled_models_dir` the kit's models folder (by default the checkpoint's parent).
    pub fn new(state_dir: &Path, bundled_checkpoint: Option<&Path>, bundled_models_dir: Option<&Path>) -> Self {
        let bundled_checkpoint = bundled_checkpoint.map(Path::to_path_buf);
        let bundled_models_dir = bundled_models_dir.map(Path::to_path_buf).or_else(|| {
            bundled_checkpoint
                .as_ref()
                .filter(|c| c.is_dir())
                .and_then(|c| c.parent())
                .map(Path::to_path_buf)
        });
        Self::open(
            state_dir,
            bundled_checkpoint,
            bundled_models_dir,
            None,
            OwnVoices::none(),
        )
    }

    /// A kit without Python. The installation determines the mode, even if the public voice needs repair.
    pub fn native(state_dir: &Path, public_folder: &Path, own: OwnVoices) -> Self {
        Self::open(
            state_dir,
            None,
            None,
            Some(super::voices::public_voice(public_folder)),
            own.without_stub(),
        )
    }

    pub fn is_native(&self) -> bool {
        self.public_voice.is_some()
    }

    fn open(
        state_dir: &Path,
        bundled_checkpoint: Option<PathBuf>,
        bundled_models_dir: Option<PathBuf>,
        public_voice: Option<ModelSpec>,
        voices: OwnVoices,
    ) -> Self {
        let mm = ModelManager {
            state_dir: state_dir.to_path_buf(),
            models_dir: state_dir.join("models"),
            state_file: state_dir.join("active-model.json"),
            bundled_checkpoint,
            bundled_models_dir,
            engines: None,
            voices,
            public_voice: public_voice.map(Arc::new),
            shared: Arc::default(),
        };
        let active = mm.load_active_id();
        mm.lock().active_id = active;
        mm
    }

    /// Lists the enabled engines in `dir` (`<server>/engines`) after the catalog, as `models.py` does with
    /// `server/engines`; the active model is read again, since it may be one of them.
    pub fn with_engines(mut self, dir: &Path, log: Arc<super::log::Log>) -> Self {
        if self.is_native() {
            return self;
        }
        self.engines = Some(EngineSource {
            dir: dir.to_path_buf(),
            log,
        });
        let active = self.load_active_id();
        self.lock().active_id = active;
        self
    }

    /// Lists the voices this exe speaks itself after everything else, looked up on every call. The active model is
    /// read again, since it may be one of them.
    pub fn with_voices(mut self, voices: OwnVoices) -> Self {
        self.voices = if self.is_native() {
            voices.without_stub()
        } else {
            voices
        };
        let active = self.load_active_id();
        self.lock().active_id = active;
        self
    }

    /// The enabled engines as models (`engine_specs` in models.py), read again on every call.
    pub fn engine_specs(&self) -> Vec<ModelSpec> {
        let Some(src) = &self.engines else {
            return Vec::new();
        };
        super::engines::enabled_engines(&src.dir, &mut |why| src.log.warning(&why))
            .into_iter()
            .map(|e| {
                let folder = e
                    .folder
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                ModelSpec {
                    backend: e.id.clone(),
                    id: e.id,
                    name: e.name,
                    badge: e.badge,
                    tagline: e.tagline,
                    repo: format!("engines/{folder}"),
                    folder_name: format!("engines--{folder}"),
                    size_gb: e.size_gb,
                    vram_gb: e.vram_gb,
                    speed_hint: e.speed_hint,
                    files: Vec::new(),
                    required_files: e.required_files,
                    engine: Some(e.weights),
                    revision: "main".into(),
                    sha256: Vec::new(),
                }
            })
            .collect()
    }

    fn catalog(&self) -> &[ModelSpec] {
        match self.public_voice.as_deref() {
            Some(voice) => std::slice::from_ref(voice),
            None => catalog(),
        }
    }

    /// `catalog()` in models.py: the curated models, then the enabled engines; and then, in this server alone, the
    /// voices this exe speaks itself.
    pub fn listed(&self) -> Vec<ModelSpec> {
        self.catalog().iter().cloned().chain(self.added_specs()).collect()
    }

    /// `get_spec` in models.py: a catalog model or an enabled engine, by id (trimmed, any case).
    fn listed_spec(&self, model_id: &str) -> Option<ModelSpec> {
        let raw = model_id.trim().to_lowercase();
        self.catalog()
            .iter()
            .find(|spec| spec.id == raw)
            .cloned()
            .or_else(|| self.added_specs().into_iter().find(|m| m.id == raw))
    }

    /// What is not in the catalog.
    fn added_specs(&self) -> Vec<ModelSpec> {
        let mut added = self.engine_specs();
        added.extend(self.voices.specs());
        added
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn cancelled(&self) -> bool {
        self.shared.cancel.load(Ordering::SeqCst)
    }

    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    pub fn models_dir(&self) -> &Path {
        &self.models_dir
    }

    pub fn state_file(&self) -> &Path {
        &self.state_file
    }

    pub fn bundled_checkpoint(&self) -> Option<&Path> {
        self.bundled_checkpoint.as_deref()
    }

    pub fn bundled_models_dir(&self) -> Option<&Path> {
        self.bundled_models_dir.as_deref()
    }

    /// The active model's id (`qwen-1.7b`, `luxtts`, `hf:<owner>/<repo>` ...).
    pub fn active_id(&self) -> String {
        self.lock().active_id.clone()
    }

    /// The spec of a Hugging Face model outside the catalog (`hf:<repo>`).
    pub fn build_hf_spec(&self, repo: &str) -> Result<ModelSpec, String> {
        if self.is_native() {
            return Err(NO_DOWNLOADS.into());
        }
        let clean = validate_hf_repo(repo)?;
        let (owner, name) = clean.split_once('/').unwrap_or((&clean, ""));
        let lux = (clean.to_lowercase() == "yatharths/luxtts")
            .then(|| catalog_by_id("luxtts"))
            .flatten();
        Ok(ModelSpec {
            id: format!("hf:{clean}"),
            name: name.to_string(),
            badge: "HF MODEL".into(),
            tagline: format!("Hugging Face model ({clean})."),
            repo: clean.clone(),
            backend: if lux.is_some() { "luxtts" } else { "qwen" }.into(),
            folder_name: format!("{owner}--{name}"),
            size_gb: 0.0,
            vram_gb: 0.0,
            speed_hint: "HF".into(),
            files: lux.map(|l| l.files.clone()).unwrap_or_default(),
            required_files: lux.map_or_else(|| vec!["config.json".into()], |l| l.required_files.clone()),
            engine: None,
            revision: lux.map_or_else(|| "main".into(), |l| l.revision.clone()),
            sha256: lux.map(|l| l.sha256.clone()).unwrap_or_default(),
        })
    }

    /// A catalog id, or `hf:<owner>/<repo>` (a catalog repository resolves to its catalog spec).
    pub fn resolve_spec_by_id(&self, model_id: &str) -> Option<ModelSpec> {
        let raw = model_id.trim();
        let listed = self.listed_spec(raw);
        if self.is_native() || listed.is_some() {
            return listed;
        }
        let prefix = raw.get(..3)?;
        if !prefix.eq_ignore_ascii_case("hf:") {
            return None;
        }
        let repo = raw[3..].trim();
        validate_hf_repo(repo).ok()?;
        if let Some(cat) = catalog_by_repo(repo) {
            return Some(cat.clone());
        }
        self.build_hf_spec(repo).ok()
    }

    fn native_choice(&self, id: &str) -> Option<String> {
        self.listed_spec(id)
            .filter(|voice| self.voices.is_whole(voice))
            .map(|voice| voice.id)
    }

    fn load_active_id(&self) -> String {
        let saved = read_json_file(&self.state_file);
        if self.is_native() {
            let id = saved.as_ref().and_then(|v| v.get("model_id")).and_then(Json::as_str);
            let chosen = id
                .and_then(|id| self.native_choice(id))
                .unwrap_or_else(|| SOVITS.into());
            if id != Some(&chosen) && self.state_file.is_file() {
                self.write_active_id(&chosen);
            }
            return chosen;
        }
        if let Some(data) = saved
            && matches!(data, Json::Object(_))
        {
            let raw_mid = py_str_or_empty(data.get("model_id")).trim().to_string();
            if let Some(spec) = self.listed_spec(&raw_mid)
                && self.resolve_path(&spec).is_some()
            {
                return spec.id;
            }
            if raw_mid.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("hf:"))
                && let Some(hf_spec) = self.resolve_spec_by_id(&raw_mid)
                && self.resolve_path(&hf_spec).is_some()
            {
                return hf_spec.id;
            }
        }
        "qwen-1.7b".into()
    }

    /// Makes `model_id` the active model and saves it (`{"model_id": ...}`, indented, through a `.tmp` file).
    pub fn save_active_id(&self, model_id: &str) {
        let id = if self.is_native() {
            let Some(id) = self.native_choice(model_id) else {
                return;
            };
            id
        } else {
            model_id.to_owned()
        };
        self.lock().active_id = id.clone();
        self.write_active_id(&id);
    }

    fn write_active_id(&self, model_id: &str) {
        let write = || -> io::Result<()> {
            fs::create_dir_all(&self.state_dir)?;
            let tmp = self.state_file.with_extension("tmp");
            let text = Json::obj().with("model_id", model_id).dumps_indented();
            // An interrupted save may have left a file or a link here. Replace the directory entry
            // before writing, so startup migration never truncates the file a link points at.
            if let Err(e) = fs::remove_file(&tmp)
                && e.kind() != io::ErrorKind::NotFound
            {
                return Err(e);
            }
            fs::File::create_new(&tmp)?.write_all(text.as_bytes())?;
            fs::rename(&tmp, &self.state_file)
        };
        let _ = write();
    }

    /// Where `spec` downloads to: `<models_dir>/<folder_name>`.
    pub fn user_folder(&self, spec: &ModelSpec) -> PathBuf {
        self.models_dir.join(&spec.folder_name)
    }

    /// The folder `spec` is completely installed in (the bundled checkpoint, the kit's models folder, then the
    /// user's), or `None`.
    pub fn resolve_path(&self, spec: &ModelSpec) -> Option<PathBuf> {
        // A spec might have come from an earlier catalog or another kit.
        if self.is_native() && self.listed_spec(&spec.id).as_ref() != Some(spec) {
            return None;
        }
        if let Some(weights) = &spec.engine {
            let installed = weights.is_dir() && spec.required_files.iter().all(|f| weights.join(f).is_file());
            return installed.then(|| weights.clone());
        }
        if spec.id == "qwen-1.7b"
            && let Some(ckpt) = &self.bundled_checkpoint
            && folder_complete(ckpt, spec)
        {
            return Some(ckpt.clone());
        }
        if let Some(dir) = &self.bundled_models_dir {
            let cand = dir.join(&spec.folder_name);
            if folder_complete(&cand, spec) {
                return Some(cand);
            }
        }
        let user_dir = self.user_folder(spec);
        folder_complete(&user_dir, spec).then_some(user_dir)
    }

    /// Whether `spec` is installed and can run with Kafka's voice clip: `(true, "")`, or `(false, reason)`.
    pub fn check_activatable(&self, spec: &ModelSpec) -> (bool, String) {
        let Some(local) = self.resolve_path(spec) else {
            return (false, format!("model {} is not installed yet", spec.id));
        };
        if spec.backend == SOVITS && !self.voices.is_whole(spec) {
            return (false, spec.voice_error().trim_end_matches('.').into());
        }
        if spec.backend == "luxtts" || spec.engine.is_some() {
            return (true, String::new());
        }
        let Some(cfg) = read_config_json(&local) else {
            return (false, format!("model {} is missing a valid config.json", spec.name));
        };
        let tts_type = py_str_or_empty(cfg.get("tts_model_type")).trim().to_lowercase();
        if !tts_type.is_empty() && tts_type != "base" {
            return (
                false,
                format!(
                    "model {} has tts_model_type={}; only Qwen3-TTS 'base' models support Kafka voice cloning \
                     (--ref-audio)",
                    spec.repo,
                    py_repr_str(&tts_type)
                ),
            );
        }
        let (rt_support, rt_label) = classify_runtime_support(&spec.repo, &[], Some(&cfg));
        if rt_support == "external_only" {
            return (
                false,
                format!("model {} is {rt_label} and cannot hot-swap into QwenBackend", spec.repo),
            );
        }
        (true, String::new())
    }

    /// Not the active model, and downloaded into the user's folder.
    pub fn is_user_deletable(&self, spec: &ModelSpec) -> bool {
        !self.is_native() && spec.id != self.active_id() && self.user_folder(spec).is_dir()
    }

    /// The active model's spec (the catalog's first when the id no longer resolves). A voice of the player's own that
    /// is being made again has no config for some minutes: it stays the active one, and speaks on if it is loaded.
    pub fn active_spec(&self) -> ModelSpec {
        let id = self.active_id();
        self.resolve_spec_by_id(&id).unwrap_or_else(|| {
            if id.starts_with(SOVITS) {
                ModelSpec {
                    engine: None,
                    ..ModelSpec::own_voice(Path::new(""), &id)
                }
            } else {
                self.catalog()[0].clone()
            }
        })
    }

    /// `(checkpoint, backend)` for the worker's command line: the active model's folder, else the bundled
    /// checkpoint with Qwen, else the repository name.
    pub fn active_checkpoint_and_backend(&self) -> (String, String) {
        let spec = self.active_spec();
        if let Some(path) = self.resolve_path(&spec) {
            return (path.to_string_lossy().into_owned(), spec.backend);
        }
        if let Some(folder) = self.public_voice.as_ref().and_then(|voice| voice.engine.as_ref()) {
            return (folder.to_string_lossy().into_owned(), SOVITS.into());
        }
        if let Some(ckpt) = &self.bundled_checkpoint {
            return (ckpt.to_string_lossy().into_owned(), "qwen".into());
        }
        (spec.repo, spec.backend)
    }

    /// The model folders under `models_dir` named `owner--name` for a valid repository: (folder, repo, name).
    fn hf_folders(&self) -> Vec<(PathBuf, String, String)> {
        let Ok(entries) = fs::read_dir(&self.models_dir) else {
            return Vec::new();
        };
        let mut out: Vec<(PathBuf, String, String)> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(file_name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Some((owner, name)) = file_name.split_once("--") else {
                continue;
            };
            if !path.is_dir() {
                continue;
            }
            let repo = format!("{owner}/{name}");
            if validate_hf_repo(&repo).is_err() {
                continue;
            }
            out.push((path, repo, name.to_string()));
        }
        out
    }

    /// The repositories installed: catalog models wherever they are, and complete Hugging Face folders.
    pub fn installed_hf_repos(&self) -> BTreeSet<String> {
        if self.is_native() {
            return BTreeSet::new();
        }
        let mut installed: BTreeSet<String> = catalog()
            .iter()
            .filter(|spec| self.resolve_path(spec).is_some())
            .map(|spec| spec.repo.clone())
            .collect();
        for (folder, repo, _) in self.hf_folders() {
            if is_hf_complete(&folder) {
                installed.insert(repo);
            }
        }
        installed
    }

    /// The complete Hugging Face folders (by name, any case): repo, name, local_id, runtime_support,
    /// runtime_label, active.
    pub fn list_installed_hf(&self) -> Vec<Json> {
        if self.is_native() || !self.models_dir.is_dir() {
            return Vec::new();
        }
        let active_repo_l = self.active_spec().repo.to_lowercase();
        let mut folders = self.hf_folders();
        folders.sort_by_key(|(path, _, _)| {
            path.file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        });
        let mut out = Vec::new();
        for (folder, repo, name) in folders {
            if !is_hf_complete(&folder) {
                continue;
            }
            let cfg = read_config_json(&folder);
            let (rt_support, rt_label) = classify_runtime_support(&repo, &[], cfg.as_ref());
            let local_id = catalog_by_repo(&repo).map_or_else(|| format!("hf:{repo}"), |c| c.id.clone());
            let active = repo.to_lowercase() == active_repo_l;
            out.push(
                Json::obj()
                    .with("repo", repo)
                    .with("name", name)
                    .with("local_id", local_id)
                    .with("runtime_support", rt_support)
                    .with("runtime_label", rt_label)
                    .with("active", active),
            );
        }
        out
    }

    /// The download in progress for `/health` (`id`, `repo`, `name`, `pct`, `status`), or `None`.
    pub fn downloading_summary(&self) -> Option<Json> {
        let st = self.lock();
        let id = st.downloading_id.clone()?;
        let name = self.resolve_spec_by_id(&id).map_or_else(|| id.clone(), |s| s.name);
        Some(
            Json::obj()
                .with("id", id)
                .with("repo", st.downloading_repo.clone())
                .with("name", name)
                .with("pct", st.pct)
                .with("status", st.status.as_str()),
        )
    }

    /// `/hf/status`: downloading, repo, pct, status, error, error_kind, needs_login, installed_hf.
    pub fn hf_status(&self) -> Json {
        let (downloading, repo, pct, status, error, error_kind) = {
            let st = self.lock();
            (
                st.downloading_id.is_some(),
                st.downloading_repo.clone(),
                st.pct,
                st.status.clone(),
                st.error.clone(),
                st.error_kind.clone(),
            )
        };
        let needs_login = error_kind == NEEDS_HF_LOGIN;
        Json::obj()
            .with("downloading", downloading)
            .with("repo", repo)
            .with("pct", pct)
            .with("status", status)
            .with("error", error)
            .with("error_kind", error_kind)
            .with("needs_login", needs_login)
            .with("installed_hf", self.list_installed_hf())
    }

    /// `/models`'s catalog rows.
    pub fn list_models(&self) -> Vec<Json> {
        let (dl_id, dl_pct, dl_status, dl_err, err_id, active) = {
            let st = self.lock();
            (
                st.downloading_id.clone(),
                st.pct,
                st.status.clone(),
                st.error.clone(),
                st.error_id.clone(),
                st.active_id.clone(),
            )
        };
        self.listed()
            .iter()
            .map(|spec| {
                let voice = spec.backend == SOVITS;
                let installed = if voice {
                    self.voices.is_whole(spec)
                } else {
                    self.resolve_path(spec).is_some()
                };
                let is_dl = dl_id.as_deref() == Some(spec.id.as_str());
                Json::obj()
                    .with("id", spec.id.as_str())
                    .with("name", spec.label())
                    .with("badge", spec.badge.as_str())
                    .with("tagline", spec.tagline.as_str())
                    .with("repo", spec.repo.as_str())
                    .with("backend", spec.backend.as_str())
                    .with("size_gb", spec.size_gb)
                    .with("vram_gb", spec.vram_gb)
                    .with("speed_hint", spec.speed_hint.as_str())
                    .with("installed", installed)
                    .with("active", spec.id == active)
                    .with("downloading", is_dl)
                    .with(
                        "download_pct",
                        if is_dl {
                            dl_pct
                        } else if installed {
                            100
                        } else {
                            0
                        },
                    )
                    .with("download_status", if is_dl { dl_status.as_str() } else { "" })
                    .with(
                        "download_error",
                        if voice && !installed {
                            spec.voice_error()
                        } else if spec.id == err_id && !is_dl && !installed {
                            dl_err.as_str()
                        } else {
                            ""
                        },
                    )
                    .with(
                        "can_delete",
                        spec.id != active && spec.engine.is_none() && self.user_folder(spec).is_dir(),
                    )
            })
            .collect()
    }

    /// Deletes a downloaded model's folder: `(ok, message)`.
    pub fn delete_model(&self, model_id: &str) -> (bool, String) {
        let Some(spec) = self.resolve_spec_by_id(model_id) else {
            return (false, format!("unknown model '{model_id}'"));
        };
        if spec.is_public_voice() {
            return (
                false,
                "The included voice is part of Koaxia TTS and cannot be deleted.".into(),
            );
        }
        if spec.backend == SOVITS {
            return (
                false,
                format!(
                    "{} speaks with a voice of your own: remove its folder yourself",
                    spec.name
                ),
            );
        }
        if spec.engine.is_some() {
            return (
                false,
                format!(
                    "{} is an engine added by hand: remove its folder (server/engines) yourself",
                    spec.name
                ),
            );
        }
        {
            let st = self.lock();
            let id_l = spec.id.to_lowercase();
            if st.active_id.to_lowercase() == id_l {
                return (false, format!("switch away from {} before deleting it", spec.name));
            }
            if st.downloading_id.as_ref().is_some_and(|d| d.to_lowercase() == id_l) {
                return (false, format!("{} is currently downloading", spec.name));
            }
        }
        let target = self.user_folder(&spec);
        if !target.is_dir() {
            return (
                false,
                format!("{} is bundled or not downloaded in user storage", spec.name),
            );
        }
        match fs::remove_dir_all(&target) {
            Ok(()) => (true, format!("deleted {}", spec.name)),
            Err(err) => (false, format!("could not delete {}: {err}", spec.name)),
        }
    }

    /// Asks the download in progress to stop: whether there was one.
    pub fn cancel_download(&self) -> bool {
        let mut st = self.lock();
        if st.downloading_id.is_none() {
            return false;
        }
        self.shared.cancel.store(true, Ordering::SeqCst);
        st.status = "Cancelling download...".into();
        true
    }

    /// Starts downloading a catalog model (from `/model`): `(started or already running, message)`. When it is
    /// complete, `on_ready` gets its spec (in the download thread).
    pub fn start_download(&self, spec: ModelSpec, on_ready: Option<OnReady>) -> (bool, String) {
        if self.is_native() {
            let message = if spec.backend == SOVITS {
                spec.voice_error()
            } else {
                NO_DOWNLOADS
            };
            return (false, message.into());
        }
        if spec.backend == SOVITS {
            return (
                false,
                format!(
                    "{} speaks with a voice of your own: its files are not all there, and nothing is downloaded",
                    spec.name
                ),
            );
        }
        if spec.engine.is_some() {
            return (
                false,
                format!(
                    "{} is an engine added by hand: put its model files in its folder (docs/ADD_AN_ENGINE.md); \
                     nothing is downloaded",
                    spec.name
                ),
            );
        }
        {
            let mut st = self.lock();
            if let Some(dl) = &st.downloading_id {
                if dl.to_lowercase() == spec.id.to_lowercase() {
                    return (true, format!("already downloading {}", spec.name));
                }
                return (false, format!("wait for {dl} to finish downloading first"));
            }
            self.begin(&mut st, &spec, format!("Connecting to Hugging Face ({})...", spec.repo));
        }
        let message = format!("downloading {} from Hugging Face", spec.name);
        self.spawn_download_thread(spec, on_ready, None);
        (true, message)
    }

    fn begin(&self, st: &mut State, spec: &ModelSpec, status: String) {
        self.shared.cancel.store(false, Ordering::SeqCst);
        st.downloading_id = Some(spec.id.clone());
        st.downloading_repo = Some(spec.repo.clone());
        st.pct = 1;
        st.status = status;
        st.error.clear();
        st.error_id = spec.id.clone();
        st.error_kind.clear();
    }

    /// `/hf/download`: checks the repository (its details, gated or not, its files' paths, the disk space)
    /// and starts the download. `(202, {"ok": true, ...})`, or 400 / 403 (gated) / 409 (busy) / 502.
    pub fn start_hf_download(&self, repo: &str) -> (u16, Json) {
        if self.is_native() {
            return (400, Json::obj().with("ok", false).with("error", NO_DOWNLOADS));
        }
        let clean = match validate_hf_repo(repo) {
            Ok(clean) => clean,
            Err(err) => return (400, Json::obj().with("ok", false).with("error", err)),
        };
        let spec = match catalog_by_repo(&clean) {
            Some(cat) => cat.clone(),
            None => match self.build_hf_spec(&clean) {
                Ok(spec) => spec,
                Err(err) => return (400, Json::obj().with("ok", false).with("error", err)),
            },
        };

        {
            let mut st = self.lock();
            if st.downloading_id.is_some() {
                let busy = st
                    .downloading_repo
                    .clone()
                    .filter(|r| !r.is_empty())
                    .or_else(|| st.downloading_id.clone())
                    .unwrap_or_default();
                return (
                    409,
                    Json::obj()
                        .with("ok", false)
                        .with("error", format!("another download is already active ({busy})")),
                );
            }
            self.begin(&mut st, &spec, format!("Checking {} on Hugging Face...", spec.repo));
        }

        let preflight = self.fetch_repo_plan(&spec).and_then(|plan| {
            let dst = self.user_folder(&spec);
            check_disk_space(&dst, remaining_bytes(&dst, &plan)?)?;
            Ok(plan)
        });
        match preflight {
            Ok(plan) => {
                let status = format!("Downloading {}...", spec.repo);
                let repo = spec.repo.clone();
                self.spawn_download_thread(spec, None, Some(plan));
                (
                    202,
                    Json::obj().with("ok", true).with("repo", repo).with("status", status),
                )
            }
            Err(HfError::Gated(gated)) => {
                let mut st = self.lock();
                st.clear_download();
                st.error = gated.message();
                st.error_kind = NEEDS_HF_LOGIN.into();
                (403, gated.payload())
            }
            Err(HfError::Invalid(message)) => {
                let mut st = self.lock();
                st.clear_download();
                st.error = message.clone();
                (400, Json::obj().with("ok", false).with("error", message))
            }
            Err(err) => {
                let mut st = self.lock();
                st.clear_download();
                st.error = format!("{}: {err}", err.type_name());
                (
                    502,
                    Json::obj()
                        .with("ok", false)
                        .with("error", format!("Hugging Face unreachable: {err}")),
                )
            }
        }
    }

    /// The model's details from Hugging Face: which files to fetch (the spec's own, else every file but dot
    /// files and README.md) and their sizes. Refuses gated repositories and unsafe file paths.
    fn fetch_repo_plan(&self, spec: &ModelSpec) -> Result<Plan, HfError> {
        let url = format!(
            "{}/api/models/{}{}?blobs=true",
            hooks::hf_base(),
            spec.repo,
            revision_path(spec)
        );
        let mut resp = hf_http::get(&url, API_TIMEOUT).map_err(HfError::from_http)?;
        if matches!(resp.status(), 401 | 403) {
            return Err(HfError::Gated(GatedModelError::new(
                &spec.repo,
                format!("HTTP {} for the model's details", resp.status()),
            )));
        }
        if !resp.is_success() {
            return Err(HfError::status(&resp));
        }
        let meta = Json::parse(&resp.text()?).map_err(HfError::Invalid)?;
        // A gated repository's details come without a login ("gated": "auto" or "manual"), but every file
        // then answers 401: say so now, before the download starts, not as a failure half way.
        let gated = meta.get("gated").unwrap_or(&Json::Null);
        let not_gated = match gated {
            Json::Null => true,
            Json::Bool(b) => !b,
            Json::Int(i) => *i == 0,
            Json::Float(f) => *f == 0.0,
            Json::Str(s) => s.is_empty() || s == "false" || s == "False",
            _ => false,
        };
        if !not_gated {
            return Err(HfError::Gated(GatedModelError::new(
                &spec.repo,
                format!("gated: {}", gated.py_str()),
            )));
        }
        if !matches!(meta, Json::Object(_)) {
            return Err(HfError::failed(
                "AttributeError",
                "'list' object has no attribute 'get'",
            ));
        }
        let mut plan = Plan::default();
        let mut order = Vec::new();
        for sib in sibling_dicts(&meta) {
            let Some(rfilename) = sib.get("rfilename") else {
                continue;
            };
            let name = rfilename.py_str();
            let size = match sib.get("size").filter(|v| v.truthy()) {
                None => 0,
                Some(v) => v.py_int().ok_or_else(|| {
                    HfError::Invalid(format!(
                        "invalid literal for int() with base 10: {}",
                        py_repr_str(&v.py_str())
                    ))
                })?,
            };
            if plan.sizes.insert(name.clone(), size).is_none() {
                order.push(name);
            }
        }
        plan.wanted = if !spec.sha256.is_empty() {
            // A pinned model: exactly its pinned files, whatever else the listing names.
            spec.sha256.iter().map(|(name, _)| name.clone()).collect()
        } else if spec.files.is_empty() {
            order
                .into_iter()
                .filter(|n| !n.starts_with('.') && n != "README.md")
                .collect()
        } else {
            spec.files.clone()
        };
        if plan.wanted.is_empty() {
            return Err(HfError::Invalid(format!(
                "no downloadable files found in {}",
                spec.repo
            )));
        }
        let dst = self.user_folder(spec);
        for rel in &plan.wanted {
            safe_dest_path(&dst, rel).map_err(HfError::Invalid)?;
        }
        Ok(plan)
    }

    fn spawn_download_thread(&self, spec: ModelSpec, on_ready: Option<OnReady>, preflight: Option<Plan>) {
        let safe_name: String = {
            let mut out = String::new();
            let mut in_bad = false;
            for c in spec.id.chars() {
                if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                    out.push(c);
                    in_bad = false;
                } else if !in_bad {
                    out.push('-');
                    in_bad = true;
                }
            }
            out
        };
        let mm = self.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("kafkatts-dl-{safe_name}"))
            .spawn(move || mm.download_worker(spec, on_ready, preflight));
        if let Err(err) = spawned {
            let mut st = self.lock();
            st.clear_download();
            st.error = format!("RuntimeError: can't start new thread ({err})");
        }
    }

    fn download_worker(&self, spec: ModelSpec, on_ready: Option<OnReady>, preflight: Option<Plan>) {
        /// Python's `finally`: the download is over, whatever happened (a panic included).
        struct Finally<'a>(&'a ModelManager);
        impl Drop for Finally<'_> {
            fn drop(&mut self) {
                let mut st = self.0.lock();
                st.downloading_id = None;
                st.downloading_repo = None;
            }
        }
        let _finally = Finally(self);

        match self.download_files(&spec, preflight) {
            Ok(_) => {
                {
                    let mut st = self.lock();
                    st.pct = 100;
                    st.status = format!("{} ready", spec.name);
                }
                if let Some(on_ready) = on_ready {
                    on_ready(spec);
                }
            }
            Err(HfError::Cancelled) => {
                let mut st = self.lock();
                st.error = "cancelled".into();
                st.status.clear();
                st.pct = 0;
            }
            Err(HfError::Gated(gated)) => {
                let mut st = self.lock();
                st.error = gated.message();
                st.error_kind = NEEDS_HF_LOGIN.into();
                st.status.clear();
                st.pct = 0;
            }
            Err(err) => {
                let mut st = self.lock();
                st.error = format!("{}: {err}", err.type_name());
                st.status.clear();
            }
        }
    }

    fn set_progress(&self, pct: Option<i64>, status: String) {
        let mut st = self.lock();
        if let Some(pct) = pct {
            st.pct = pct;
        }
        st.status = status;
    }

    fn download_files(&self, spec: &ModelSpec, preflight: Option<Plan>) -> Result<PathBuf, HfError> {
        let dst = self.user_folder(spec);
        let checked = preflight.is_some();
        let plan = match preflight {
            Some(plan) => plan,
            None => self.fetch_repo_plan(spec)?,
        };
        let sized: i128 = plan.wanted.iter().map(|n| i128::from(plan.size(n))).sum();
        let total = if sized != 0 {
            sized
        } else {
            (spec.size_gb.max(0.1) * GIB) as i128
        };
        if !checked {
            check_disk_space(&dst, remaining_bytes(&dst, &plan)?)?;
        }

        fs::create_dir_all(&dst)?;
        let downloading_marker = dst.join(".kafka_downloading");
        let complete_marker = dst.join(".kafka_complete.json");
        remove_if_there(&complete_marker)?;
        fs::write(&downloading_marker, &spec.repo)?;

        if let Err(err) = self.fetch_files(spec, &dst, &plan, total) {
            cleanup_part_files(&dst);
            return Err(err);
        }

        let tmp_complete = dst.join(".kafka_complete.tmp");
        let marker = Json::obj()
            .with("repo", spec.repo.as_str())
            .with("files", plan.wanted.clone());
        fs::write(&tmp_complete, marker.dumps_indented())?;
        fs::rename(&tmp_complete, &complete_marker)?;
        remove_if_there(&downloading_marker)?;

        if !folder_complete(&dst, spec) {
            return Err(HfError::failed(
                "RuntimeError",
                format!("download of {} did not include all required files", spec.name),
            ));
        }
        Ok(dst)
    }

    fn fetch_files(&self, spec: &ModelSpec, dst: &Path, plan: &Plan, total: i128) -> Result<(), HfError> {
        let count = plan.wanted.len();
        let mut done: i128 = 0;
        for (i, rel) in plan.wanted.iter().enumerate() {
            let idx = i + 1;
            if self.cancelled() {
                return Err(HfError::Cancelled);
            }
            let target = safe_dest_path(dst, rel).map_err(HfError::Invalid)?;
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let want = plan.size(rel);
            let pinned = spec.pinned_sha256(rel);
            if want > 0
                && file_size(&target) == Some(want as u64)
                && pinned.is_none_or(|h| file_sha256(&target).is_ok_and(|have| have == h))
            {
                done += i128::from(want);
                self.set_progress(Some(pct_of(done, total)), format!("Verified {rel} ({idx}/{count})"));
                continue;
            }

            let url = format!(
                "{}/{}/resolve/{}/{}",
                hooks::hf_base(),
                spec.repo,
                spec.revision,
                quote(rel, "/")
            );
            let mut part_name = target.file_name().unwrap_or_default().to_os_string();
            part_name.push(".part");
            let tmp = target.with_file_name(part_name);
            self.set_progress(None, format!("Downloading {rel} ({idx}/{count})"));
            let fetched = self.fetch_file(spec, rel, &url, &tmp, &target, &mut done, total, want);
            if fetched.is_err() {
                let _ = fs::remove_file(&tmp);
            }
            fetched?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn fetch_file(
        &self,
        spec: &ModelSpec,
        rel: &str,
        url: &str,
        tmp: &Path,
        target: &Path,
        done: &mut i128,
        total: i128,
        want: i64,
    ) -> Result<(), HfError> {
        let mut resp = hf_http::get(url, FILE_TIMEOUT).map_err(HfError::from_http)?;
        if matches!(resp.status(), 401 | 403) {
            return Err(HfError::Gated(GatedModelError::new(
                &spec.repo,
                format!("HTTP {} for {rel}", resp.status()),
            )));
        }
        if !resp.is_success() {
            return Err(HfError::status(&resp));
        }
        let mb_tot = total as f64 / (1024.0 * 1024.0);
        let mut digest = Sha256::new();
        {
            let mut out = fs::File::create(tmp)?;
            let mut buf = vec![0u8; CHUNK];
            let mut written: u64 = 0;
            loop {
                if self.cancelled() {
                    return Err(HfError::Cancelled);
                }
                let n = match resp.read(&mut buf) {
                    Ok(n) => n,
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(err) => return Err(err.into()),
                };
                if n == 0 {
                    break;
                }
                if self.cancelled() {
                    return Err(HfError::Cancelled);
                }
                written += n as u64;
                // A file far larger than Hugging Face said it is (a lying server) would get past the disk space
                // check: a size off by a little is let through, as Python lets any through.
                if want > 0 && written > want as u64 + SIZE_SLACK {
                    return Err(HfError::Invalid(format!(
                        "{rel} is larger than Hugging Face said ({want} bytes)"
                    )));
                }
                out.write_all(&buf[..n])?;
                digest.update(&buf[..n]);
                *done += n as i128;
                let mb_done = *done as f64 / (1024.0 * 1024.0);
                self.set_progress(
                    Some(pct_of(*done, total)),
                    format!("Downloading {rel} ({mb_done:.0} / {mb_tot:.0} MB)"),
                );
            }
            out.flush()?;
        }
        if self.cancelled() {
            return Err(HfError::Cancelled);
        }
        if let Some(want_hash) = spec.pinned_sha256(rel)
            && hex(&digest.finalize()) != want_hash
        {
            return Err(HfError::Invalid(format!(
                "{rel} from Hugging Face is not the file this kit was made for (SHA-256 mismatch): not used"
            )));
        }
        fs::rename(tmp, target)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod repo_rule_parity {
    // The 0.12 rule (models.py validate_hf_repo): only ".", ".." and ".." inside a part are refused.
    #[test]
    fn names_ending_in_a_dot_pass_as_in_python() {
        assert!(super::validate_hf_repo("foo./bar").is_ok());
        assert!(super::validate_hf_repo("foo/bar.").is_ok());
        for bad in ["./bar", "foo/..", "a..b/c", "foo/.", "badrepo"] {
            assert!(super::validate_hf_repo(bad).is_err(), "{bad}");
        }
    }
}

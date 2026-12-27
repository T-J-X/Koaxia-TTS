"""Curated Kafka voice model catalog, active-model persistence, and Hugging Face search/downloader.

All compatible Qwen3-TTS Base and LuxTTS models clone directly from the bundled Kafka reference clip
(refs/kafka_ref_clean.wav + .txt), require zero Hugging Face login/tokens for public repos, and run
inside the existing venv with zero extra installs.
User-downloaded models are stored in %LOCALAPPDATA%\\KafkaTTS\\models\\ (writable without admin).
"""

from __future__ import annotations

import json
import logging
import os
import hashlib
import re
import shutil
import threading
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable, Optional

from . import engines

log = logging.getLogger("kafkatts")

HF_REPO_RE = re.compile(r"^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$")
WEIGHT_EXTENSIONS = (".safetensors", ".bin", ".pt", ".pth", ".onnx")
DISK_HEADROOM_BYTES = 512 * 1024 * 1024  # 512 MB safety buffer before downloading
# Where search, model details and files come from (the tests point it at a stand-in server).
HF_ENDPOINT = "https://huggingface.co"


class DownloadCancelled(RuntimeError):
    """Raised when an active download is cancelled via POST /hf/cancel."""


# What /hf/download and /hf/status say (as "reason" and "error_kind") when a model needs a Hugging Face login.
NEEDS_HF_LOGIN = "needs_hf_login"


def hf_login_message(repo: str) -> str:
    """The words the Models tab shows for a gated or private repository: Kafka downloads without a
    Hugging Face account, so such a model cannot be fetched here at all."""
    return (f"{repo} needs a Hugging Face login (it is gated or private). Kafka downloads models without "
            "an account, so it cannot fetch this one: pick a model that is not gated.")


class GatedModelError(RuntimeError):
    """A gated or private repository: Hugging Face says so in the model's details ("gated"), or
    answers 401/403. The message is hf_login_message()."""

    def __init__(self, repo: str, detail: str = "") -> None:
        super().__init__(hf_login_message(repo))
        self.repo = repo
        self.detail = detail

    def payload(self) -> dict[str, Any]:
        """The JSON body of the refusal: the UI shows `error`, and can tell it apart by `reason`."""
        return {"ok": False, "gated": True, "needs_login": True, "reason": NEEDS_HF_LOGIN,
                "repo": self.repo, "url": f"https://huggingface.co/{self.repo}", "error": str(self)}


@dataclass(frozen=True)
class ModelSpec:
    id: str
    name: str
    badge: str
    tagline: str
    repo: str
    backend: str                    # "qwen" or "luxtts"
    folder_name: str
    size_gb: float
    vram_gb: float
    speed_hint: str
    files: tuple[str, ...]          # empty tuple = download whole HuggingFace repo
    required_files: tuple[str, ...] # files that prove the local folder is complete
    engine: Optional[str] = None    # an engine added by hand (server/engines/<folder>, kafkatts/engines.py)
    # A curated model from a repository the kit does not control is fetched at one commit, and each file must
    # have its SHA-256 (checked before it takes its place): a push to the repository cannot change what runs.
    revision: str = "main"
    sha256: tuple[tuple[str, str], ...] = ()

    def pinned_sha256(self, rel: str) -> Optional[str]:
        """The SHA-256 `rel` must have (lowercase hex), or None when it is not pinned."""
        return next((h for name, h in self.sha256 if name == rel), None)


CATALOG: tuple[ModelSpec, ...] = (
    ModelSpec(
        id="qwen-1.7b",
        name="Qwen3-TTS 1.7B",
        badge="HERO QUALITY",
        tagline="Richest Kafka likeness and emotional delivery (bundled default).",
        repo="Qwen/Qwen3-TTS-12Hz-1.7B-Base",
        backend="qwen",
        folder_name="Qwen--Qwen3-TTS-12Hz-1.7B-Base",
        size_gb=4.5,
        vram_gb=4.2,
        speed_hint="1.7x RT",
        files=(),
        required_files=("config.json", "model.safetensors"),
        # The repository's head on 23 Jan 2026: the same files and hashes as the kit's own (tools/kit-inputs).
        revision="fd4b254389122332181a7c3db7f27e918eec64e3",
        sha256=(
            ("config.json", "b4f01752d15a488abde3e1ab44723ae4f4b9e68a4037257b098b3737893cc1f9"),
            ("generation_config.json", "f1b90b4513f3b34c62851049e2492d7b4c5940daf1276f89c82b8ef04127f3aa"),
            ("merges.txt", "599bab54075088774b1733fde865d5bd747cbcc7a547c5bc12610e874e26f5e3"),
            ("model.safetensors", "38fc7fc51c5e776e840414b6fd443962e9411b9654888fd7913e4da643cb857c"),
            ("preprocessor_config.json", "efdde1022ea9d76928bf7a9cd53139138f5ba2e466e837f08f6105ab1af1c119"),
            ("speech_tokenizer/config.json", "ee65bb901c876664ab8707c487157aa1a6ee57c65969b28fb5ec9dc211e68167"),
            ("speech_tokenizer/configuration.json", "6bc26d64eb5024b4d1dab5a52371958b429256d6c9d59787f1f5294a54e0cebd"),
            ("speech_tokenizer/model.safetensors", "836b7b357f5ea43e889936a3709af68dfe3751881acefe4ecf0dbd30ba571258"),
            ("speech_tokenizer/preprocessor_config.json", "fcb3805e597e786d4067706e602f6688524640f8d3396790e2e09b5942fcbdfb"),
            ("tokenizer_config.json", "dc3c31c3bdaedd5016382bb3cbe07323026775ad51f5a4fb564505992ae4a670"),
            ("vocab.json", "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910"),
        ),
    ),
    ModelSpec(
        id="qwen-0.6b",
        name="Qwen3-TTS 0.6B",
        badge="HALF VRAM",
        tagline="Same Qwen neural voice at half the GPU memory for 8 GB cards.",
        repo="Qwen/Qwen3-TTS-12Hz-0.6B-Base",
        backend="qwen",
        folder_name="Qwen--Qwen3-TTS-12Hz-0.6B-Base",
        size_gb=2.4,
        vram_gb=2.2,
        speed_hint="1.7x RT",
        files=(),
        required_files=("config.json", "model.safetensors"),
        # The repository's head on 29 Jan 2026 (Hugging Face's LFS hashes, and the small files' as downloaded).
        revision="5d83992436eae1d760afd27aff78a71d676296fc",
        sha256=(
            ("config.json", "2e714c787c8edb98b05432685cddb634add2de4d4e645f653d68251ef72ba011"),
            ("generation_config.json", "f1b90b4513f3b34c62851049e2492d7b4c5940daf1276f89c82b8ef04127f3aa"),
            ("merges.txt", "599bab54075088774b1733fde865d5bd747cbcc7a547c5bc12610e874e26f5e3"),
            ("model.safetensors", "180b3b10eb1c9f1b4db7806d5475bae3071c0243c299d49926bab1da3b6946f6"),
            ("preprocessor_config.json", "efdde1022ea9d76928bf7a9cd53139138f5ba2e466e837f08f6105ab1af1c119"),
            ("speech_tokenizer/config.json", "ee65bb901c876664ab8707c487157aa1a6ee57c65969b28fb5ec9dc211e68167"),
            ("speech_tokenizer/configuration.json", "6bc26d64eb5024b4d1dab5a52371958b429256d6c9d59787f1f5294a54e0cebd"),
            ("speech_tokenizer/model.safetensors", "836b7b357f5ea43e889936a3709af68dfe3751881acefe4ecf0dbd30ba571258"),
            ("speech_tokenizer/preprocessor_config.json", "fcb3805e597e786d4067706e602f6688524640f8d3396790e2e09b5942fcbdfb"),
            ("tokenizer_config.json", "dc3c31c3bdaedd5016382bb3cbe07323026775ad51f5a4fb564505992ae4a670"),
            ("vocab.json", "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910"),
        ),
    ),
    ModelSpec(
        id="luxtts",
        name="LuxTTS Turbo",
        badge="ULTRA FAST",
        tagline="The fastest Kafka (~300 ms), and the kindest to WoW on small cards.",
        repo="YatharthS/LuxTTS",
        backend="luxtts",
        folder_name="YatharthS--LuxTTS",
        size_gb=0.6,
        vram_gb=0.5,
        speed_hint="6-9x RT",
        files=("config.json", "tokens.txt", "model.pt", "vocoder/vocos.bin"),
        required_files=("config.json", "tokens.txt", "model.pt", "vocoder/vocos.bin"),
        # The repository's head on 23 Jan 2026; the hashes are those Hugging Face lists for its LFS files and
        # those of config.json and tokens.txt as downloaded at that commit (the same in server/models.rs).
        revision="527f245a276a0eb42ea103a7a512bcfd771eb9b6",
        sha256=(
            ("config.json", "6aa1712ffa270a6f01885bdb51b2f466cf758e9489f62146faeb4113fc27dfaf"),
            ("tokens.txt", "ce98c1afc5f7a20c2484dffdd68a1fff0a4a2cc707328833750c4476c37cdbda"),
            ("model.pt", "745855037478eb888cfa7a3603c1aa9f663f22a72d94cc1c37787228ff422095"),
            ("vocoder/vocos.bin", "116b9875a0369d6a0156d752b4548121fe75fdc81d39943e81c46ac9bfa72d11"),
        ),
    ),
)

CATALOG_BY_ID: dict[str, ModelSpec] = {m.id: m for m in CATALOG}
CATALOG_BY_REPO: dict[str, ModelSpec] = {m.repo.lower(): m for m in CATALOG}


def engine_specs() -> tuple[ModelSpec, ...]:
    """The enabled engines added by hand (docs/ADD_AN_ENGINE.md), as models; read again on every call."""
    return tuple(
        ModelSpec(id=e.id, name=e.name, badge=e.badge, tagline=e.tagline, repo=f"engines/{e.folder.name}",
                  backend=e.id, folder_name=f"engines--{e.folder.name}", size_gb=e.size_gb, vram_gb=e.vram_gb,
                  speed_hint=e.speed_hint, files=(), required_files=e.required_files, engine=e.id)
        for e in engines.enabled_engines()
    )


def catalog() -> tuple[ModelSpec, ...]:
    """What GET /models lists, in order: the curated models, then the enabled engines added by hand."""
    return CATALOG + engine_specs()


def get_spec(model_id: str) -> Optional[ModelSpec]:
    raw = str(model_id or "").strip().lower()
    return CATALOG_BY_ID.get(raw) or next((m for m in engine_specs() if m.id == raw), None)


def validate_hf_repo(repo: str) -> str:
    clean = str(repo or "").strip()
    if not HF_REPO_RE.match(clean):
        raise ValueError(f"invalid Hugging Face repo '{repo}' (expected <owner>/<repo>)")
    owner, name = clean.split("/", 1)
    if owner in (".", "..") or name in (".", "..") or ".." in owner or ".." in name:
        raise ValueError(f"unsafe Hugging Face repo '{repo}'")
    return clean


def hf_folder_name(repo: str) -> str:
    owner, name = validate_hf_repo(repo).split("/", 1)
    return f"{owner}--{name}"


def revision_path(spec: ModelSpec) -> str:
    """The model-details API's path for the spec's commit: "" for the repository's head."""
    return "" if spec.revision == "main" else f"/revision/{spec.revision}"


def file_sha256(path: Path) -> str:
    """The SHA-256 of a file on disk (lowercase hex), read 1 MB at a time."""
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def safe_dest_path(dest_dir: Path, rfilename: str) -> Path:
    rel = str(rfilename or "").replace("\\", "/").strip("/")
    if not rel or str(rfilename).startswith(("/", "\\")) or (len(rel) >= 2 and rel[1] == ":"):
        raise ValueError(f"unsafe file path '{rfilename}'")
    base = dest_dir.resolve()
    target = (base / rel).resolve()
    try:
        target.relative_to(base)
    except ValueError as exc:
        raise ValueError(f"path traversal rejected: '{rfilename}'") from exc
    if target == base:
        raise ValueError(f"unsafe file path '{rfilename}'")
    return target


def is_complete(folder: Path, spec: ModelSpec) -> bool:
    if not folder.is_dir():
        return False
    for rel in spec.required_files:
        p = folder / rel
        if not p.is_file() or p.stat().st_size <= 0:
            return False
    return True


# Allow large legitimate indexes while bounding the bytes read and parsed from a local file.
# Qwen's 235B sharded model index is about 3.3 MB; the supported bundled TTS models
# use single weight files. This 32 MiB ceiling leaves ample room for larger maps.
WEIGHT_INDEX_MAX_BYTES = 32 * 1024 * 1024


def _unique_index_fields(pairs):
    fields = {}
    for key, value in pairs:
        if key in fields:
            raise ValueError("duplicate JSON field in weight index")
        fields[key] = value
    return fields


def _invalid_index_constant(value):
    raise ValueError(f"invalid JSON constant in weight index: {value}")


def validate_local_weight_indexes(folder: Path) -> None:
    """Reject unsafe local sharded weight manifests before a model loader reads them.

    Shards are relative to the index's own directory, including nested speech
    tokenizer models. This is a local preflight, not a sandbox against concurrent
    modification of a user-writable model or an upstream dependency fix.
    """
    base = folder.resolve(strict=True)

    def failed(error: OSError) -> None:
        raise error

    for root, dirs, files in os.walk(base, followlinks=False, onerror=failed):
        parent = Path(root).resolve(strict=True)
        if not parent.is_relative_to(base):
            raise ValueError("weight index directory escapes the model")
        for name in dirs[:]:
            directory = Path(root) / name
            resolved = directory.resolve(strict=True)
            if not resolved.is_relative_to(base):
                raise ValueError("model directory link escapes the model")
            if directory.is_symlink() or getattr(directory, "is_junction", lambda: False)():
                # The real in-tree directory is visited through its ordinary path.
                dirs.remove(name)

        for name in files:
            if not name.endswith(".index.json"):
                continue
            index = Path(root) / name
            if not index.resolve(strict=True).is_relative_to(parent) or not index.is_file():
                raise ValueError(f"weight index is not a regular file in its directory: {name}")
            with index.open("rb") as stream:
                raw = stream.read(WEIGHT_INDEX_MAX_BYTES + 1)
            if len(raw) > WEIGHT_INDEX_MAX_BYTES:
                raise ValueError(f"weight index exceeds {WEIGHT_INDEX_MAX_BYTES} bytes: {name}")
            data = json.loads(raw.decode("utf-8"), object_pairs_hook=_unique_index_fields,
                              parse_constant=_invalid_index_constant)
            weight_map = data.get("weight_map") if isinstance(data, dict) else None
            if weight_map is None and not name.endswith((".safetensors.index.json", ".bin.index.json")):
                continue  # unrelated JSON index, not a sharded checkpoint
            if not isinstance(weight_map, dict) or not weight_map:
                raise ValueError(f"invalid weight map: {name}")
            checked = set()
            for shard in weight_map.values():
                if not isinstance(shard, str):
                    raise ValueError(f"non-string weight shard: {name}")
                if shard in checked:
                    continue
                checked.add(shard)
                parts = shard.replace("\\", "/").split("/")
                if any(not p or p in (".", "..") or ":" in p or p.endswith((" ", "."))
                       or any(ord(c) < 32 for c in p) for p in parts):
                    raise ValueError(f"unsafe weight shard path: {name}")
                target = safe_dest_path(parent, shard).resolve(strict=True)
                if not target.is_relative_to(parent) or not target.is_file() or target.stat().st_size <= 0:
                    raise ValueError(f"weight shard missing or outside its directory: {name}")


def is_hf_complete(folder: Path) -> bool:
    """Return True if `folder` holds a complete HF model (no in-flight markers/parts or missing shards)."""
    if not folder.is_dir():
        return False
    if (folder / ".kafka_downloading").exists():
        return False
    cfg = folder / "config.json"
    if not cfg.is_file() or cfg.stat().st_size <= 0:
        return False
    if any(folder.rglob("*.part")):
        return False

    complete_marker = folder / ".kafka_complete.json"
    if complete_marker.is_file():
        try:
            meta = json.loads(complete_marker.read_text(encoding="utf-8"))
            files = meta.get("files") if isinstance(meta, dict) else None
            if isinstance(files, list) and files:
                for rel in files:
                    p = safe_dest_path(folder, str(rel))
                    if not p.is_file() or p.stat().st_size <= 0:
                        return False
        except (OSError, ValueError):
            return False

    try:
        validate_local_weight_indexes(folder)
    except (OSError, ValueError, RuntimeError):
        return False

    for root, _dirs, files in os.walk(folder):
        for fname in files:
            if fname.endswith(".part"):
                continue
            if fname.lower().endswith(WEIGHT_EXTENSIONS):
                p = Path(root) / fname
                try:
                    if p.is_file() and p.stat().st_size > 0:
                        return True
                except OSError:
                    continue
    return False


def _read_config_json(folder: Path) -> Optional[dict[str, Any]]:
    cfg = folder / "config.json"
    if not cfg.is_file():
        return None
    try:
        data = json.loads(cfg.read_text(encoding="utf-8", errors="replace"))
        return data if isinstance(data, dict) else None
    except (OSError, ValueError):
        return None


def classify_runtime_support(
    repo: str,
    tags: Optional[list[str] | tuple[str, ...]] = None,
    config_data: Optional[dict[str, Any]] = None,
) -> tuple[str, str]:
    """Return `(runtime_support, runtime_label)` for an HF TTS model."""
    repo_l = repo.lower()
    if repo_l == "yatharths/luxtts":
        return "native_luxtts", "1-Click Hot-Swap Supported"

    if config_data is not None:
        tts_type = str(config_data.get("tts_model_type") or "").strip().lower()
        model_type = str(config_data.get("model_type") or "").strip().lower()
        if tts_type == "base" and ("qwen" in model_type or "qwen" in repo_l or not model_type):
            return "native_qwen", "1-Click Hot-Swap Supported"
        if tts_type:
            return "external_only", f"Downloadable (Qwen '{tts_type}', no zero-shot cloning)"

    tags_l = {str(t).strip().lower() for t in (tags or ())}
    is_qwen_tag = (
        "qwen3_tts" in tags_l
        or "qwen3-tts" in tags_l
        or "qwen3-tts" in repo_l
        or "qwen3_tts" in repo_l
    )
    if is_qwen_tag:
        if any(
            tok in repo_l
            for tok in ("customvoice", "custom_voice", "custom-voice", "voicedesign", "voice_design", "voice-design", "tokenizer")
        ):
            return "external_only", "Downloadable (preset/tokenizer Qwen, no cloning)"
        return "native_qwen", "1-Click Hot-Swap Supported"

    return "external_only", "Downloadable (external/unsupported runtime)"


def estimate_weights_gb(meta: dict[str, Any]) -> Optional[float]:
    weight_bytes = 0
    for sib in meta.get("siblings") or ():
        if not isinstance(sib, dict):
            continue
        rname = str(sib.get("rfilename") or "").lower()
        if not rname.endswith(WEIGHT_EXTENSIONS):
            continue
        try:
            sz = int(sib.get("size") or 0)
        except (TypeError, ValueError):
            sz = 0
        if sz > 0:
            weight_bytes += sz
    if weight_bytes > 0:
        return max(0.01, round(weight_bytes / (1024 ** 3), 2))

    st = meta.get("safetensors")
    if isinstance(st, dict):
        try:
            total_params = int(st.get("total") or 0)
        except (TypeError, ValueError):
            total_params = 0
        if total_params > 0:
            return max(0.01, round((total_params * 2) / (1024 ** 3), 2))
    return None


def _is_lightweight_model(
    repo: str,
    tags: Optional[list[str] | tuple[str, ...]],
    meta: dict[str, Any],
    weights_gb: Optional[float],
) -> tuple[bool, bool]:
    """Return `(lightweight, zero_vram_candidate)` for small / CPU-friendly ONNX/Piper/Kokoro models."""
    repo_l = repo.lower()
    tags_l = {str(t).strip().lower() for t in (tags or ())}
    sib_names = [
        str(s.get("rfilename") or "").lower()
        for s in (meta.get("siblings") or ())
        if isinstance(s, dict)
    ]
    cpu_family = (
        "onnx" in tags_l
        or "onnx" in repo_l
        or any(n.endswith(".onnx") for n in sib_names)
        or any(tok in repo_l or tok in tags_l for tok in ("piper", "kokoro", "vits", "sherpa"))
    )
    small_weights = weights_gb is not None and weights_gb <= 0.35
    lightweight = small_weights or (cpu_family and (weights_gb is None or weights_gb <= 0.60))
    zero_vram = bool(lightweight and (cpu_family or small_weights))
    return lightweight, zero_vram


def evaluate_hf_compat(meta: dict[str, Any], hardware: dict[str, Any]) -> dict[str, Any]:
    repo = str(meta.get("id") or meta.get("modelId") or "").strip()
    tags = [str(t) for t in (meta.get("tags") or ())]
    gated = bool(meta.get("gated"))
    weights_gb = estimate_weights_gb(meta)
    est_vram_gb = None if weights_gb is None else max(0.4, round(weights_gb * 1.25 + 0.4, 2))
    est_ram_gb = None if weights_gb is None else max(0.8, round(weights_gb * 1.5 + 0.5, 2))
    lightweight, zero_vram = _is_lightweight_model(repo, tags, meta, weights_gb)

    if gated:
        return {
            "weights_gb": weights_gb,
            "est_vram_gb": est_vram_gb,
            "compat_level": "too_large",
            "compat_label": "GATED",
            "compat_reason": "Requires Hugging Face access approval / token",
            "lightweight": lightweight,
            "zero_vram": zero_vram,
        }

    if weights_gb is None or est_vram_gb is None or est_ram_gb is None:
        return {
            "weights_gb": None,
            "est_vram_gb": None,
            "compat_level": "unknown",
            "compat_label": "SIZE UNKNOWN",
            "compat_reason": (
                "Hugging Face metadata omitted model weight sizes (lightweight/ONNX candidate)"
                if zero_vram
                else "Hugging Face metadata omitted model weight sizes"
            ),
            "lightweight": lightweight,
            "zero_vram": zero_vram,
        }

    gpu = hardware.get("gpu") or {}
    ram = hardware.get("ram") or {}
    cuda_available = bool(gpu.get("cuda_available"))
    vram_total = float(gpu.get("vram_total_gb") or 0.0)
    vram_free = float(gpu.get("vram_free_gb") or 0.0)
    ram_avail = float(ram.get("available_gb") or 0.0)

    if zero_vram and est_ram_gb <= ram_avail and (not cuda_available or weights_gb <= 0.35):
        if cuda_available and vram_total > 0 and est_vram_gb <= max(vram_free, vram_total * 0.72):
            return {
                "weights_gb": weights_gb,
                "est_vram_gb": est_vram_gb,
                "compat_level": "fits",
                "compat_label": "FITS (0-VRAM)",
                "compat_reason": (
                    f"Lightweight / 0-VRAM CPU-friendly (~{weights_gb:.2f} GB weights; ideal alongside WoW — "
                    "GPU neural TTS uses ~2+ GB VRAM for CUDA context + weights + KV cache)"
                ),
                "lightweight": True,
                "zero_vram": True,
            }
        return {
            "weights_gb": weights_gb,
            "est_vram_gb": est_vram_gb,
            "compat_level": "cpu_only",
            "compat_label": "0-VRAM CPU",
            "compat_reason": (
                f"0-VRAM CPU-friendly (~{weights_gb:.2f} GB weights, ~{est_ram_gb:.1f} GB RAM; "
                "no CUDA needed, ideal alongside WoW)"
            ),
            "lightweight": True,
            "zero_vram": True,
        }

    if cuda_available and vram_total > 0 and est_vram_gb <= max(vram_free, vram_total * 0.72):
        level = "fits"
        label = "FITS VRAM"
        reason = (
            f"~{est_vram_gb:.1f} GB VRAM ({weights_gb:.2f} GB weights + CUDA context/KV cache) "
            f"fits {vram_total:.1f} GB GPU with WoW headroom"
        )
    elif cuda_available and vram_total > 0 and est_vram_gb <= vram_total * 0.95:
        level = "tight"
        label = "TIGHT WITH WOW"
        reason = (
            f"~{est_vram_gb:.1f} GB VRAM ({weights_gb:.2f} GB weights + CUDA context/KV cache) "
            f"fits {vram_total:.1f} GB GPU (tight alongside WoW)"
        )
    elif est_ram_gb <= ram_avail:
        level = "cpu_only"
        label = "CPU / SLOW"
        if not cuda_available:
            reason = f"No CUDA GPU detected; ~{est_ram_gb:.1f} GB fits {ram_avail:.1f} GB free RAM (CPU only)"
        else:
            reason = (
                f"~{est_vram_gb:.1f} GB VRAM (weights + CUDA context/KV cache) exceeds {vram_total:.1f} GB VRAM; "
                f"fits {ram_avail:.1f} GB free RAM"
            )
    else:
        level = "too_large"
        label = "INSUFFICIENT RAM/VRAM"
        reason = f"Needs ~{est_vram_gb:.1f} GB VRAM / ~{est_ram_gb:.1f} GB RAM (exceeds available memory)"

    return {
        "weights_gb": weights_gb,
        "est_vram_gb": est_vram_gb,
        "compat_level": level,
        "compat_label": label,
        "compat_reason": reason,
        "lightweight": lightweight,
        "zero_vram": zero_vram,
    }


def search_hf_models(
    query: str,
    hardware: dict[str, Any],
    limit: int = 15,
    installed_repos: Optional[set[str]] = None,
    active_repo: Optional[str] = None,
    downloading_repo: Optional[str] = None,
    download_pct: int = 0,
) -> list[dict[str, Any]]:
    """Query Hugging Face TTS models and score each result against `hardware`."""
    lim = max(1, min(50, int(limit or 15)))
    params = [
        ("pipeline_tag", "text-to-speech"),
        ("sort", "downloads"),
        ("direction", "-1"),
        ("limit", str(lim)),
    ]
    clean_q = str(query or "").strip()
    if clean_q:
        params.append(("search", clean_q))
    params.append(("full", "true"))
    url = HF_ENDPOINT + "/api/models?" + urllib.parse.urlencode(params)
    req = urllib.request.Request(url, headers={"User-Agent": "Koaxia-TTS"})
    with urllib.request.urlopen(req, timeout=10) as resp:
        payload = json.loads(resp.read().decode("utf-8", "replace"))
    if not isinstance(payload, list):
        return []

    installed_l = {r.lower() for r in (installed_repos or set())}
    active_l = (active_repo or "").lower()
    downloading_l = (downloading_repo or "").lower()

    results: list[dict[str, Any]] = []
    for item in payload:
        if not isinstance(item, dict):
            continue
        repo = str(item.get("id") or item.get("modelId") or "").strip()
        if not repo or "/" not in repo:
            continue
        author = str(item.get("author") or repo.split("/", 1)[0]).strip()
        name = repo.split("/", 1)[1].strip()
        tags = [str(t) for t in (item.get("tags") or [])]
        compat = evaluate_hf_compat(item, hardware)
        rt_support, rt_label = classify_runtime_support(repo, tags=tags)
        repo_l = repo.lower()
        cat = CATALOG_BY_REPO.get(repo_l)
        local_id = cat.id if cat is not None else f"hf:{repo}"
        is_dl = bool(downloading_l and repo_l == downloading_l)
        is_inst = repo_l in installed_l
        results.append({
            "repo": repo,
            "author": author,
            "name": name,
            "downloads": int(item.get("downloads") or 0),
            "likes": int(item.get("likes") or 0),
            "tags": tags,
            "gated": bool(item.get("gated")),
            "weights_gb": compat["weights_gb"],
            "est_vram_gb": compat["est_vram_gb"],
            "compat_level": compat["compat_level"],
            "compat_label": compat["compat_label"],
            "compat_reason": compat["compat_reason"],
            "lightweight": compat["lightweight"],
            "zero_vram": compat["zero_vram"],
            "runtime_support": rt_support,
            "runtime_label": rt_label,
            "installed": is_inst,
            "active": bool(active_l and repo_l == active_l),
            "downloading": is_dl,
            "download_pct": int(download_pct) if is_dl else (100 if is_inst else 0),
            "local_id": local_id,
        })
    return results


class ModelManager:
    """Tracks installed models, persists the active choice, and downloads models from Hugging Face."""

    def __init__(self, state_dir: Path, bundled_checkpoint: Optional[Path] = None,
                 bundled_models_dir: Optional[Path] = None) -> None:
        self.state_dir = Path(state_dir)
        self.models_dir = self.state_dir / "models"
        self.state_file = self.state_dir / "active-model.json"
        self.bundled_checkpoint = Path(bundled_checkpoint) if bundled_checkpoint else None
        self.bundled_models_dir = Path(bundled_models_dir) if bundled_models_dir else (
            self.bundled_checkpoint.parent if self.bundled_checkpoint and self.bundled_checkpoint.is_dir() else None
        )
        self.lock = threading.Lock()
        self._cancel_event = threading.Event()
        self._downloading_id: Optional[str] = None
        self._downloading_repo: Optional[str] = None
        self._download_pct: int = 0
        self._download_status: str = ""
        self._download_error: str = ""
        self._download_error_id: str = ""     # the model it is about: only that one's row in /models has it
        self._download_error_kind: str = ""   # NEEDS_HF_LOGIN, or "" for any other error
        self.active_id: str = self._load_active_id()

    def build_hf_spec(self, repo: str) -> ModelSpec:
        clean = validate_hf_repo(repo)
        owner, name = clean.split("/", 1)
        backend = "luxtts" if clean.lower() == "yatharths/luxtts" else "qwen"
        req_files = CATALOG_BY_ID["luxtts"].required_files if backend == "luxtts" else ("config.json",)
        return ModelSpec(
            id=f"hf:{clean}",
            name=name,
            badge="HF MODEL",
            tagline=f"Hugging Face model ({clean}).",
            repo=clean,
            backend=backend,
            folder_name=f"{owner}--{name}",
            size_gb=0.0,
            vram_gb=0.0,
            speed_hint="HF",
            files=CATALOG_BY_ID["luxtts"].files if backend == "luxtts" else (),
            required_files=req_files,
            revision=CATALOG_BY_ID["luxtts"].revision if backend == "luxtts" else "main",
            sha256=CATALOG_BY_ID["luxtts"].sha256 if backend == "luxtts" else (),
        )

    def resolve_spec_by_id(self, model_id: str) -> Optional[ModelSpec]:
        raw = str(model_id or "").strip()
        spec = get_spec(raw)
        if spec is not None:
            return spec
        if raw.lower().startswith("hf:"):
            repo = raw[3:].strip()
            try:
                validate_hf_repo(repo)
            except ValueError:
                return None
            cat = CATALOG_BY_REPO.get(repo.lower())
            if cat is not None:
                return cat
            return self.build_hf_spec(repo)
        return None

    def _load_active_id(self) -> str:
        try:
            if self.state_file.is_file():
                data = json.loads(self.state_file.read_text(encoding="utf-8"))
                raw_mid = str(data.get("model_id") or "").strip()
                spec = get_spec(raw_mid)
                if spec is not None and self.resolve_path(spec) is not None:
                    return spec.id
                if raw_mid.lower().startswith("hf:"):
                    hf_spec = self.resolve_spec_by_id(raw_mid)
                    if hf_spec is not None and self.resolve_path(hf_spec) is not None:
                        return hf_spec.id
        except Exception:  # noqa: BLE001
            pass
        return "qwen-1.7b"

    def save_active_id(self, model_id: str) -> None:
        self.active_id = model_id
        try:
            self.state_dir.mkdir(parents=True, exist_ok=True)
            tmp = self.state_file.with_suffix(".tmp")
            tmp.write_text(json.dumps({"model_id": model_id}, indent=2), encoding="utf-8")
            os.replace(tmp, self.state_file)
        except OSError:
            pass

    def user_folder(self, spec: ModelSpec) -> Path:
        return self.models_dir / spec.folder_name

    def _folder_complete(self, folder: Path, spec: ModelSpec) -> bool:
        if spec.engine:
            return False  # an engine's model sits in its own folder (resolve_path), never in a models folder
        if spec.id.startswith("hf:"):
            if spec.backend == "luxtts":
                return is_complete(folder, CATALOG_BY_ID["luxtts"])
            return is_hf_complete(folder)
        return is_complete(folder, spec)

    def resolve_path(self, spec: ModelSpec) -> Optional[Path]:
        """Return the local directory for `spec` if completely installed, else None."""
        if spec.engine:
            engine = engines.find_engine(spec.engine)
            return engine.weights if engine is not None and engines.is_installed(engine) else None
        # 1. Exact bundled checkpoint if this is the default 1.7B model
        if spec.id == "qwen-1.7b" and self.bundled_checkpoint is not None:
            if self._folder_complete(self.bundled_checkpoint, spec):
                return self.bundled_checkpoint
        # 2. Bundled models directory next to install (read-only Program Files)
        if self.bundled_models_dir is not None:
            cand = self.bundled_models_dir / spec.folder_name
            if self._folder_complete(cand, spec):
                return cand
        # 3. User-writable models directory (%LOCALAPPDATA%\KafkaTTS\models\)
        user_dir = self.user_folder(spec)
        if self._folder_complete(user_dir, spec):
            return user_dir
        return None

    def check_activatable(self, spec: ModelSpec) -> tuple[bool, str]:
        """Verify `spec` is installed and compatible with Kafka's runtime before activating."""
        local = self.resolve_path(spec)
        if local is None:
            return False, f"model {spec.id} is not installed yet"
        if spec.backend == "luxtts" or spec.engine:
            return True, ""
        cfg = _read_config_json(local)
        if cfg is None:
            return False, f"model {spec.name} is missing a valid config.json"
        tts_type = str(cfg.get("tts_model_type") or "").strip().lower()
        if tts_type and tts_type != "base":
            return (
                False,
                f"model {spec.repo} has tts_model_type={tts_type!r}; "
                "only Qwen3-TTS 'base' models support Kafka voice cloning (--ref-audio)",
            )
        rt_support, rt_label = classify_runtime_support(spec.repo, config_data=cfg)
        if rt_support == "external_only":
            return False, f"model {spec.repo} is {rt_label} and cannot hot-swap into QwenBackend"
        return True, ""

    def is_user_deletable(self, spec: ModelSpec) -> bool:
        if spec.id == self.active_id:
            return False
        user_dir = self.user_folder(spec)
        return user_dir.is_dir()

    def active_spec(self) -> ModelSpec:
        return self.resolve_spec_by_id(self.active_id) or CATALOG[0]

    def active_checkpoint_and_backend(self) -> tuple[str, str]:
        spec = self.active_spec()
        path = self.resolve_path(spec)
        if path is not None:
            return str(path), spec.backend
        if self.bundled_checkpoint is not None:
            return str(self.bundled_checkpoint), "qwen"
        return spec.repo, spec.backend

    def installed_hf_repos(self) -> set[str]:
        installed: set[str] = set()
        for spec in CATALOG:
            if self.resolve_path(spec) is not None:
                installed.add(spec.repo)
        if self.models_dir.is_dir():
            for entry in self.models_dir.iterdir():
                if not entry.is_dir() or "--" not in entry.name:
                    continue
                owner, name = entry.name.split("--", 1)
                repo = f"{owner}/{name}"
                try:
                    validate_hf_repo(repo)
                except ValueError:
                    continue
                if is_hf_complete(entry):
                    installed.add(repo)
        return installed

    def list_installed_hf(self) -> list[dict[str, Any]]:
        out: list[dict[str, Any]] = []
        if not self.models_dir.is_dir():
            return out
        active_spec = self.active_spec()
        active_repo_l = active_spec.repo.lower()
        for entry in sorted(self.models_dir.iterdir(), key=lambda p: p.name.lower()):
            if not entry.is_dir() or "--" not in entry.name:
                continue
            owner, name = entry.name.split("--", 1)
            repo = f"{owner}/{name}"
            try:
                validate_hf_repo(repo)
            except ValueError:
                continue
            if not is_hf_complete(entry):
                continue
            cfg = _read_config_json(entry)
            rt_support, rt_label = classify_runtime_support(repo, config_data=cfg)
            cat = CATALOG_BY_REPO.get(repo.lower())
            local_id = cat.id if cat is not None else f"hf:{repo}"
            out.append({
                "repo": repo,
                "name": name,
                "local_id": local_id,
                "runtime_support": rt_support,
                "runtime_label": rt_label,
                "active": repo.lower() == active_repo_l,
            })
        return out

    def downloading_summary(self) -> Optional[dict]:
        with self.lock:
            if not self._downloading_id:
                return None
            spec = self.resolve_spec_by_id(self._downloading_id)
            return {
                "id": self._downloading_id,
                "repo": self._downloading_repo,
                "name": spec.name if spec else self._downloading_id,
                "pct": self._download_pct,
                "status": self._download_status,
            }

    def hf_status(self) -> dict[str, Any]:
        with self.lock:
            downloading = self._downloading_id is not None
            repo = self._downloading_repo
            pct = self._download_pct
            status = self._download_status
            error = self._download_error
            error_kind = self._download_error_kind
        return {
            "downloading": downloading,
            "repo": repo,
            "pct": pct,
            "status": status,
            "error": error,
            "error_kind": error_kind,
            "needs_login": error_kind == NEEDS_HF_LOGIN,
            "installed_hf": self.list_installed_hf(),
        }

    def list_models(self) -> list[dict]:
        with self.lock:
            dl_id = self._downloading_id
            dl_pct = self._download_pct
            dl_status = self._download_status
            dl_err = self._download_error
            err_id = self._download_error_id
            active = self.active_id
        out = []
        for spec in catalog():
            local = self.resolve_path(spec)
            is_dl = dl_id == spec.id
            out.append({
                "id": spec.id,
                "name": spec.name,
                "badge": spec.badge,
                "tagline": spec.tagline,
                "repo": spec.repo,
                "backend": spec.backend,
                "size_gb": spec.size_gb,
                "vram_gb": spec.vram_gb,
                "speed_hint": spec.speed_hint,
                "installed": local is not None,
                "active": spec.id == active,
                "downloading": is_dl,
                "download_pct": dl_pct if is_dl else (100 if local is not None else 0),
                "download_status": dl_status if is_dl else "",
                "download_error": dl_err if (spec.id == err_id and not is_dl and not local) else "",
                "can_delete": (spec.id != active) and not spec.engine and self.user_folder(spec).is_dir(),
            })
        return out

    def delete_model(self, model_id: str) -> tuple[bool, str]:
        spec = self.resolve_spec_by_id(model_id)
        if spec is None:
            return False, f"unknown model '{model_id}'"
        if spec.engine:
            return False, f"{spec.name} is an engine added by hand: remove its folder (server/engines) yourself"
        with self.lock:
            if self.active_id.lower() == spec.id.lower():
                return False, f"switch away from {spec.name} before deleting it"
            if self._downloading_id and self._downloading_id.lower() == spec.id.lower():
                return False, f"{spec.name} is currently downloading"
        target = self.user_folder(spec)
        if not target.is_dir():
            return False, f"{spec.name} is bundled or not downloaded in user storage"
        try:
            shutil.rmtree(target)
            log.info("deleted downloaded model %s (%s)", spec.id, target)
            return True, f"deleted {spec.name}"
        except OSError as exc:
            return False, f"could not delete {spec.name}: {exc}"

    def cancel_download(self) -> bool:
        with self.lock:
            if self._downloading_id is None:
                return False
            self._cancel_event.set()
            self._download_status = "Cancelling download..."
            return True

    def _fetch_repo_plan(self, spec: ModelSpec) -> tuple[list[str], dict[str, int]]:
        api_url = f"{HF_ENDPOINT}/api/models/{spec.repo}{revision_path(spec)}?blobs=true"
        req = urllib.request.Request(api_url, headers={"User-Agent": "Koaxia-TTS"})
        try:
            with urllib.request.urlopen(req, timeout=10) as resp:
                meta = json.loads(resp.read().decode("utf-8", "replace"))
        except urllib.error.HTTPError as exc:
            if exc.code in (401, 403):
                raise GatedModelError(spec.repo, f"HTTP {exc.code} for the model's details") from exc
            raise
        # A gated repository's details come without a login ("gated": "auto" or "manual"), but every file
        # then answers 401: say so now, before the download starts, not as a failure half way.
        gated = meta.get("gated") if isinstance(meta, dict) else None
        if gated not in (None, False, "", "false", "False"):
            raise GatedModelError(spec.repo, f"gated: {gated}")
        siblings = {
            str(s["rfilename"]): int(s.get("size") or 0)
            for s in (meta.get("siblings") or [])
            if isinstance(s, dict) and "rfilename" in s
        }
        if spec.sha256:
            # A pinned model: exactly its pinned files, whatever else the listing names.
            wanted = [name for name, _ in spec.sha256]
        elif spec.files:
            wanted = list(spec.files)
        else:
            wanted = [name for name in siblings.keys() if not name.startswith(".") and name != "README.md"]
        if not wanted:
            raise ValueError(f"no downloadable files found in {spec.repo}")
        dst = self.user_folder(spec)
        for rel in wanted:
            safe_dest_path(dst, rel)
        return wanted, siblings

    def _check_disk_space(self, dst: Path, needed_bytes: int) -> None:
        probe = dst
        while not probe.exists() and probe.parent != probe:
            probe = probe.parent
        usage = shutil.disk_usage(probe)
        required = max(0, int(needed_bytes)) + DISK_HEADROOM_BYTES
        if usage.free < required:
            need_gb = required / (1024 ** 3)
            free_gb = usage.free / (1024 ** 3)
            raise ValueError(
                f"insufficient disk space: need ~{need_gb:.2f} GB (including 512 MB buffer), have {free_gb:.2f} GB free"
            )

    def start_download(self, spec: ModelSpec, on_ready: Optional[Callable[[ModelSpec], None]] = None) -> tuple[bool, str]:
        if spec.engine:
            return False, (f"{spec.name} is an engine added by hand: put its model files in its folder "
                           "(docs/ADD_AN_ENGINE.md); nothing is downloaded")
        with self.lock:
            if self._downloading_id is not None:
                if self._downloading_id.lower() == spec.id.lower():
                    return True, f"already downloading {spec.name}"
                return False, f"wait for {self._downloading_id} to finish downloading first"
            self._cancel_event.clear()
            self._downloading_id = spec.id
            self._downloading_repo = spec.repo
            self._download_pct = 1
            self._download_status = f"Connecting to Hugging Face ({spec.repo})..."
            self._download_error = ""
            self._download_error_id = spec.id
            self._download_error_kind = ""

        self._spawn_download_thread(spec, on_ready=on_ready)
        return True, f"downloading {spec.name} from Hugging Face"

    def start_hf_download(self, repo: str, on_ready: Optional[Callable[[ModelSpec], None]] = None) -> tuple[int, dict[str, Any]]:
        try:
            clean_repo = validate_hf_repo(repo)
        except ValueError as exc:
            return 400, {"ok": False, "error": str(exc)}

        spec = CATALOG_BY_REPO.get(clean_repo.lower()) or self.build_hf_spec(clean_repo)

        with self.lock:
            if self._downloading_id is not None:
                return 409, {
                    "ok": False,
                    "error": f"another download is already active ({self._downloading_repo or self._downloading_id})",
                }
            self._cancel_event.clear()
            self._downloading_id = spec.id
            self._downloading_repo = spec.repo
            self._download_pct = 1
            self._download_status = f"Checking {spec.repo} on Hugging Face..."
            self._download_error = ""
            self._download_error_id = spec.id
            self._download_error_kind = ""

        try:
            wanted, siblings = self._fetch_repo_plan(spec)
            dst = self.user_folder(spec)
            remaining_bytes = 0
            for rel in wanted:
                target = safe_dest_path(dst, rel)
                want_sz = siblings.get(rel, 0)
                if target.is_file() and want_sz > 0 and target.stat().st_size == want_sz:
                    continue
                remaining_bytes += want_sz
            self._check_disk_space(dst, remaining_bytes)
        except GatedModelError as exc:
            log.info("not downloading %s: %s (%s)", spec.repo, exc, exc.detail)
            with self.lock:
                self._downloading_id = None
                self._downloading_repo = None
                self._download_pct = 0
                self._download_status = ""
                self._download_error = str(exc)
                self._download_error_kind = NEEDS_HF_LOGIN
            return 403, exc.payload()
        except ValueError as exc:
            with self.lock:
                self._downloading_id = None
                self._downloading_repo = None
                self._download_pct = 0
                self._download_status = ""
                self._download_error = str(exc)
            return 400, {"ok": False, "error": str(exc)}
        except Exception as exc:  # noqa: BLE001
            with self.lock:
                self._downloading_id = None
                self._downloading_repo = None
                self._download_pct = 0
                self._download_status = ""
                self._download_error = f"{type(exc).__name__}: {exc}"
            return 502, {"ok": False, "error": f"Hugging Face unreachable: {exc}"}

        self._spawn_download_thread(spec, on_ready=on_ready, preflight=(wanted, siblings))
        return 202, {"ok": True, "repo": spec.repo, "status": f"Downloading {spec.repo}..."}

    def _spawn_download_thread(
        self,
        spec: ModelSpec,
        on_ready: Optional[Callable[[ModelSpec], None]] = None,
        preflight: Optional[tuple[list[str], dict[str, int]]] = None,
    ) -> None:
        def worker() -> None:
            try:
                self._download_files(spec, preflight=preflight)
                with self.lock:
                    self._download_pct = 100
                    self._download_status = f"{spec.name} ready"
                if on_ready is not None:
                    on_ready(spec)
            except DownloadCancelled:
                log.info("download of %s cancelled", spec.repo)
                with self.lock:
                    self._download_error = "cancelled"
                    self._download_status = ""
                    self._download_pct = 0
            except GatedModelError as exc:
                log.warning("download of %s rejected (gated/auth, %s): %s", spec.repo, exc.detail, exc)
                with self.lock:
                    self._download_error = str(exc)
                    self._download_error_kind = NEEDS_HF_LOGIN
                    self._download_status = ""
                    self._download_pct = 0
            except Exception as exc:  # noqa: BLE001
                log.exception("downloading model %s failed", spec.id)
                with self.lock:
                    self._download_error = f"{type(exc).__name__}: {exc}"
                    self._download_status = ""
            finally:
                with self.lock:
                    self._downloading_id = None
                    self._downloading_repo = None

        safe_tname = re.sub(r"[^A-Za-z0-9_.-]+", "-", spec.id)
        threading.Thread(target=worker, name=f"kafkatts-dl-{safe_tname}", daemon=True).start()

    def _cleanup_part_files(self, dst: Path) -> None:
        if not dst.is_dir():
            return
        for part in dst.rglob("*.part"):
            try:
                part.unlink(missing_ok=True)
            except OSError:
                pass

    def _download_files(
        self,
        spec: ModelSpec,
        preflight: Optional[tuple[list[str], dict[str, int]]] = None,
    ) -> Path:
        dst = self.user_folder(spec)
        if preflight is not None:
            wanted, siblings = preflight
        else:
            wanted, siblings = self._fetch_repo_plan(spec)

        total_bytes = sum(siblings.get(name, 0) for name in wanted) or int(max(0.1, spec.size_gb) * (1024 ** 3))
        if preflight is None:
            remaining = sum(
                siblings.get(rel, 0)
                for rel in wanted
                if not (
                    safe_dest_path(dst, rel).is_file()
                    and siblings.get(rel, 0) > 0
                    and safe_dest_path(dst, rel).stat().st_size == siblings.get(rel, 0)
                )
            )
            self._check_disk_space(dst, remaining)

        dst.mkdir(parents=True, exist_ok=True)
        downloading_marker = dst / ".kafka_downloading"
        complete_marker = dst / ".kafka_complete.json"
        complete_marker.unlink(missing_ok=True)
        downloading_marker.write_text(spec.repo, encoding="utf-8")
        done_bytes = 0

        try:
            for idx, rel in enumerate(wanted, 1):
                if self._cancel_event.is_set():
                    raise DownloadCancelled("cancelled")

                target = safe_dest_path(dst, rel)
                target.parent.mkdir(parents=True, exist_ok=True)
                want_sz = siblings.get(rel, 0)
                pinned = spec.pinned_sha256(rel)
                if (target.is_file() and want_sz > 0 and target.stat().st_size == want_sz
                        and (pinned is None or file_sha256(target) == pinned)):
                    done_bytes += want_sz
                    pct = max(2, min(98, int(done_bytes * 100 / max(1, total_bytes))))
                    with self.lock:
                        self._download_pct = pct
                        self._download_status = f"Verified {rel} ({idx}/{len(wanted)})"
                    continue

                url = f"{HF_ENDPOINT}/{spec.repo}/resolve/{spec.revision}/{urllib.parse.quote(rel, safe='/')}"
                tmp = target.with_name(target.name + ".part")
                with self.lock:
                    self._download_status = f"Downloading {rel} ({idx}/{len(wanted)})"
                file_req = urllib.request.Request(url, headers={"User-Agent": "Koaxia-TTS"})
                digest = hashlib.sha256()
                try:
                    with urllib.request.urlopen(file_req, timeout=60) as resp, open(tmp, "wb") as out:
                        while True:
                            if self._cancel_event.is_set():
                                raise DownloadCancelled("cancelled")
                            chunk = resp.read(1 << 20)
                            if not chunk:
                                break
                            if self._cancel_event.is_set():
                                raise DownloadCancelled("cancelled")
                            out.write(chunk)
                            digest.update(chunk)
                            done_bytes += len(chunk)
                            pct = max(2, min(98, int(done_bytes * 100 / max(1, total_bytes))))
                            mb_done = done_bytes / (1024 * 1024)
                            mb_tot = total_bytes / (1024 * 1024)
                            with self.lock:
                                self._download_pct = pct
                                self._download_status = f"Downloading {rel} ({mb_done:.0f} / {mb_tot:.0f} MB)"
                    if self._cancel_event.is_set():
                        raise DownloadCancelled("cancelled")
                    if pinned is not None and digest.hexdigest() != pinned:
                        raise ValueError(f"{rel} from Hugging Face is not the file this kit was made for "
                                         f"(SHA-256 mismatch): not used")
                    os.replace(tmp, target)
                except urllib.error.HTTPError as exc:
                    tmp.unlink(missing_ok=True)
                    if exc.code in (401, 403):
                        raise GatedModelError(spec.repo, f"HTTP {exc.code} for {rel}") from exc
                    raise
                except BaseException:
                    tmp.unlink(missing_ok=True)
                    raise
        except BaseException:
            self._cleanup_part_files(dst)
            raise

        tmp_complete = complete_marker.with_suffix(".tmp")
        tmp_complete.write_text(json.dumps({"repo": spec.repo, "files": wanted}, indent=2), encoding="utf-8")
        os.replace(tmp_complete, complete_marker)
        downloading_marker.unlink(missing_ok=True)

        if not self._folder_complete(dst, spec):
            raise RuntimeError(f"download of {spec.name} did not include all required files")
        return dst

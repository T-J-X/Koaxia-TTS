"""Engines added by hand: each is a folder under server/engines/ with an engine.json and a Backend subclass.

The server lists an enabled engine in GET /models next to the curated models (kafkatts/models.py), so the Models
tab shows it and can pick it with no UI change; picking it restarts the model worker (kafka_server.py --worker)
with `--backend <its backend>`, and the worker builds the engine's Backend class. Both supervisors (this Python
one and the Rust one, app/core/src/server) read the same folders, and both start the same worker. How to add one:
docs/ADD_AN_ENGINE.md.

engine.json (every key but "id", "name", "module" and "class" may be left out):

    {
      "id": "tone",                       the model id (GET /models, POST /model); also the --backend name
      "name": "Stand-in tone",            the card's title
      "badge": "STAND-IN", "tagline": "...", "size_gb": 0, "vram_gb": 0, "speed_hint": "...",
      "module": "tone_backend",           a .py file in the engine's folder (without .py)
      "class": "ToneBackend",             the Backend subclass in it
      "weights": ".",                     the model's folder, relative to the engine's folder (or absolute)
      "required_files": ["engine.json"],  files in `weights` that prove the model is there
      "paths": ["deps"],                  folders put first on sys.path in the worker only (the engine's packages)
      "text_rules": ["initials"],         extra text rules for this engine only (textnorm.TEXT_RULES), on top of
                                          lexicon.txt, which every engine gets
      "lexicon": "lexicon.txt",           a lexicon of this engine's own in its folder, after the shared one
      "prosody": "clone",                 "clone": the zero-shot clone's pacing and air (kafkatts/prosody.py);
                                          "plain": the audio as the engine makes it (a voice trained on Kafka)
      "enabled": false                    listed only when true, or when named in KAFKA_TTS_ENABLE_ENGINES
    }

A broken engine.json is logged and skipped: it never stops the server.
"""

from __future__ import annotations

import importlib.util
import json
import logging
import os
import re
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Optional

log = logging.getLogger("kafkatts")

ENGINES_DIR = Path(__file__).resolve().parent.parent / "engines"
# Comma-separated engine ids to list even when their engine.json says "enabled": false (CI turns on the stand-in).
ENABLE_ENV = "KAFKA_TTS_ENABLE_ENGINES"
ID_RE = re.compile(r"^[a-z][a-z0-9_-]{0,39}$")
# Ids an engine cannot take: the curated models' ids and backends, the model that only the Rust server can start, and
# the Hugging Face prefix.
RESERVED = frozenset({"qwen", "luxtts", "qwen-1.7b", "qwen-0.6b", "sovits-v2pro", "stub", "piper", "hf"})
# What "text_rules" may name (kafkatts/textnorm.py TEXT_RULES; app/core/src/server/engines.rs checks the same list).
TEXT_RULES = ("initials", "plain_punctuation", "split_at_periods")
PROSODY = ("clone", "plain")


@dataclass(frozen=True)
class Engine:
    id: str
    name: str
    badge: str
    tagline: str
    size_gb: float
    vram_gb: float
    speed_hint: str
    module: str
    class_name: str
    folder: Path
    weights: Path
    required_files: tuple[str, ...]
    paths: tuple[Path, ...]
    enabled: bool
    text_rules: tuple[str, ...] = ()
    lexicon: Optional[Path] = None
    prosody: str = "clone"


def _number(value, key: str) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)) or value < 0:
        raise ValueError(f"{key} must be a number of at least 0")
    return float(value)


def _text(raw: dict, key: str, default: Optional[str] = None) -> str:
    value = raw.get(key, default)
    if not isinstance(value, str) or (default is None and not value.strip()):
        raise ValueError(f"{key} must be text")
    return value.strip()


def _relative_files(value, key: str) -> tuple[str, ...]:
    if not isinstance(value, list) or not all(isinstance(v, str) and v.strip() for v in value):
        raise ValueError(f"{key} must be a list of paths")
    for v in value:
        if Path(v).is_absolute() or ".." in Path(v).parts:
            raise ValueError(f"{key}: {v!r} must stay inside its folder")
    return tuple(value)


def parse_engine(folder: Path, raw: dict, enabled_by_env: frozenset[str] = frozenset()) -> Engine:
    """One engine.json, checked. Raises ValueError with what is wrong."""
    if not isinstance(raw, dict):
        raise ValueError("engine.json must hold an object")
    engine_id = _text(raw, "id")
    if not ID_RE.match(engine_id) or engine_id in RESERVED:
        raise ValueError(f"id {engine_id!r}: lower case letters, digits, - and _, and not one of {sorted(RESERVED)}")
    module = _text(raw, "module")
    if not re.match(r"^[A-Za-z_][A-Za-z0-9_]*$", module) or not (folder / f"{module}.py").is_file():
        raise ValueError(f"module {module!r}: no {module}.py in {folder}")
    weights = Path(_text(raw, "weights", "."))
    weights = weights if weights.is_absolute() else (folder / weights)
    paths = tuple(folder / p for p in _relative_files(raw.get("paths", []), "paths"))
    enabled = raw.get("enabled", False)
    if not isinstance(enabled, bool):
        raise ValueError("enabled must be true or false")
    rules = raw.get("text_rules", [])
    if not isinstance(rules, list) or not all(isinstance(r, str) and r in TEXT_RULES for r in rules):
        raise ValueError(f"text_rules must be a list of: {', '.join(TEXT_RULES)}")
    prosody = _text(raw, "prosody", "clone")
    if prosody not in PROSODY:
        raise ValueError("prosody must be clone or plain")
    lexicon = raw.get("lexicon")
    if lexicon is not None:
        lexicon = folder / _relative_files([lexicon], "lexicon")[0]
    return Engine(
        id=engine_id,
        name=_text(raw, "name"),
        badge=_text(raw, "badge", "ADDED ENGINE"),
        tagline=_text(raw, "tagline", ""),
        size_gb=_number(raw.get("size_gb", 0), "size_gb"),
        vram_gb=_number(raw.get("vram_gb", 0), "vram_gb"),
        speed_hint=_text(raw, "speed_hint", ""),
        module=module,
        class_name=_text(raw, "class"),
        folder=folder,
        weights=weights,
        required_files=_relative_files(raw.get("required_files", []), "required_files"),
        paths=paths,
        enabled=enabled or engine_id in enabled_by_env,
        text_rules=tuple(dict.fromkeys(rules)),
        lexicon=lexicon,
        prosody=prosody,
    )


def _enabled_by_env(env=None) -> frozenset[str]:
    value = (os.environ if env is None else env).get(ENABLE_ENV, "")
    return frozenset(v.strip().lower() for v in value.split(",") if v.strip())


def all_engines(root: Optional[Path] = None, env=None) -> list[Engine]:
    """Every engine folder with a good engine.json, enabled or not, in folder-name order."""
    root = ENGINES_DIR if root is None else Path(root)
    by_env = _enabled_by_env(env)
    out: list[Engine] = []
    seen: set[str] = set()
    if not root.is_dir():
        return out
    for folder in sorted(p for p in root.iterdir() if p.is_dir()):
        manifest = folder / "engine.json"
        if not manifest.is_file():
            continue
        try:
            engine = parse_engine(folder, json.loads(manifest.read_text(encoding="utf-8-sig")), by_env)
        except (OSError, ValueError) as exc:  # json.JSONDecodeError is a ValueError
            log.warning("engine %s skipped: %s", manifest, exc)
            continue
        if engine.id in seen:
            log.warning("engine %s skipped: id %r is taken", manifest, engine.id)
            continue
        seen.add(engine.id)
        out.append(engine)
    return out


def enabled_engines(root: Optional[Path] = None, env=None) -> list[Engine]:
    """The engines the server lists (GET /models) and can switch to."""
    return [e for e in all_engines(root, env) if e.enabled]


def find_engine(backend: str, root: Optional[Path] = None) -> Optional[Engine]:
    """The engine a worker's --backend names (enabled or not: the supervisor decided)."""
    name = str(backend or "").strip().lower()
    return next((e for e in all_engines(root, env={}) if e.id == name), None)


def is_installed(engine: Engine) -> bool:
    return engine.weights.is_dir() and all((engine.weights / f).is_file() for f in engine.required_files)


def stamp(engine: Engine) -> str:
    """What changes when the engine's code or model files change (their sizes and modification times): the model
    worker adds it to its phrase cache's key, so lines said before an edit of `<module>.py` or new weights in the
    same folder are not replayed from the cache on disk."""
    parts = []
    for path in (engine.folder / "engine.json", engine.folder / f"{engine.module}.py",
                 *(engine.weights / f for f in engine.required_files)):
        try:
            st = path.stat()
            parts.append(f"{st.st_size}:{st.st_mtime_ns}")
        except OSError:
            parts.append("-")
    return ",".join(parts)


def backend_class(engine: Engine):
    """The engine's Backend subclass, imported from its folder with its `paths` first on sys.path (the worker is
    a process of its own per model, so they never reach Qwen3-TTS's or LuxTTS's worker)."""
    from .backends import Backend

    for p in reversed(engine.paths):
        if str(p) not in sys.path:
            sys.path.insert(0, str(p))
    name = f"kafka_engine_{engine.id.replace('-', '_')}"
    spec = importlib.util.spec_from_file_location(name, engine.folder / f"{engine.module}.py")
    if spec is None or spec.loader is None:
        raise ImportError(f"cannot import {engine.module}.py from {engine.folder}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    cls = getattr(module, engine.class_name, None)
    if not (isinstance(cls, type) and issubclass(cls, Backend)):
        raise TypeError(f"{engine.module}.{engine.class_name} is not a kafkatts.backends.Backend subclass")
    return cls

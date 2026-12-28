"""Shared inputs and scratch-only output rule for the student experiment."""

import hashlib
import json
from pathlib import Path


LINES = Path(__file__).resolve().parents[3] / "app/sovits/tests/data/lines.txt"


def outside_checkout(path):
    path = path.resolve()
    if any((p / "tools/make_kit.sh").is_file() or (p / ".git/HEAD").is_file() or
           (p / ".git").is_file() for p in (path, *path.parents)):
        raise ValueError("Choose a scratch directory outside any checkout")
    return path


def fresh(path):
    path = outside_checkout(path)
    path.mkdir(mode=0o700, parents=True, exist_ok=False)
    return path


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def audio_manifest(folder, *, model=None, options=()):
    """Bind the six unlabeled takes to the script, model and renderer settings."""
    prefix = "teacher" if model is None else "line"
    clips = [folder / f"{prefix}{i}.wav" for i, _ in enumerate(LINES.read_bytes().splitlines(), 1)]
    metadata = dict(lines_sha256=digest(LINES), model_sha256=digest(model) if model else None,
                    options=list(options), wav_sha256=[digest(path) for path in clips])
    (folder / "audio.json").write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")

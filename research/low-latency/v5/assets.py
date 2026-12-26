"""Prepare the pinned public V5 inputs for CPU measurements, outside the checkout."""

from __future__ import annotations

import hashlib
import shutil
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]


def scratch(path: Path) -> Path:
    path = path.resolve()
    if any((p / "tools/make_kit.sh").is_file() or (p / ".git/HEAD").is_file() or
           (p / ".git").is_file() for p in (path, *path.parents)):
        raise ValueError("Choose a scratch location outside the checkout")
    return path


def manifest():
    for line in (HERE / "upstream.tsv").read_text(encoding="ascii").splitlines():
        name, size, digest = line.split("\t")
        yield name, int(size), digest


def verify(path, size, digest):
    with path.open("rb") as source:
        if path.stat().st_size != size or hashlib.file_digest(source, "sha256").hexdigest() != digest:
            raise ValueError(f"Unexpected size or SHA-256 for {path.name}")


def stage(directory, isolated, version):
    """Only import verified source files from a fresh directory, never from the download cache."""
    pending = {f"gsv-v5-pretrained/s2G{version}.pth", "gsv-v5-pretrained/vocoder.pth"}
    for name, size, digest in manifest():
        source = directory / name
        if name.startswith("upstream/"):
            dest = isolated / name.removeprefix("upstream/")
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, dest)
            verify(dest, size, digest)
        elif name in pending:
            verify(source, size, digest)
            pending.remove(name)
    if pending:
        raise ValueError("Missing V5 weight pins")
    return directory / "gsv-v5-pretrained"


def prepare(directory):
    sys.path.insert(0, str(REPO / "tools"))
    from fetch_sovits_weights import DATA, WEIGHTS, fetch

    notices = {
        "LICENSE-F5": "https://raw.githubusercontent.com/SWivid/F5-TTS/229a5b709a5f296382b339785a6b0b1b7362ee91/LICENSE",
        "MODEL-CARD.md": WEIGHTS + "README.md",
    }
    directory = scratch(directory)
    directory.mkdir(parents=True, exist_ok=False)
    required = sum(size for _, size, _ in manifest())
    if shutil.disk_usage(directory).free < required + 100_000_000:
        raise ValueError("Need 1.7 GB free for the V5 download")
    for name, size, digest in manifest():
        url = DATA + name.removeprefix("upstream/") if name.startswith("upstream/") else WEIGHTS + name
        fetch(notices.get(name, url), directory / name, digest, size)


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1].startswith("-"):
        raise SystemExit("python -I assets.py NEW-SCRATCH-DIRECTORY  (downloads 1.59 GB)")
    prepare(Path(sys.argv[1]))

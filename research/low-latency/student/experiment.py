"""Shared inputs and scratch-only output rule for the student experiment."""

from pathlib import Path


LINES = Path(__file__).resolve().parents[3] / "app/sovits/tests/data/lines.txt"


def fresh(path):
    path = path.resolve()
    if any((p / "tools/make_kit.sh").is_file() or (p / ".git/HEAD").is_file() or
           (p / ".git").is_file() for p in (path, *path.parents)):
        raise ValueError("Choose a scratch directory outside any checkout")
    path.mkdir(mode=0o700, parents=True, exist_ok=False)
    return path

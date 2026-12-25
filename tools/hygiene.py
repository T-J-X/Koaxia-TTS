#!/usr/bin/env python3
"""The repo's commit rules, checked on a range of commits (a pull request's base..head).

    python tools/hygiene.py BASE HEAD

- Every commit is authored and committed as TJX <255649804+T-J-X@users.noreply.github.com> or TJX <TJX@Ngage.com>.
  One other committer passes, and only with one of these two as the author: GitHub <noreply@github.com>, who commits
  what the owner merges on GitHub's pages (AGENTS.md, Rules).
- No attribution trailers (Co-Authored-By and the like) in commit messages.
- Lines the range adds contain no AI tool names and no C:\\Users\\<name> paths.
- No voice model or voice file is added: someone's own trained voice is private and this repository is public.

Commits listed in tools/hygiene-known-commits.txt are reported but do not fail the check: they are already
published and are rewritten once, before the phase branch goes to main (docs/PHASE2_PLAN.md, C8).

Exits 1 and prints each problem when there is one.
"""

from __future__ import annotations

import codecs
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
KNOWN = ROOT / "tools" / "hygiene-known-commits.txt"
IDENTITY = ("TJX", "TJX@Ngage.com")
IDENTITIES = frozenset({
    IDENTITY,
    ("TJX", "255649804+T-J-X@users.noreply.github.com"),
})
# GitHub commits what somebody merges on its pages: a pull request into main, or main into a pull request's branch. The
# author is whoever did it, so this committer says nothing without the author.
GITHUB = ("GitHub", "noreply@github.com")

# Kept in rot13 so that this file does not itself name them.
_NAMES_ROT13 = ("pynhqr", "nagucebcvp", "pbcvybg", "pungtcg", "bcranv", "trzvav", "pbqrk")
AI_NAMES = tuple(codecs.decode(n, "rot13") for n in _NAMES_ROT13)
AI_RE = re.compile(r"(?<![a-z])(" + "|".join(AI_NAMES) + r")(?![a-z])", re.I)
# Placeholder user names the server's tests use to check that paths are hidden from pages
# (server/tests/test_guard.py): only these two, as whole names.
PLACEHOLDER_USERS = ("First Last", "someone")
USERS_RE = re.compile(
    r"[A-Za-z]:\\+Users\\+(?!(Public|Default|All Users|" + "|".join(map(re.escape, PLACEHOLDER_USERS))
    + r")(?![A-Za-z0-9_ ]*[A-Za-z0-9_]))[A-Za-z0-9][^\\\s\"'`<>)]*",
    re.I,
)
# Voice models and voices, by name (.gitignore and tools/make_kit.sh hold the same list; tools/kit.py uses this one).
# The kit's Piper voice is the one model in the repository.
WEIGHTS_RE = re.compile(r"\.(onnx([._]data[^/]*)?|pth|pt|bin|ckpt|safetensors|gguf|npz|f32)$|(^|/)voice\.json$", re.I)
WEIGHTS_OK = frozenset({"piper/en_US-kafka-medium.onnx"})
TRAILER_RE = re.compile(r"^(co-authored-by|signed-off-by|generated[- ]with|generated[- ]by)\b", re.I | re.M)

SEP = "\x1e"


def git(*args: str) -> str:
    return subprocess.run(["git", *args], cwd=ROOT, check=True, capture_output=True, text=True,
                          encoding="utf-8", errors="replace").stdout


def known_commits(path: Path = KNOWN) -> set[str]:
    if not path.is_file():
        return set()
    out = set()
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.split("#", 1)[0].strip()
        if line:
            out.add(line.lower())
    return out


def commit_problems(sha: str, author: tuple[str, str], committer: tuple[str, str], message: str) -> list[str]:
    problems = []
    if author not in IDENTITIES:
        problems.append(f"{sha[:10]}: author is {author[0]} <{author[1]}>, not TJX")
    if committer not in IDENTITIES and not (committer == GITHUB and author in IDENTITIES):
        problems.append(f"{sha[:10]}: committer is {committer[0]} <{committer[1]}>, not TJX")
    m = TRAILER_RE.search(message)
    if m:
        problems.append(f"{sha[:10]}: message has a trailer ({m.group(0)})")
    return problems


def message_notes(sha: str, message: str) -> list[str]:
    # Messages are not files: a default merge message names the merged branch. Reported, not failed; merges
    # made by hand pass a neutral -m (docs/skills/kafka-cluster-finish).
    return [f"{sha[:10]}: message names an AI tool"] if AI_RE.search(message) else []


def line_problems(path: str, line: str) -> list[str]:
    problems = []
    m = AI_RE.search(line)
    if m:
        problems.append(f"{path}: adds a line naming an AI tool: {line.strip()[:120]}")
    m = USERS_RE.search(line)
    if m:
        problems.append(f"{path}: adds a personal path {m.group(0)}")
    return problems


def is_weights(path: str) -> bool:
    return bool(WEIGHTS_RE.search(path)) and path not in WEIGHTS_OK


def file_problems(path: str) -> list[str]:
    return [f"{path}: adds a voice model or a voice (keep it outside the repository)"] if is_weights(path) else []


def range_commits(base: str, head: str):
    fmt = SEP.join(["%H", "%an", "%ae", "%cn", "%ce", "%B"]) + "\x1d"
    for rec in git("log", f"--format={fmt}", f"{base}..{head}").split("\x1d"):
        rec = rec.strip("\n")
        if not rec:
            continue
        sha, an, ae, cn, ce, body = rec.split(SEP, 5)
        yield sha, (an, ae), (cn, ce), body


def added_files(base: str, head: str) -> list[str]:
    """Every file any commit of the range adds or changes: one that a later commit deletes is still published."""
    names = git("log", "-m", "-z", "--format=", "--name-only", "--diff-filter=ACMRT", f"{base}..{head}")
    return sorted({n.strip("\n") for n in names.split("\0")} - {""})


def added_lines(base: str, head: str):
    path = ""
    for line in git("diff", "--no-color", "--unified=0", f"{base}...{head}").splitlines():
        if line.startswith("+++ "):
            path = line[6:] if line.startswith("+++ b/") else line[4:]
        elif line.startswith("+") and not line.startswith("+++"):
            yield path, line[1:]


def main(argv: list[str]) -> int:
    if len(argv) != 3:
        print(__doc__)
        return 2
    base, head = argv[1], argv[2]
    known = known_commits()
    problems, waived, notes = [], [], []
    for sha, author, committer, body in range_commits(base, head):
        found = commit_problems(sha, author, committer, body)
        (waived if sha.lower() in known else problems).extend(found)
        notes.extend(message_notes(sha, body))
    for path in added_files(base, head):
        problems.extend(file_problems(path))
    for path, line in added_lines(base, head):
        if path == "tools/hygiene-known-commits.txt":
            continue
        problems.extend(line_problems(path, line))
    for p in notes:
        print(f"note: {p}")
    for p in waived:
        print(f"known (rewritten before main): {p}")
    for p in problems:
        print(f"problem: {p}")
    if problems:
        print(f"{len(problems)} problem(s): see AGENTS.md, Rules")
        return 1
    print("hygiene: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))

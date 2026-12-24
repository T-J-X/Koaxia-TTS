"""tools/hygiene.py: the commit identity, trailer and added-line rules."""

import importlib.util
import subprocess
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("hygiene", ROOT / "tools" / "hygiene.py")
hygiene = importlib.util.module_from_spec(spec)
spec.loader.exec_module(hygiene)

TJX = ("TJX", "TJX@Ngage.com")
TJX_NOREPLY = ("TJX", "255649804+T-J-X@users.noreply.github.com")


def test_a_tjx_commit_passes():
    assert hygiene.commit_problems("a" * 40, TJX, TJX, "Models tab: fit badges\n") == []
    assert hygiene.commit_problems("a" * 40, TJX_NOREPLY, TJX_NOREPLY, "Models tab: fit badges\n") == []


def test_a_merge_made_through_github_fails_on_both_identities():
    problems = hygiene.commit_problems("b" * 40, ("TJX", "someone@example.com"), ("GitHub", "noreply@github.com"), "Merge")
    assert len(problems) == 2


def test_trailers_fail():
    for trailer in ("Co-Authored-By: X <x@example.com>", "co-authored-by: X", "Generated with a tool"):
        assert hygiene.commit_problems("c" * 40, TJX, TJX, f"Subject\n\n{trailer}\n")


def test_ai_tool_names_fail_in_messages_and_added_lines():
    name = hygiene.AI_NAMES[0]
    assert hygiene.message_notes("d" * 40, f"Merge branch '{name}/topic'\n")
    assert hygiene.line_problems("a.yml", f"    branches: [main, {name}/phase]")
    assert hygiene.line_problems("README.md", f"Made with {name.capitalize()}.")


def test_ordinary_words_pass():
    for line in ("Clause and claudication", "open the API", "the gemstone", "a codec", "encode"):
        assert hygiene.line_problems("x.md", line) == [], line


def test_personal_paths_fail_but_generic_ones_pass():
    personal = "C:" + "\\Users\\" + "alice"   # built here, so this file does not add one itself
    assert hygiene.line_problems("x.ps1", f"$p = '{personal}\\AppData\\Local'")
    assert hygiene.line_problems("x.md", r"C:\Users\<name>\AppData") == []
    assert hygiene.line_problems("x.md", r"C:\Users\Public\Desktop") == []
    assert hygiene.line_problems("x.cmd", r"C:\Users\%USERNAME%\AppData") == []
    assert hygiene.line_problems("x.md", r"grep -E '(co-authored|C:\\Users\\)'") == []


def test_only_the_two_placeholder_names_of_the_guard_tests_pass():
    # server/tests/test_guard.py checks that a page never reads a path, with these two made-up users.
    users = "C:" + "\\Users\\"   # built here, so this file does not add one itself
    assert hygiene.line_problems("test_guard.py", rf"ValueError: {users}First Last\AppData\Local\x") == []
    assert hygiene.line_problems("test_guard.py", rf"cannot open '{users}someone\ref.wav'") == []
    # A real-looking name still fails, and so does anything that only starts like a placeholder.
    for name in ("alice", "Jane Doe", "First Lastname", "First Last Jr", "someone2", "someone else", "someones"):
        assert hygiene.line_problems("x.ps1", rf"$p = '{users}{name}\AppData'"), name


def test_this_tool_does_not_name_them_in_plain_text():
    text = (ROOT / "tools" / "hygiene.py").read_text(encoding="utf-8")
    assert not hygiene.AI_RE.search(text)


def test_known_commits_are_full_shas():
    known = hygiene.known_commits()
    assert all(len(s) == 40 and all(c in "0123456789abcdef" for c in s) for s in known)


# A name for every kind of file a trained voice can be in, wherever it is put.
WEIGHTS = ("app/sovits/t2s.onnx", "server/engines/mine/vits.onnx.data", "server/engines/mine/kafka_e8_s248.pth", "kafka-e10.ckpt",
           "x/model.safetensors", "x/VOICE.PTH", "x/a.pt", "x/pytorch_model.bin", "x/t2s.onnx_data", "x/t2s.onnx_data_1",
           "x/a.gguf", "x/ref.npz", "refs/fx/ge.f32", "server/engines/mine/voice.json", "voice.json")
NOT_WEIGHTS = ("piper/en_US-kafka-medium.onnx", "piper/en_US-kafka-medium.onnx.json", "app/sovits/src/voice.rs", "server/voices.json",
               "docs/R4_LUXTTS_ONNX.md", "refs/kafka_ref_short.wav", "tools/export_sovits_onnx.py")


def test_voice_models_fail_and_the_kits_own_passes():
    for path in WEIGHTS:
        assert hygiene.file_problems(path), path
    for path in NOT_WEIGHTS:
        assert hygiene.file_problems(path) == [], path


def test_git_ignores_the_same_files():
    def ignored(path):
        # --no-index: by the rules alone, though the kit's Piper voice is tracked.
        return subprocess.run(["git", "check-ignore", "-q", "--no-index", path], cwd=ROOT).returncode == 0

    if subprocess.run(["git", "rev-parse", "-q", "--git-dir"], cwd=ROOT, capture_output=True).returncode:
        pytest.skip("not a git checkout")
    for path in WEIGHTS:
        assert ignored(path) or path != path.lower(), path  # case matters to .gitignore on Linux
    for path in NOT_WEIGHTS:
        assert not ignored(path), path


def test_a_model_added_and_deleted_again_still_fails(tmp_path, monkeypatch):
    # What a pushed commit holds stays readable on GitHub after a later commit deletes it.
    def git(*args):
        who = ["-c", "user.name=TJX", "-c", "user.email=TJX@Ngage.com", "-c", "commit.gpgsign=false"]
        return subprocess.run(["git", *who, *args], cwd=tmp_path, check=True, capture_output=True, text=True).stdout.strip()

    git("init", "-q")
    (tmp_path / "a.txt").write_text("a")
    git("add", "-A")
    git("commit", "-qm", "one")
    base = git("rev-parse", "HEAD")
    (tmp_path / "my voice.pth").write_text("w")
    git("add", "-A")
    git("commit", "-qm", "two")
    git("rm", "-q", "my voice.pth")
    (tmp_path / "b.txt").write_text("b")
    git("add", "-A")
    git("commit", "-qm", "three")
    monkeypatch.setattr(hygiene, "ROOT", tmp_path)
    assert hygiene.added_files(base, "HEAD") == ["b.txt", "my voice.pth"]
    assert hygiene.main(["hygiene.py", base, "HEAD"]) == 1


def test_a_model_added_by_a_merge_itself_fails(tmp_path, monkeypatch):
    def git(*args):
        who = ["-c", "user.name=TJX", "-c", "user.email=TJX@Ngage.com", "-c", "commit.gpgsign=false"]
        return subprocess.run(["git", *who, *args], cwd=tmp_path, check=True, capture_output=True, text=True).stdout.strip()

    git("init", "-q", "-b", "base")
    for branch, name in (("base", "a.txt"), ("one", "b.txt"), ("two", "c.txt")):
        if branch != "base":
            git("checkout", "-q", "-b", branch, "base")
        (tmp_path / name).write_text(name)
        git("add", "-A")
        git("commit", "-qm", name)
    git("merge", "-q", "--no-commit", "--no-ff", "one")
    (tmp_path / "voice.json").write_text("{}")
    git("add", "-A")
    git("commit", "-qm", "merge")
    monkeypatch.setattr(hygiene, "ROOT", tmp_path)
    assert hygiene.main(["hygiene.py", "base", "HEAD"]) == 1

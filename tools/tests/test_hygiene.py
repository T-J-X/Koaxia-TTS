"""tools/hygiene.py: the commit identity, trailer and added-line rules."""

import importlib.util
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("hygiene", ROOT / "tools" / "hygiene.py")
hygiene = importlib.util.module_from_spec(spec)
spec.loader.exec_module(hygiene)

TJX = ("TJX", "TJX@Ngage.com")


def test_a_tjx_commit_passes():
    assert hygiene.commit_problems("a" * 40, TJX, TJX, "Models tab: fit badges\n") == []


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

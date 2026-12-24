"""No quoted string in a PowerShell script runs on past the end of its line (here-strings aside).

A quote dropped from a line (a `"` closing a string left out, or an apostrophe in a single-quoted string) makes
Windows PowerShell 5.1 read the rest of the file as a string and stop at a parse error far below it; nothing runs. This
finds it on Linux, in seconds, at the line where it happens. The tokenizer knows what the scripts use: '...' with ''
inside, "..." with backtick escapes, "" and $( ... ) subexpressions, # and <# #> comments, and @' '@ / @" "@
here-strings.
"""

from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = sorted(p for p in ROOT.rglob("*.ps1") if ".git" not in p.parts and "node_modules" not in p.parts)


def lines_with_an_open_string(src: str) -> list[int]:
    out, stack, depth = [], ["code"], [0]
    i, n, line = 0, len(src), 1
    while i < n:
        c, st = src[i], stack[-1]
        if c == "\n":
            if st in ("sq", "dq"):
                out.append(line)
            line += 1
        if st in ("code", "sub"):
            if c == "#":
                j = src.find("\n", i)
                i = n if j < 0 else j
                continue
            if src.startswith("<#", i):
                j = src.find("#>", i)
                line += src.count("\n", i, j)
                i = j + 2
                continue
            for opener, closer in (("@'", "\n'@"), ('@"', '\n"@')):
                if src.startswith(opener, i) and src[i + 2:i + 3] in ("\n", "\r"):
                    j = src.find(closer, i)
                    line += src.count("\n", i, j + 1)
                    i = j + 3
                    break
            else:
                if c == "`":
                    line += src[i + 1:i + 2] == "\n"
                    i += 2
                    continue
                if c in "'\"":
                    stack.append("sq" if c == "'" else "dq")
                elif st == "sub" and c == "(":
                    depth[-1] += 1
                elif st == "sub" and c == ")":
                    if depth[-1] == 0:
                        stack.pop()
                        depth.pop()
                    else:
                        depth[-1] -= 1
                i += 1
            continue
        if st == "sq":
            if c == "'":
                if src[i + 1:i + 2] == "'":
                    i += 2
                    continue
                stack.pop()
            i += 1
            continue
        # a double-quoted string
        if c == "`":
            line += src[i + 1:i + 2] == "\n"
            i += 2
            continue
        if c == '"':
            if src[i + 1:i + 2] == '"':
                i += 2
                continue
            stack.pop()
        elif src.startswith("$(", i):
            stack.append("sub")
            depth.append(0)
            i += 2
            continue
        i += 1
    return out


def test_the_tokenizer_finds_a_dropped_quote():
    # the string runs on from the line where the quote was dropped
    assert lines_with_an_open_string('$a = "one"\n$b = "two `"\n$c = 3\n')[0] == 2
    assert lines_with_an_open_string("Check 'the kit's folder' $true\n$x = 1\n")[0] == 1
    assert lines_with_an_open_string("$a = \"$(if ($x) { 'y' })\" # it's fine\n@'\nit's a here-string\n'@\n") == []


@pytest.mark.parametrize("path", SCRIPTS, ids=lambda p: str(p.relative_to(ROOT)))
def test_no_string_runs_past_its_line(path):
    src = path.read_bytes().decode("ascii", "replace").replace("\r\n", "\n")
    bad = lines_with_an_open_string(src)
    assert not bad, f"a quoted string is still open at the end of line {bad[0]}"

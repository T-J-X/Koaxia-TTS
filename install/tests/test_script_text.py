"""Every PowerShell script is plain ASCII with no byte-order mark, and reads .Count only from an array.

get-kafka.ps1 runs as `irm <raw url> | iex`: irm hands iex the text with a UTF-8 byte-order mark still at the
front, which turns the first line into an unknown command (a red error at the top of every update). Windows
PowerShell 5.1 also reads a .ps1 without a mark as the ANSI code page, so any other non-ASCII byte is garbled.
"""

import re
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = sorted(p for p in ROOT.rglob("*.ps1") if ".git" not in p.parts and "node_modules" not in p.parts)


def test_the_scripts_are_found():
    names = {p.name for p in SCRIPTS}
    assert {"get-kafka.ps1", "install.ps1", "helper-ui.ps1", "common.ps1"} <= names


@pytest.mark.parametrize("path", SCRIPTS, ids=lambda p: str(p.relative_to(ROOT)))
def test_script_is_ascii_without_a_byte_order_mark(path):
    data = path.read_bytes()
    assert not data.startswith(b"\xef\xbb\xbf"), "starts with a UTF-8 byte-order mark"
    bad = [i for i, b in enumerate(data) if b > 127]
    assert not bad, f"{len(bad)} non-ASCII bytes, the first at byte {bad[0]}"


def _checked_parameters(code):
    """The script's own parameters that have a Validate... attribute (its first param block, before any function)."""
    head = re.split(r"(?im)^\s*function\s", code)[0]
    m = re.search(r"(?im)^\s*param\s*\(", head)
    if not m:
        return set()
    depth, end = 1, m.end()
    while depth and end < len(head):
        depth += {"(": 1, ")": -1}.get(head[end], 0)
        end += 1
    return {n.lower() for n in re.findall(r"(?i)\[Validate\w+\([^\]]*\)\]\s*(?:\[[^\]]+\]\s*)*\$(\w+)", head[m.end():end])}


@pytest.mark.parametrize("path", SCRIPTS, ids=lambda p: str(p.relative_to(ROOT)))
def test_no_script_reuses_the_name_of_a_checked_parameter(path):
    """PowerShell names ignore case and a parameter keeps its checks: in a script with [ValidateSet('ps', 'rust')]$Engine,
    $engine = <a folder> stops the script. Only a run shows it, and the Windows checks run only in CI."""
    code = "\n".join(line.split(" #", 1)[0] for line in path.read_bytes().decode("ascii", "replace").splitlines()
                     if not line.lstrip().startswith("#"))
    names = _checked_parameters(re.sub(r"(?s)<#.*?#>", "", code))
    for name in names:
        # at the script's own level: in a function the same name is a variable of its own
        body = re.sub(r"(?ims)^function\s.*?^\}", "", code)
        reused = re.findall(rf"(?im)^\s*\${name}\s*=[^=].*$|foreach\s*\(\s*\${name}\s+in\b.*$", body)
        assert not reused, f"${name}: {reused[:3]}"


def test_the_name_check_sees_one():
    code = "param(\n    [ValidateSet('ps', 'rust')][string]$Engine = 'ps',\n    [string]$Exe\n)\n"
    assert _checked_parameters(code) == {"engine"}


FILE_COMMAND = re.compile(r"(?<![\w-])(Test-Path|Get-Content|Set-Content|Add-Content|Get-ChildItem|Get-Item|Remove-Item|Copy-Item|Move-Item|Rename-Item|"
                          r"Resolve-Path|Get-FileHash|Get-Acl|Set-Acl|Unblock-File)\b([^|;{}\n]*)")
# Registry keys, variables and certificates (this kit's names, no player's), and a command that gets its files from a pipe
NOT_A_FILE = re.compile(r"""\s*(?:-Path\s+)?["']?(?:-(?!Path\b)\w|HKLM:|HKCU:|Env:|\$(?:SettingsKey|UserSettingsKey|VoicesTokens|token|store)\b)|\s*$""")


@pytest.mark.parametrize("path", [p for p in SCRIPTS if p.parent in (ROOT, ROOT / "install")], ids=lambda p: str(p.relative_to(ROOT)))
def test_no_file_command_reads_a_folders_name_as_a_pattern(path):
    """Without -LiteralPath, [ and ] in a folder's name are a pattern: the command finds nothing there, and says nothing."""
    code = "\n".join(line.split(" #", 1)[0] for line in path.read_bytes().decode("ascii").replace("\r\n", "\n").splitlines()
                     if not line.lstrip().startswith("#"))
    code = re.sub(r"(?ms)^function (?:Confirm-Key|Get-RegValue)\b.*?^}", "", re.sub(r"(?s)<#.*?#>", "", code))   # registry keys
    plain = [m.group(0).strip() for m in FILE_COMMAND.finditer(code) if "-LiteralPath" not in m.group(2) and not NOT_A_FILE.match(m.group(2))]
    assert not plain, plain


def _array_functions(texts):
    """Script functions that return an array: return @(...), or a body that is one @(...) or ,(...)."""
    found = set()
    for t in texts.values():
        for m in re.finditer(r"(?im)^\s*function\s+([\w-]+)[^{]*\{", t):
            body = t[m.end(): m.end() + 1500]
            nxt = re.search(r"(?im)^\s*function\s", body)
            body = body[: nxt.start()] if nxt else body
            if re.search(r"return\s+@\(|^\s*,\s*@?\(|^\s*@\(", body, re.M):
                found.add(m.group(1).lower())
    return found


MANY = r"(Get-ChildItem|Get-Process|Get-CimInstance|Get-WmiObject|Where-Object|Select-String|Get-ItemProperty)\b"


def test_count_is_read_only_from_an_array():
    """PowerShell unrolls what a function or pipeline outputs (none -> $null, one -> the bare item), and Windows
    PowerShell 5.1 under Set-StrictMode -Version 2 then throws "The property 'Count' cannot be found" (that broke
    Stop-VoiceStudio with none or one Voice Studio open). Wrap such a result in @() before reading .Count/.Length."""
    texts = {str(p.relative_to(ROOT)): p.read_bytes().decode("ascii", "replace").replace("\r\n", "\n") for p in SCRIPTS}
    arrays = _array_functions(texts)
    bad = []
    for name, text in texts.items():
        lines = text.split("\n")
        for i, line in enumerate(lines):
            code = line.split("#", 1)[0]
            m = re.match(r"\s*\$(\w+)\s*=\s*(?!@\(|,|\[)(.*)$", code)
            if m:
                var, rhs = m.group(1), m.group(2)
                first = re.match(r"([A-Za-z]+-\w+)\b", rhs)
                unrolled = (first and first.group(1).lower() in arrays) or (
                    re.match(r"[A-Z][a-z]+-[A-Z]\w+", rhs) and ("|" in rhs or re.match(MANY, rhs)))
                if unrolled:
                    for j in range(i + 1, min(i + 40, len(lines))):
                        if re.search(rf"\${var}\s*=(?!=)", lines[j]):
                            break
                        if re.search(rf"\${var}\.(Count|Length)\b", lines[j]):
                            bad.append(f"{name}:{i + 1}: ${var} = {rhs.strip()[:50]} is not wrapped in @(), "
                                       f"then .Count at line {j + 1}")
                            break
            for c in re.finditer(r"(?<![@\w])\(\s*([A-Za-z]+-\w+)\b[^()]*\)\.Count\b", code):
                if c.group(1).lower() in arrays or re.match(MANY, c.group(1)):
                    bad.append(f"{name}:{i + 1}: ({c.group(1)} ...).Count: write @({c.group(1)} ...).Count")
    assert not bad, "\n".join(bad)


SHOWN = [ROOT / "get-kafka.ps1"] + sorted((ROOT / "install").glob("*.ps1"))


@pytest.mark.parametrize("path", SHOWN, ids=lambda p: str(p.relative_to(ROOT)))
def test_what_the_player_sees_never_says_voice_studio(path):
    """The app is True Kafka TTS. "Voice Studio" may stay in comments, function names and the names of old
    shortcuts the installer removes, but never in a string or a XAML value a player can see."""
    found = []
    for n, line in enumerate(path.read_text(encoding="ascii").splitlines(), 1):
        code = line.split("#", 1)[0] if not line.lstrip().startswith("<") else line
        if line.lstrip().startswith(("#", "<!--")):
            continue
        for text in re.findall(r"""'([^']*)'|"([^"]*)\"""", code):
            shown = "".join(text)
            if "Voice Studio" in shown and not shown.endswith(".lnk"):
                found.append(f"line {n}: {shown.strip()[:80]}")
    assert not found, "\n".join(found)


def test_the_installer_never_waits_for_an_answer_nobody_can_give():
    """The installer window runs install.ps1 with no console: a Read-Host there would wait for ever. (It did, when World
    of Warcraft was open.) Each one is behind Test-InteractiveConsole, itself or through $interactiveInstall."""
    src = (ROOT / "install" / "install.ps1").read_bytes().decode("ascii").replace("\r\n", "\n")
    assert "$interactiveInstall = (Test-InteractiveConsole) -and (-not $Yes)" in src
    asks = [m.start() for m in re.finditer(r"Read-(Host|GlitchChoice)\b", src)]
    wow = src.index("while (Test-WowRunning) {")
    guard = src.index("if (-not (Test-InteractiveConsole)) { throw 'World of Warcraft is running", wow)
    assert wow < guard < asks[0]
    blocks = []   # each "if ($interactiveInstall) {" up to the line that closes it
    for m in re.finditer(r"^( *)if \(\$interactiveInstall\) \{$", src, re.M):
        blocks.append((m.start(), src.index(f"\n{m.group(1)}}}\n", m.end())))
    assert blocks and all(any(a < at < b for a, b in blocks) for at in asks[1:])

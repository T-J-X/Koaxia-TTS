"""One version rule for every screen: the tray (kafka_tray.py), Voice Studio and the installer (common.ps1)
and the one-line installer (get-kafka.ps1, which keeps its own copy).

A release tag kit-v0.12.2 reads "Alpha 0.12.2"; the first kits, kit-v1 .. kit-v11, count as 0.1.0 ..
0.11.0 and sort below it. The installed version comes from the install folder's kit-version.txt first;
%LOCALAPPDATA%/KafkaKit/installed.txt is only get-kafka.ps1's note and lags behind an update.

The PowerShell side runs through install/tests/version_checks.ps1 when PowerShell is on PATH (Windows
PowerShell 5.1, else pwsh); otherwise those tests are skipped and the Python side is still checked here.
"""

from __future__ import annotations

import importlib.util
import json
import re
import shutil
import subprocess
from pathlib import Path

import pytest

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("kafka_tray", HERE.parent / "kafka_tray.py")
tray = importlib.util.module_from_spec(spec)
spec.loader.exec_module(tray)

# tag -> (version, what the tray and Voice Studio show)
TABLE = {
    "kit-v0.12.2": ((0, 12, 2), "Alpha 0.12.2"),
    "kit-v11": ((0, 11, 0), "Alpha 0.11.0"),
    "kit-v10": ((0, 10, 0), "Alpha 0.10.0"),
    "kit-v9": ((0, 9, 0), "Alpha 0.9.0"),
    "kit-v1": ((0, 1, 0), "Alpha 0.1.0"),
    "v0.12.0 (abc1234)": ((0, 12, 0), "Alpha 0.12.0"),
    "kit-v0.12.2 (1a2b3c4)": ((0, 12, 2), "Alpha 0.12.2"),
    "kit-v0.12": ((0, 12, 0), "Alpha 0.12.0"),
    "KIT-V0.12.2": ((0, 12, 2), "Alpha 0.12.2"),
    "kit-v0.12.3-rc1": ((0, 12, 3), "Alpha 0.12.3"),
    "  kit-v0.12.2  ": ((0, 12, 2), "Alpha 0.12.2"),
    "KafkaTTS_v11": ((0, 11, 0), "Alpha 0.11.0"),
    # Beta 0.X.Y is tagged 0.(X times 100).Y
    "kit-v0.100.0": ((0, 100, 0), "Beta 0.1.0"),
    "kit-v0.100.1": ((0, 100, 1), "Beta 0.1.1"),
    "kit-v0.200.0": ((0, 200, 0), "Beta 0.2.0"),
    "v0.100.0 (abc1234)": ((0, 100, 0), "Beta 0.1.0"),
    "kit-v0.1000.2": ((0, 1000, 2), "Beta 0.10.2"),
    "kit-v0.99.0": ((0, 99, 0), "Alpha 0.99.0"),
    "kit-v0.150.0": ((0, 150, 0), "Alpha 0.150.0"),
    "kit-v1.0.0": ((1, 0, 0), "1.0.0"),
    "kit-v2.3": ((2, 3, 0), "2.3.0"),
    "kit-v1234567": ((0, 123456, 0), "Alpha 0.123456.0"),
    "kit-vT1": ((0, 0, 0), ""),
    "dev": ((0, 0, 0), ""),
    "from the repository": ((0, 0, 0), ""),
    "nav7": ((0, 0, 0), ""),
    "": ((0, 0, 0), ""),
}


def ready(tag, prerelease=False, published="2026-01-01T00:00:00Z", draft=False, kit_json=True):
    assets = [{"name": f"{tag}.zip.001"}] + ([{"name": "kit.json"}] if kit_json else [])
    return {"tag_name": tag, "draft": draft, "prerelease": prerelease, "published_at": published, "assets": assets}


# (releases, installed tag, channel): the update the tray and Voice Studio offer must be the same.
UPDATE_CASES = [
    ([ready("kit-v11"), ready("kit-v0.12.2", prerelease=True)], "kit-v9", "alpha"),
    ([ready("kit-v11"), ready("kit-v0.12.2", prerelease=True)], "kit-v9", "stable"),
    ([ready("kit-v11"), ready("kit-v0.12.2", prerelease=True)], "kit-v11", "stable"),
    ([ready("kit-v11"), ready("kit-v0.12.2")], "kit-v0.12.2", "alpha"),
    ([ready("kit-v11"), ready("kit-v0.12.2")], "v0.12.0 (abc1234)", "alpha"),
    # The newest version wins, not the newest upload; kit.json must be there; drafts never count.
    ([ready("kit-v0.12.2", published="2026-03-01T00:00:00Z"), ready("kit-v11", published="2026-06-01T00:00:00Z"),
      ready("kit-v0.12.3", kit_json=False), ready("kit-v0.13.0", draft=True)], "kit-v9", "alpha"),
    # Two tags of the same version: the later upload wins.
    ([ready("kit-v0.11.0", published="2026-02-01T00:00:00Z"), ready("kit-v11", published="2026-01-01T00:00:00Z")], "", "alpha"),
    ([ready("kit-v11", published="2026-03-01T00:00:00Z"), ready("kit-v0.11.0", published="2026-01-01T00:00:00Z")], "", "alpha"),
    # Nothing installed, or nothing readable: the newest kit.
    ([ready("kit-v9"), ready("kit-v0.12.2")], "", "alpha"),
    ([ready("kit-v9"), ready("kit-v0.12.2")], "dev", "alpha"),
    # Test kits with no version: any other tag is an update, the same one is not.
    ([ready("kit-vT2")], "kit-vT1", "alpha"),
    ([ready("kit-vT2")], "kit-vT2", "alpha"),
    ([ready("kit-vT2")], "kit-v11", "alpha"),
    ([ready("Kit-v0.12.2"), ready("other-v0.20.0")], "kit-v11", "alpha"),
    ([], "kit-v11", "alpha"),
    # The first Beta is above every Alpha, a later Alpha is not offered over it, and 1.0.0 is above both.
    ([ready("kit-v0.13.7", prerelease=True), ready("kit-v0.100.0", prerelease=True)], "kit-v0.13.6", "alpha"),
    ([ready("kit-v0.14.0", prerelease=True), ready("kit-v0.100.0", prerelease=True)], "kit-v0.100.0", "alpha"),
    ([ready("kit-v0.100.1", prerelease=True), ready("kit-v1.0.0")], "kit-v0.100.0", "alpha"),
]


def install_case(root: Path, name: str, kit_version, note):
    """An install folder and a LOCALAPPDATA, with kit-version.txt and installed.txt as given (None: no file)."""
    app, appdata = root / name / "app", root / name / "appdata"
    (appdata / "KafkaKit").mkdir(parents=True)
    app.mkdir(parents=True)
    if kit_version is not None:
        (app / "kit-version.txt").write_bytes(kit_version.encode("utf-8"))
    if note is not None:
        (appdata / "KafkaKit" / "installed.txt").write_bytes(note.encode("utf-8"))
    return app, appdata


# (kit-version.txt, installed.txt, what is installed)
INSTALL_CASES = [
    ("kit-v0.12.2\n", "kit-v9\n", "kit-v0.12.2"),           # the stale note (UI showed V9 with v11 installed)
    ("v0.12.0 (abc1234)\r\n", "kit-v11\r\n", "v0.12.0 (abc1234)"),
    ("﻿kit-v0.12.2\r\n", "kit-v11", "kit-v0.12.2"),      # Set-Content -Encoding UTF8 in Windows PowerShell 5.1
    (None, "kit-v11\n", "kit-v11"),
    ("  \n", "kit-v9\n", "kit-v9"),
    (None, None, ""),
]


def test_python_reads_the_table():
    for tag, (ver, shown) in TABLE.items():
        assert tray.parse_kit_version(tag) == ver, tag
        assert tray.format_kit_version(tag) == shown, tag


def test_legacy_kits_sort_below_alpha_0_12():
    tags = ["kit-v0.12.2", "kit-v9", "kit-v11", "kit-v10", "kit-v0.12.0"]
    assert sorted(tags, key=tray.parse_kit_version) == ["kit-v9", "kit-v10", "kit-v11", "kit-v0.12.0", "kit-v0.12.2"]
    for legacy in ("kit-v9", "kit-v10", "kit-v11"):
        assert tray.parse_kit_version(legacy) < tray.parse_kit_version("kit-v0.12.2")


def test_python_installed_version_prefers_kit_version_txt(tmp_path):
    for i, (kit_version, note, want) in enumerate(INSTALL_CASES):
        app, appdata = install_case(tmp_path, f"case{i}", kit_version, note)
        assert tray.installed_kit_version(app, local_appdata=appdata) == want, (kit_version, note)
    app, appdata = install_case(tmp_path, "stale", "kit-v0.12.2\n", "kit-v9\n")
    assert tray.format_kit_version(tray.installed_kit_version(app, local_appdata=appdata)) == "Alpha 0.12.2"


def test_python_update_choices():
    want = ["kit-v0.12.2", "kit-v11", None, None, "kit-v0.12.2", "kit-v0.12.2", "kit-v0.11.0", "kit-v11",
            "kit-v0.12.2", "kit-v0.12.2", "kit-vT2", None, None, "Kit-v0.12.2", None,
            "kit-v0.100.0", None, "kit-v1.0.0"]
    got = [tray.find_ready_release(rels, inst, channel=ch) for rels, inst, ch in UPDATE_CASES]
    assert got == want


def powershell() -> str | None:
    # Windows PowerShell 5.1 first: it is what the app runs on. PowerShell 7 (pwsh) elsewhere.
    return shutil.which("powershell") or shutil.which("pwsh")


@pytest.fixture(scope="module")
def ps_answers(tmp_path_factory):
    exe = powershell()
    if exe is None:
        pytest.skip("no PowerShell on PATH")
    root = tmp_path_factory.mktemp("version_rule")
    installed = []
    for i, (kit_version, note, _want) in enumerate(INSTALL_CASES):
        app, appdata = install_case(root, f"case{i}", kit_version, note)
        installed.append({"install_dir": str(app), "local_appdata": str(appdata)})
    cases = {"tags": list(TABLE), "installed": installed,
             "updates": [{"releases": rels, "installed": inst, "channel": ch} for rels, inst, ch in UPDATE_CASES]}
    cases_file, out_file = root / "cases.json", root / "answers.json"
    cases_file.write_text(json.dumps(cases), encoding="utf-8")
    proc = subprocess.run([exe, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File",
                           str(HERE / "version_checks.ps1"), "-CasesFile", str(cases_file), "-OutFile", str(out_file)],
                          capture_output=True, text=True, timeout=300)
    assert proc.returncode == 0, proc.stdout + proc.stderr
    return json.loads(out_file.read_text(encoding="utf-8-sig"))


def test_powershell_and_python_read_every_tag_alike(ps_answers):
    tags = ps_answers["tags"]
    assert [t["tag"] for t in tags] == list(TABLE)
    for row in tags:
        tag = row["tag"]
        ver = ".".join(str(n) for n in tray.parse_kit_version(tag))
        shown = tray.format_kit_version(tag)
        assert row["common_version"] == ver, tag
        assert row["getkafka_version"] == ver, tag
        assert row["common_format"] == shown, tag
        # get-kafka.ps1 shows a tag with no version as it is, where the tray shows nothing.
        assert row["getkafka_name"] == (shown or tag), tag


def test_powershell_and_python_agree_on_what_is_installed(ps_answers):
    for (kit_version, note, want), row in zip(INSTALL_CASES, ps_answers["installed"]):
        assert row["common"] == want, (kit_version, note, row)
        assert row["getkafka"] == want, (kit_version, note, row)


def test_select_kit_update_and_find_ready_release_agree(ps_answers):
    python = [tray.find_ready_release(rels, inst, channel=ch) for rels, inst, ch in UPDATE_CASES]
    assert ps_answers["updates"] == python


# The Rust app (app/core) reads the same cases from one JSON file; it must say what these tables say.
VECTORS = HERE.parents[1] / "app" / "core" / "tests" / "version_vectors.json"


def test_rust_vectors_match_these_tables():
    data = json.loads(VECTORS.read_text(encoding="utf-8"))
    assert [(row["tag"], tuple(row["version"]), row["shown"]) for row in data["tags"]] == \
        [(tag, ver, shown) for tag, (ver, shown) in TABLE.items()]
    assert [(row["releases"], row["installed"], row["channel"]) for row in data["updates"]] == \
        [(rels, inst, ch) for rels, inst, ch in UPDATE_CASES]
    for row in data["updates"]:
        assert row["want"] == tray.find_ready_release(row["releases"], row["installed"], channel=row["channel"])
    assert [(row["kit_version"], row["note"], row["want"]) for row in data["installed"]] == INSTALL_CASES


def test_the_apps_page_names_a_ready_update_alike():
    # The page has only the tag of an update that is ready; update.js names it, an Alpha by its number alone.
    node = shutil.which("node")
    if node is None:
        pytest.skip("no node on PATH")
    text = (HERE.parents[1] / "app" / "ui" / "js" / "update.js").read_text(encoding="utf-8")
    rule = re.search(r"^const versionOf = .*?;$", text, re.M | re.S).group(0)
    tags = [t for t in TABLE if re.fullmatch(r"kit-v\d+\.\d+\.\d+", t)]   # what the release workflow makes
    code = f"{rule}\nconsole.log(JSON.stringify({json.dumps(tags)}.map(versionOf)))"
    said = json.loads(subprocess.run([node, "-e", code], capture_output=True, text=True, timeout=60, check=True).stdout)
    assert said == [TABLE[t][1].removeprefix("Alpha ") for t in tags]
    assert "Beta 0.1.0" in said

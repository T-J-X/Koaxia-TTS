"""Tests of tools/kit.py and tools/make_kit.sh with tiny stand-ins for the big inputs.

A fake repository (the files the verifier looks at, with the fixes' markers), a fake offline
folder (empty python.exe, a file named like every wheel) and a fake app exe (just a PE header) go
through make_kit.sh; the verifier must pass the result, and fail it once it is damaged. The real
build (kit.yml) uses the real inputs.
"""

from __future__ import annotations

import hashlib
import os
import shutil
import struct
import subprocess
import sys
import zipfile
from pathlib import Path

import pytest

TOOLS = Path(__file__).resolve().parent.parent
REPO = TOOLS.parent
sys.path.insert(0, str(TOOLS))
import kit  # noqa: E402
from test_hygiene import WEIGHTS  # noqa: E402

KIT_NAME = "KafkaTTS_vT"

FAKE_REPO_FILES = {
    "READ ME FIRST.txt": "read me",
    "install/Install.cmd": "@echo off",
    "install/install.ps1": "$checks = Get-VoiceChecks\n",
    "install/installer-ui.ps1": "# wpf ui",
    "install/doctor.ps1": "Get-VoiceChecks | Show\n$x = 'print(1)'\n",
    "install/common.ps1": "# Stopping the task ends the server a moment later: it may be gone by now\n",
    "install/test-voice.ps1": "# test",
    "install/uninstall.ps1": "# uninstall",
    "install/kafka_tray.py": "# tray",
    "install/tray-helper.ps1": "# helper",
    "install/tutorial.html": "<html>tutorial</html>",
    "install/assets/tjx_logo.png": b"\x89PNG",
    "install/assets/kafka_hero.png": b"\x89PNG",
    "install/assets/kafka_avatar.png": b"\x89PNG",
    "install/tests/installer_checks.ps1": "# not shipped",
    "server/kafka_server.py": "console = 'server_console.log'\n",
    "server/kafkatts/httpd.py": "self.restarts_file = None\ndef _exit_later(): pass\n",
    "server/kafkatts/piper_voice.py": "# speaks with Piper on the CPU\n",
    "server/tests/test_x.py": "# not shipped",
    "server/lexicon.txt": "<YourName> = how to say it\n",
    "refs/kafka_ref_clean.wav": "RIFF",
    "refs/kafka_ref_clean.txt": "Before I joined the Stellaron Hunters, the nature of my work meant ...\n",
    "refs/kafka_ref_short.wav": "RIFF",
    "refs/kafka_ref_short.txt": "Before I joined the Stellaron Hunters, the nature of my work\n",
    "piper/en_US-kafka-medium.onnx": "onnx",
    "piper/en_US-kafka-medium.onnx.json": "{}",
    "outputs/sample.txt": "sample",
}


def write(path: Path, text: str | bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(text, bytes):
        path.write_bytes(text)
    else:
        path.write_text(text)


def fake_pe(machine: int = 0x8664) -> bytes:
    """The head of a Windows PE file: "MZ", e_lfanew at 0x3C pointing at "PE\\0\\0", then the machine."""
    head = bytearray(0x40)
    head[:2] = b"MZ"
    struct.pack_into("<I", head, 0x3C, 0x40)
    return bytes(head) + b"PE\0\0" + struct.pack("<H", machine) + b"\0" * 18


def fake_inputs(base: Path) -> tuple[Path, Path]:
    """An offline folder and a model folder shaped like the real ones, with tiny files."""
    offline, model = base / "offline", base / "model"
    for name in kit.PYTHON_FILES:
        write(offline / "python" / name, b"MZ")
    for path in kit.read_kit_files():
        if path.startswith("wheels/"):
            write(offline / path, b"PK")
        elif path.startswith(kit.MODEL_DIR + "/"):
            write(model / path[len(kit.MODEL_DIR) + 1:], "{}")
    write(offline / "vc_redist.x64.exe", b"MZ" + b"\0" * 100)
    shutil.copyfile(kit.LOCK, offline / "locked.txt")
    write(base / "app-exe" / "Koaxia TTS.exe", fake_pe())
    for name in kit.RUNTIME_FILES:
        write(offline / "runtime" / name, name)
    return offline, model


def make_kit(repo: Path, offline: Path, model: Path, out: Path, app: bool = True, runtime: bool = True, **run) -> Path:
    """make_kit.sh with the stand-ins; the app exe is the one fake_inputs wrote next to offline/."""
    env = dict(os.environ, KIT_NAME=KIT_NAME, KIT_VERSION="test")
    exe = ["--app", str(offline.parent / "app-exe" / "Koaxia TTS.exe")] if app else []
    exe += ["--runtime", str(offline / "runtime")] if runtime else []
    subprocess.run(["bash", str(repo / "tools" / "make_kit.sh"), "--with-model", str(model),
                    "--offline", str(offline), *exe, str(out)], check=True, env=env, cwd=repo, **run)
    return out


@pytest.fixture(scope="module")
def stand_ins(tmp_path_factory) -> tuple[Path, Path, Path]:
    """A fake repository, offline folder and model folder."""
    base = tmp_path_factory.mktemp("kit")
    repo = base / "repo"
    for rel, text in FAKE_REPO_FILES.items():
        write(repo / rel, text)
    dll = b"MZ fake bridge"
    write(repo / "bridge/dist/kafka_sapi.dll", dll)
    write(repo / "bridge/dist/kafka_sapi.dll.sha256", hashlib.sha256(dll).hexdigest() + "  kafka_sapi.dll\n")
    write(repo / "tools/make_kit.sh", (TOOLS / "make_kit.sh").read_text())
    offline, model = fake_inputs(base)
    return repo, offline, model


@pytest.fixture(scope="module")
def built(stand_ins) -> Path:
    repo, offline, model = stand_ins
    return make_kit(repo, offline, model, repo.parent / "kit.zip")


def failed(zip_path: Path, **kw) -> list[str]:
    return kit.verify_zip(zip_path, KIT_NAME, input_hashes=kw.pop("input_hashes", False), **kw).failed


def rewrite(src: Path, dst: Path, replace: dict[str, bytes] | None = None, drop: set[str] = frozenset(),
            add: dict[str, bytes] | None = None) -> Path:
    """A copy of the zip with members replaced, dropped or added (the manifest left as it was)."""
    with zipfile.ZipFile(src) as zin, zipfile.ZipFile(dst, "w") as zout:
        for info in zin.infolist():
            rel = info.filename[len(KIT_NAME) + 1:]
            if rel in drop:
                continue
            data = (replace or {}).get(rel, zin.read(info))
            zout.writestr(info, data)
        for rel, data in (add or {}).items():
            zout.writestr(f"{KIT_NAME}/{rel}", data)
    return dst


def test_built_kit_passes(built):
    checks = kit.verify_zip(built, KIT_NAME, input_hashes=False)
    checks.print()
    assert checks.failed == []
    with zipfile.ZipFile(built) as z:
        names = z.namelist()
    assert f"{KIT_NAME}/piper/en_US-kafka-medium.onnx" in names
    assert f"{KIT_NAME}/{kit.APP_EXE}" in names
    assert not any("/tests/" in n for n in names)


def test_fake_wheels_are_not_kit_v3s(built):
    assert "wheels are kit v3's, by SHA-256" in failed(built, input_hashes=True)


def test_a_damaged_byte_fails_the_crc(built, tmp_path):
    bad = tmp_path / "bad.zip"
    shutil.copyfile(built, bad)
    with zipfile.ZipFile(bad) as z:
        info = z.getinfo(f"{KIT_NAME}/install/install.ps1")
    with open(bad, "r+b") as f:
        f.seek(info.header_offset + 26)
        name_len, extra_len = struct.unpack("<HH", f.read(4))
        f.seek(info.header_offset + 30 + name_len + extra_len)
        byte = f.read(1)
        f.seek(-1, 1)
        f.write(bytes([byte[0] ^ 0xFF]))
    assert "every file's CRC is right" in failed(bad)


def test_manifest_mismatches_fail(built, tmp_path):
    extra = rewrite(built, tmp_path / "extra.zip", add={"wheels/stray.txt": b"x"})
    assert "kit-manifest.txt matches the zip, both ways" in failed(extra)
    gone = rewrite(built, tmp_path / "gone.zip", drop={"outputs/sample.txt"})
    assert "kit-manifest.txt matches the zip, both ways" in failed(gone)
    resized = rewrite(built, tmp_path / "resized.zip", replace={"outputs/sample.txt": b"longer sample"})
    assert "kit-manifest.txt matches the zip, both ways" in failed(resized)


def test_missing_layout_and_markers_fail(built, tmp_path):
    no_tray = rewrite(built, tmp_path / "no_tray.zip", drop={"install/kafka_tray.py"})
    assert "layout: every required file is there" in failed(no_tray)
    old = rewrite(built, tmp_path / "old.zip", replace={
        "install/install.ps1": b"# no checks",
        "install/common.ps1": b"Invoke-CimMethod",
        "install/doctor.ps1": b"$out = & python -c 'print(\"x\")'\nGet-VoiceChecks",
        "server/kafka_server.py": b"print('hi')",
        "server/kafkatts/httpd.py": b"pass",
        "server/kafkatts/piper_voice.py": b"pass",
    })
    f = failed(old)
    for fix in ("fix 2", "fix 4", "fix 5", "fix 6", "fix 7", "Piper fallback"):
        assert any(name.startswith(fix) for name in f), (fix, f)
    unpinned = rewrite(built, tmp_path / "unpinned.zip", replace={
        "wheels/requirements-lock.txt": kit.LOCK.read_text().replace("torch==2.10.0+cu128", "torch==2.11.0").encode()})
    f = failed(unpinned)
    assert any(name.startswith("fix 3") for name in f)
    assert "every lock entry has its wheel, and no stray wheels" in f


def test_the_kit_carries_both_reference_clips(built, tmp_path):
    """Qwen3-TTS clones from the 9.5 s clip, LuxTTS from the 4.75 s one: a kit without either fails."""
    with zipfile.ZipFile(built) as z:
        names = z.namelist()
    for rel in ("refs/kafka_ref_clean.wav", "refs/kafka_ref_clean.txt", "refs/kafka_ref_short.wav",
                "refs/kafka_ref_short.txt"):
        assert f"{KIT_NAME}/{rel}" in names, rel
        gone = rewrite(built, tmp_path / "gone.zip", drop={rel})
        assert "layout: every required file is there" in failed(gone), rel


def test_a_kit_without_the_app_fails(stand_ins, tmp_path, capfd):
    repo, offline, model = stand_ins
    no_app = make_kit(repo, offline, model, tmp_path / "no_app.zip", app=False)
    assert "warning: no --app" in capfd.readouterr().err
    f = failed(no_app)
    assert "layout: every required file is there" in f
    assert "the app is a 64-bit Windows exe" in f


def test_the_runtime_lies_beside_the_app(stand_ins, built, tmp_path, capfd):
    """`app/shell/src/sovits.rs` looks for it nowhere else, and only the pinned files are let through."""
    repo, offline, model = stand_ins
    with zipfile.ZipFile(built) as z:
        for name in kit.RUNTIME_FILES:
            assert z.read(f"{KIT_NAME}/app/{name}") == name.encode()
    pinned = "ONNX Runtime, DirectML and their licences are the pinned ones"
    assert pinned in failed(built, input_hashes=True)
    known = {f"app/{name}": (hashlib.sha256(name.encode()).hexdigest(), len(name)) for name in kit.RUNTIME_FILES}
    assert pinned not in failed(built, input_hashes=True, kit_files=known)
    without = make_kit(repo, offline, model, tmp_path / "without.zip", runtime=False)
    assert "warning: no --runtime" in capfd.readouterr().err
    assert "layout: every required file is there" in failed(without)


def test_the_small_update_has_the_runtime_too():
    steps = (REPO / ".github/workflows/kit.yml").read_text()
    update = steps[steps.index('UPD="$WORK'):steps.index("KafkaTTS_update.zip.sha256")]
    assert 'python tools/kit.py runtime --out "$UPD/app"' in update
    assert '--runtime "$WORK/inputs/runtime"' in steps


def test_the_runtime_is_checked_before_a_kit_gets_it(tmp_path):
    for name in kit.RUNTIME_FILES:
        write(tmp_path / name, name)
    known = {f"app/{name}": (hashlib.sha256(name.encode()).hexdigest(), len(name)) for name in kit.RUNTIME_FILES}
    assert kit.runtime_files(tmp_path, known) == []   # what is there and right is not downloaded again


def test_the_version_of_a_windows_program():
    def says(version: str) -> bytes:
        return b"MZ" + "FileVersion\0\0".encode("utf-16-le") + version.encode("utf-16-le") + b"\0\0"
    assert kit.file_version(says("14.44.35211.0")) == (14, 44, 35211, 0) > kit.VC_RUNTIME_MIN
    assert kit.file_version(says("14.38.33130.0")) < kit.VC_RUNTIME_MIN
    assert kit.file_version(b"MZ") == () < kit.VC_RUNTIME_MIN


def test_an_app_that_is_not_a_64_bit_exe_fails(built, tmp_path):
    assert kit.pe_machine(fake_pe()) == 0x8664
    for name, data in (("text", b"not an exe at all"), ("mz_only", b"MZ" + b"\0" * 100),
                       ("x86", fake_pe(0x014C)), ("arm64", fake_pe(0xAA64))):
        bad = rewrite(built, tmp_path / f"{name}.zip", replace={kit.APP_EXE: data})
        assert "the app is a 64-bit Windows exe" in failed(bad), name


def test_junk_folders_fail(built, tmp_path):
    junk = rewrite(built, tmp_path / "junk.zip", add={"server/kafkatts/__pycache__/httpd.cpython-312.pyc": b"x"})
    assert "no tests or __pycache__ folders" in failed(junk)


@pytest.mark.parametrize("stray", ["server/engines/mine/t2s.onnx", "server/engines/mine/voice.json", "refs/mine_e8.pth",
                                   "outputs/mine-e10.ckpt", "server/lexicon.safetensors", "piper/en_GB-mine.onnx"])
def test_someones_own_voice_stops_the_kit(stand_ins, built, tmp_path, stray):
    repo, offline, model = stand_ins
    write(repo / stray, "weights")
    try:
        with pytest.raises(subprocess.CalledProcessError) as stopped:
            make_kit(repo, offline, model, tmp_path / "kit.zip", capture_output=True, text=True)
        assert stray in stopped.value.stderr and not (tmp_path / "kit.zip").exists()
    finally:
        (repo / stray).unlink()
    # And in a finished kit, however it was made.
    data = {"kit-manifest.txt": zipfile.ZipFile(built).read(f"{KIT_NAME}/kit-manifest.txt") + f"7 {stray}\n".encode()}
    packed = rewrite(built, tmp_path / "packed.zip", replace=data, add={stray: b"weights"})
    assert failed(packed) == ["no voice models or voices but the kit's own"]


def test_every_kind_of_voice_file_stops_the_kit(stand_ins, tmp_path):
    # make_kit.sh has its own copy of the list: the names of test_hygiene.py, all at once.
    repo, offline, model = stand_ins
    names = [f"server/engines/mine/{Path(p).name}" for p in WEIGHTS]
    for name in names:
        write(repo / name, "weights")
    try:
        with pytest.raises(subprocess.CalledProcessError) as stopped:
            make_kit(repo, offline, model, tmp_path / "kit.zip", capture_output=True, text=True)
        assert [n for n in names if n not in stopped.value.stderr] == []
    finally:
        shutil.rmtree(repo / "server/engines/mine")


def test_not_a_zip_fails(tmp_path):
    bad = tmp_path / "bad.zip"
    bad.write_bytes(b"not a zip")
    assert failed(bad) == ["the zip opens"]


def test_lock_against_wheels():
    lock = {"torch": "2.10.0+cu128", "six": "1.17.0"}
    assert kit.check_lock_against_wheels(lock, ["torch-2.10.0+cu128-cp312-cp312-win_amd64.whl",
                                                "six-1.17.0-py2.py3-none-any.whl", "pip-26.3-py3-none-any.whl"]) == []
    problems = kit.check_lock_against_wheels(lock, ["torch-2.11.0-cp312-cp312-win_amd64.whl", "extra-1.0-py3-none-any.whl"])
    assert len(problems) == 3


def test_alpha_torch_pair_matches_official_cu128_receipts():
    lock = kit.read_lock()
    files = kit.read_kit_files()
    assert lock["torch"] == lock["torchaudio"] == "2.10.0+cu128"
    assert files["wheels/torch-2.10.0+cu128-cp312-cp312-win_amd64.whl"] == (
        "fbde8f6a9ec8c76979a0d14df21c10b9e5cab6f0d106a73ca73e2179bc597cae", 2867409626)
    assert files["wheels/torchaudio-2.10.0+cu128-cp312-cp312-win_amd64.whl"] == (
        "9a890dfbc7a3301f5ce7930f3ce452841f0c34e51686609628e99ed52c5cc775", 1952021)


def test_alpha_inference_only_exact_inventory():
    lock = kit.read_lock()
    files = kit.read_kit_files()
    assert lock[kit.qwen_inference.PACKAGE] == kit.qwen_inference.VERSION
    assert not kit.qwen_inference.RETIRED_PACKAGES.intersection(lock)
    assert len(lock) == 72
    name, sha, size = kit.qwen_inference.WHEEL_RECEIPT
    assert files["wheels/" + name] == (sha, size)
    assert kit.qwen_inference.patch_digest_ok()
    assert lock[kit.transformers_backport.PACKAGE] == kit.transformers_backport.VERSION
    name, sha, size = kit.transformers_backport.WHEEL_RECEIPT
    assert files["wheels/" + name] == (sha, size)
    assert kit.transformers_backport.inputs_digest_ok()
    assert lock[kit.accelerate_backport.PACKAGE] == kit.accelerate_backport.VERSION
    name, sha, size = kit.accelerate_backport.WHEEL_RECEIPT
    assert files["wheels/" + name] == (sha, size)
    assert kit.accelerate_backport.inputs_digest_ok()


def test_kit_inputs_agree():
    """Every locked package has one wheel in kit-files.sha256, and the kit carries what kit.yml needs."""
    kit_files = kit.read_kit_files()
    wheels = [p.split("/", 1)[1] for p in kit_files if p.startswith("wheels/")]
    assert kit.check_lock_against_wheels(kit.read_lock(), wheels) == []
    assert len([p for p in kit_files if p.startswith(kit.MODEL_DIR + "/")]) == 13
    assert "vcredist/vc_redist.x64.exe" in kit_files


def test_split_and_joiner(tmp_path):
    src = tmp_path / "KafkaTTS_vT.zip"
    data = os.urandom(1_000_000)
    src.write_bytes(data)
    out = tmp_path / "release"
    assert kit.main(["split", str(src), "--out", str(out), "--part-bytes", "300000", "--version", "vT"]) == 0
    parts = sorted(out.glob("KafkaTTS_vT.zip.0*"))
    assert [p.name for p in parts] == [f"KafkaTTS_vT.zip.{i:03d}" for i in range(1, 5)]
    assert b"".join(p.read_bytes() for p in parts) == data
    assert [p.stat().st_size for p in parts] == [300000, 300000, 300000, 100000]
    digest = hashlib.sha256(data).hexdigest()
    sums = (out / "SHA256SUMS.txt").read_text()
    assert f"{digest}  KafkaTTS_vT.zip\n" in sums
    joiner = (out / kit.JOINER).read_bytes()
    joiner.decode("ascii")
    assert b"\r\n" in joiner and b"\n" not in joiner.replace(b"\r\n", b"")
    text = joiner.decode()
    assert f'set "HASH={digest}"' in text
    for p in parts:
        assert f'call :part "{p.name}" {p.stat().st_size} || goto failed' in text
    assert 'copy /b "KafkaTTS_vT.zip.001"+"KafkaTTS_vT.zip.002"+"KafkaTTS_vT.zip.003"+"KafkaTTS_vT.zip.004" "%ZIP%"' in text
    # Every goto and call has its label.
    labels = {line[1:].split()[0].lower() for line in text.splitlines() if line.startswith(":")}
    import re
    targets = {m.lower() for m in re.findall(r"(?:goto|call) :?([A-Za-z]\w*)", text)} - {"eof"}
    assert targets <= labels, targets - labels
    notes = (out / "release-notes.md").read_text()
    assert digest in notes and kit.JOINER in notes and "Extract All" in notes
    assert src.exists()
    # GitHub's release page shows every line break: a line under another one starts a list item, a table row or code.
    lines, code = notes.split("\n"), False
    for above, line in zip(lines, lines[1:]):
        code = code != above.startswith("```")
        assert code or not above.strip() or not line.strip() or re.match(r"\s*(\||[-*] |\d+\. |```)", line), line


def test_split_refuses_parts_of_2_gib(tmp_path):
    src = tmp_path / "k.zip"
    src.write_bytes(b"x")
    assert kit.main(["split", str(src), "--out", str(tmp_path / "o"), "--part-bytes", str(2 * 1024 ** 3)]) == 1


@pytest.mark.skipif(not (REPO / "install" / "kafka_tray.py").exists() or not (REPO / "piper").is_dir(),
                    reason="the tray and the Piper voice are not in this checkout yet")
def test_real_repository_kit_passes(tmp_path):
    """The repository's own files (with stand-ins for Python, the wheels and the model) make a kit
    the verifier passes: the markers of the fixes are really there."""
    offline, model = fake_inputs(tmp_path)
    built = make_kit(REPO, offline, model, tmp_path / "kit.zip")
    checks = kit.verify_zip(built, KIT_NAME, input_hashes=False)
    checks.print()
    assert checks.failed == []

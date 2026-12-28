"""Opt-in Alpha dry-run import gate: checked wheels/Python, never a real install or model."""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import tarfile
import tempfile
import urllib.parse
import zipfile

import kit
import qwen_inference as qwen

PYTHON_NAME = "alpha-smoke-python.tar.gz"
MANIFEST_NAME = "alpha-smoke-kit-files.sha256"
RECEIPT_NAME = "alpha-smoke-receipt.json"
LOCK_NAME = "locked.txt"


def ci_commit() -> str:
    value = os.environ.get("GITHUB_SHA", "")
    if os.environ.get("CI") != "true" or os.environ.get("GITHUB_ACTIONS") != "true" or not re.fullmatch("[0-9a-f]{40}", value):
        raise RuntimeError("Alpha import smoke is for a disposable GitHub Actions runner only")
    head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=kit.ROOT, text=True).strip()
    if head != value:
        raise RuntimeError("checked-out commit does not match runner receipt")
    return value


def safe_name(name: str) -> bool:
    parts = name.rstrip("/").split("/")
    return all(p and p not in (".", "..") and ":" not in p and chr(92) not in p
               and not p.endswith((" ", ".")) and all(ord(c) >= 32 for c in p) for p in parts)


def checked_wheel_expanded_size(path: Path) -> int:
    with zipfile.ZipFile(path) as archive:
        seen = set()
        size = 0
        for member in archive.infolist():
            name = member.filename
            if not safe_name(name) or name.casefold() in seen or stat.S_ISLNK(member.external_attr >> 16):
                raise ValueError(f"unsafe wheel member in {path.name}")
            seen.add(name.casefold())
            size += member.file_size
    return size


def verify_regular(root: Path, name: str) -> Path:
    if not safe_name(name):
        raise ValueError("unsafe artifact path")
    target = root.joinpath(*PurePosixPath(name).parts)
    for part in (target, *target.parents):
        if part == root:
            break
        if part.is_symlink() or getattr(part, "is_junction", lambda: False)():
            raise ValueError("artifact contains a filesystem link")
    if not target.is_file() or not target.resolve().is_relative_to(root.resolve()):
        raise ValueError(f"artifact file missing or escaped: {name}")
    return target


def pinned_wheels() -> dict[str, tuple[str, int]]:
    return {name: value for name, value in kit.read_kit_files().items() if name.startswith("wheels/")}


def verify_reviewed_input(root: Path, name: str, source: Path, label: str) -> Path:
    """Compare bytes with the committed Git blob, not OS-dependent checkout EOLs."""
    relative = source.relative_to(kit.ROOT).as_posix()
    expected = subprocess.check_output(
        ["git", "--no-replace-objects", "cat-file", "blob", f"HEAD:{relative}"], cwd=kit.ROOT
    )
    artifact = verify_regular(root, name)
    if artifact.read_bytes() != expected:
        raise ValueError(f"artifact {label} differs from reviewed source")
    return artifact


def verify_pinned_inputs(root: Path) -> tuple[int, int]:
    lock = verify_reviewed_input(root, LOCK_NAME, kit.LOCK, "lock")
    manifest = verify_reviewed_input(root, MANIFEST_NAME, kit.KIT_FILES, "manifest")
    if kit.sha256_file(verify_regular(root, PYTHON_NAME)) != (kit.PYTHON_SHA256, kit.PYTHON_SIZE):
        raise ValueError("pinned Python differs from reviewed receipt")
    expected = {name: value for name, value in kit.read_kit_files(manifest).items() if name.startswith("wheels/")}
    actual = {"wheels/" + p.name for p in (root / "wheels").iterdir()}
    if actual != set(expected):
        raise ValueError("unexpected or missing artifact wheel")
    reviewed_lock = kit.read_lock(lock)
    if len(reviewed_lock) != 72 or qwen.RETIRED_PACKAGES.intersection(reviewed_lock):
        raise ValueError("unexpected default runtime package inventory")
    expanded = []
    for name, (sha, size) in expected.items():
        path = verify_regular(root, name)
        # Only the pre-existing source-built sox exception. Its actual bytes
        # are still hashed in this run's receipt. The derived Qwen wheel is strict.
        if kit.wheel_name_version(name)[0] not in kit.SDIST_BUILT and kit.sha256_file(path) != (sha, size):
            raise ValueError(f"pinned wheel differs: {name}")
        expanded.append(checked_wheel_expanded_size(path))
    return sum(expanded), max(expanded)


def input_names() -> set[str]:
    return {PYTHON_NAME, MANIFEST_NAME, LOCK_NAME, *pinned_wheels()}


def record(root: Path) -> None:
    commit = ci_commit()
    name = urllib.parse.unquote(kit.PYTHON_URL.rsplit("/", 1)[1])
    shutil.copyfile(root / "downloads" / name, root / PYTHON_NAME)
    shutil.copyfile(kit.KIT_FILES, root / MANIFEST_NAME)
    expanded, largest = verify_pinned_inputs(root)
    files = {n: list(kit.sha256_file(verify_regular(root, n))) for n in sorted(input_names())}
    (root / RECEIPT_NAME).write_text(json.dumps({"commit": commit, "files": files,
                                                "expanded": expanded, "largest": largest},
                                               indent=2), encoding="utf-8")
    print(f"checked Alpha smoke artifact: {sum(item[1] for item in files.values())} bytes, wheel expansion {expanded} bytes")


def verify_receipt(root: Path, commit: str) -> tuple[int, int]:
    receipt = verify_regular(root, RECEIPT_NAME)
    with receipt.open("rb") as stream:
        raw = stream.read(128 * 1024 + 1)
    if len(raw) > 128 * 1024:
        raise ValueError("artifact receipt too large")
    data = json.loads(raw)
    if data.get("commit") != commit or set(data.get("files", {})) != input_names():
        raise ValueError("artifact receipt does not match exact reviewed commit or member set")
    present = set()
    for member in root.rglob("*"):
        if member.is_symlink() or getattr(member, "is_junction", lambda: False)():
            raise ValueError("artifact contains a filesystem link")
        if member.is_file():
            present.add(member.relative_to(root).as_posix())
    if present != input_names() | {RECEIPT_NAME}:
        raise ValueError("artifact contains an unexpected file")
    for name, expected in data["files"].items():
        if list(kit.sha256_file(verify_regular(root, name))) != expected:
            raise ValueError(f"artifact receipt mismatch: {name}")
    expanded, largest = verify_pinned_inputs(root)
    if (expanded, largest) != (data.get("expanded"), data.get("largest")):
        raise ValueError("artifact expansion receipt changed")
    return expanded, largest


def smoke(root: Path) -> None:
    commit = ci_commit()
    runner_temp = Path(os.environ["RUNNER_TEMP"]).resolve()
    if os.name != "nt" or not root.resolve().is_relative_to(runner_temp):
        raise RuntimeError("Alpha import smoke requires a disposable Windows runner temp folder")
    expanded, largest = verify_receipt(root, commit)
    # Conservative peak: installed wheel contents and possible largest temporary
    # unzip, Python and 1 GiB headroom. Fail closed, never buy a larger runner.
    needed = expanded + largest + 1024 ** 3
    if shutil.disk_usage(runner_temp).free < needed:
        raise RuntimeError(f"not enough standard runner scratch space: need {needed} bytes after artifact download")
    with tempfile.TemporaryDirectory(prefix="alpha-inference-smoke-", dir=runner_temp) as tmp:
        base = Path(tmp)
        with tarfile.open(root / PYTHON_NAME) as archive:
            archive.extractall(base, filter="data")
        python = base / "python/python.exe"
        venv = base / "venv"
        env = dict(os.environ, PIP_NO_INDEX="1", PIP_CONFIG_FILE=os.devnull, PIP_DISABLE_PIP_VERSION_CHECK="1",
                   HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1", CUDA_VISIBLE_DEVICES="",
                   KAFKA_TTS_REQUIRE_INFERENCE_ONLY="1")
        def run(exe, *args, capture=False):
            return subprocess.run([str(exe), "-I", *args], env=env, check=True,
                                  capture_output=capture, text=True)
        run(python, "-m", "venv", "--without-pip", str(venv))
        own = venv / "Scripts/python.exe"
        run(own, "-m", "ensurepip", "--upgrade", "--default-pip")
        wheels = str(root / "wheels")
        pip_version = next(kit.wheel_name_version(n)[1] for n in pinned_wheels()
                           if kit.wheel_name_version(n)[0] == "pip")
        common = ("--no-index", "--find-links", wheels, "--only-binary=:all:", "--no-cache-dir")
        run(own, "-m", "pip", "install", "--upgrade", *common, f"pip=={pip_version}")
        run(own, "-m", "pip", "install", *common, "-r", str(root / LOCK_NAME))
        run(own, "-m", "pip", "check")
        installed = {kit.norm(item["name"]): item["version"]
                     for item in json.loads(run(own, "-m", "pip", "list", "--format=json", capture=True).stdout)}
        wanted = dict(kit.read_lock())
        wanted["pip"] = pip_version
        if installed != wanted or qwen.RETIRED_PACKAGES.intersection(installed):
            raise ValueError(f"installed inventory mismatch: {sorted(installed.items() ^ wanted.items())}")
        print(f"exact {len(installed)} offline installed distributions; no retired packages")
        run(own, "-B", "-m", "unittest", "discover", "-s", str(kit.ROOT / "server/tests"),
            "-p", "test_inference_only_contract.py", "-v")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["record", "smoke"])
    parser.add_argument("inputs", type=Path)
    args = parser.parse_args()
    (record if args.command == "record" else smoke)(args.inputs.resolve())

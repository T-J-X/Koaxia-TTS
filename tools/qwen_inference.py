"""Build the separately attributed Qwen inference-only candidate, never repack an upstream wheel.

No runtime dependencies are installed; only exact public source and build-tool bytes are used.
The derived archive is normalized across platforms and accepted only at its exact full SHA-256.
"""
from __future__ import annotations

import base64
import csv
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
import zipfile

PACKAGE = "qwen-tts-hf"
VERSION = "0.1.1.post1+koaxia.1"
RETIRED_PACKAGES = frozenset("brotli fastapi gradio gradio-client groovy hf-gradio opentelemetry-api orjson pandas pillow pydub pystray python-dateutil python-multipart pytz safehttpx semantic-version six starlette tomlkit tzdata uvicorn".split())
PATCH = Path(__file__).resolve().parent / "kit-inputs" / "qwen-inference.patch"
PATCH_SHA = "5e3480e29fdcc5a2b54bafed2e53be40adaab8fc6dbaa13d1d46df2bbbfa0457"
WHEEL_RECEIPT = ("qwen_tts_hf-0.1.1.post1+koaxia.1-py3-none-any.whl",
                 "132a03cdc042d15f9f65c427178806e391dadc28986423680bc62d2e2fc1645e", 474908)
INPUTS = (
    ("qwen-tts-hf", "0.1.1.post1", "qwen_tts_hf-0.1.1.post1.tar.gz",
     "00481bf9379164e2049be0e3cfbb7286c9fe2359b1ef089c583c1b93fdda2875", 115679),
    ("setuptools", "84.2.1", "setuptools-84.2.1-py3-none-any.whl",
     "ca140b45d5325a9478f880e351484f62fef15f336462e449ca0c03c873d589c2", 876263),
    ("wheel", "0.45.1", "wheel-0.45.1-py3-none-any.whl",
     "708e7481cc80179af0e556bbf0cc00b8444c7321e2700b8d8580231d13017248", 72494),
)


def receipt(data: bytes) -> tuple[str, int]:
    return hashlib.sha256(data).hexdigest(), len(data)


def patch_digest_ok() -> bool:
    return hashlib.sha256(PATCH.read_bytes()).hexdigest() == PATCH_SHA


def fetch_input(package: str, version: str, name: str, sha: str, size: int) -> bytes:
    with urllib.request.urlopen(f"https://pypi.org/pypi/{package}/{version}/json", timeout=30) as response:
        metadata = json.load(response)
    entry = next((item for item in metadata["urls"] if item["filename"] == name), None)
    if entry is None or (entry["digests"]["sha256"], entry["size"]) != (sha, size):
        raise ValueError(f"official Qwen build input receipt changed: {name}")
    url = entry["url"]
    if not url.startswith("https://files.pythonhosted.org/"):
        raise ValueError(f"unexpected Qwen build input host: {name}")
    with urllib.request.urlopen(url, timeout=30) as response:
        data = response.read(size + 1)
    if receipt(data) != (sha, size):
        raise ValueError(f"Qwen build input hash or size changed: {name}")
    return data


def safe_path(root: Path, name: str) -> Path:
    parts = PurePosixPath(name)
    if parts.is_absolute() or not parts.parts or any(p in (".", "..") or ":" in p or chr(92) in p for p in parts.parts):
        raise ValueError("unsafe path in pinned Qwen build archive")
    return root.joinpath(*parts.parts)


def unpack_source(data: bytes, root: Path) -> Path:
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        for member in archive.getmembers():
            target = safe_path(root, member.name)
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
                continue
            if not member.isfile():
                raise ValueError("unexpected non-regular Qwen source archive entry")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(archive.extractfile(member).read())
    return root / "qwen_tts_hf-0.1.1.post1"


def unpack_tools(data: bytes, root: Path) -> None:
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        for member in archive.infolist():
            target = safe_path(root, member.filename)
            if member.is_dir():
                target.mkdir(parents=True, exist_ok=True)
                continue
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(archive.read(member))


def record_digest(data: bytes) -> str:
    return "sha256=" + base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode()


def canonicalize(source: Path, target: Path) -> None:
    """Verify RECORD before normalizing only our own built wheel, never an upstream archive."""
    with zipfile.ZipFile(source) as archive:
        files = {m.filename: archive.read(m) for m in archive.infolist() if not m.is_dir()}
        if len(files) != len(archive.infolist()):
            raise ValueError("unexpected directory or duplicate wheel member")
    record = next((n for n in files if n.endswith("/RECORD")), None)
    metadata = next((n for n in files if n.endswith("/METADATA")), None)
    if record is None or metadata is None:
        raise ValueError("missing wheel RECORD or METADATA")
    rows = list(csv.reader(io.StringIO(files[record].decode())))
    if len(rows) != len(files) or {n for n, _, _ in rows} != set(files):
        raise ValueError("wheel RECORD does not match members")
    for name, digest, size in rows:
        if name == record:
            if digest or size:
                raise ValueError("wheel RECORD self-entry must be unhashed")
        elif (digest, size) != (record_digest(files[name]), str(len(files[name]))):
            raise ValueError(f"wheel RECORD mismatch: {name}")
    files[metadata] = files[metadata].replace(b"\r\n", b"\n")
    canonical_rows = [(n, "", "") if n == record else (n, record_digest(data), str(len(data)))
                      for n, data in sorted(files.items())]
    buf = io.StringIO(newline="")
    csv.writer(buf, lineterminator="\n").writerows(canonical_rows)
    files[record] = buf.getvalue().encode()
    with zipfile.ZipFile(target, "w", compression=zipfile.ZIP_STORED) as archive:
        for name, data in sorted(files.items()):
            info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            archive.writestr(info, data)


def build(destination: Path, expected: tuple[str, int]) -> None:
    name, sha, size = WHEEL_RECEIPT
    if (destination.name, *expected) != (name, sha, size) or not patch_digest_ok():
        raise ValueError("Qwen inference-only wheel or patch receipt changed")
    if destination.is_file() and receipt(destination.read_bytes()) == expected:
        return
    with tempfile.TemporaryDirectory(prefix="qwen-inference-build-") as tmp:
        root = Path(tmp)
        source = unpack_source(fetch_input(*INPUTS[0]), root / "source")
        tools = root / "tools"
        tools.mkdir()
        for item in INPUTS[1:]:
            unpack_tools(fetch_input(*item), tools)
        for args in (["--check"], []):
            process = subprocess.run(["git", "-c", "core.autocrlf=false", "apply", "--unidiff-zero", *args, str(PATCH)],
                                     cwd=source, capture_output=True, text=True)
            if process.returncode:
                raise RuntimeError(f"pinned Qwen source patch failed: {process.stderr[-1500:]}")
        output = root / "wheel"
        output.mkdir()
        command = "import sys; sys.path.insert(0,sys.argv[1]); import setuptools.build_meta as b; print(b.build_wheel(sys.argv[2]))"
        env = dict(os.environ, SOURCE_DATE_EPOCH="315532800", PYTHONDONTWRITEBYTECODE="1")
        process = subprocess.run([sys.executable, "-I", "-S", "-B", "-c", command, str(tools), str(output)],
                                 cwd=source, env=env, capture_output=True, text=True)
        built = output / name
        if process.returncode or not built.is_file():
            raise RuntimeError(f"isolated Qwen wheel build failed: {process.stderr[-1500:]}")
        canonical = root / name
        canonicalize(built, canonical)
        if receipt(canonical.read_bytes()) != expected:
            raise ValueError("derived Qwen wheel did not reproduce the exact pinned SHA-256 and size")
        destination.parent.mkdir(parents=True, exist_ok=True)
        staging = destination.with_suffix(".whl.part")
        shutil.copyfile(canonical, staging)
        staging.replace(destination)

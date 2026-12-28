"""Strictly reproduce the separately qualified Transformers serving-pin wheel.
No runtime packages, models, or services are installed or run here.
"""
from __future__ import annotations

import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from qwen_inference import canonicalize, fetch_input, receipt, unpack_tools
import io
import tarfile
from qwen_inference import safe_path

PACKAGE = "transformers"
VERSION = "5.15.1+koaxia.1"
INPUT_DIR = Path(__file__).resolve().parent / "kit-inputs"
PATCH = INPUT_DIR / "transformers-serve-pin.patch"
NOTICE = INPUT_DIR / "transformers-backport-NOTICE.txt"
PATCH_SHA = "df0f543adf48c387e3bd932e312cb56361bd4f3d5a5e4aed1ed092dc67092e83"
NOTICE_SHA = "b53d4ab2b46d46cf15b7a47938571f7286818dd18cddfe1f03c4f1fb212271c1"
WHEEL_RECEIPT = ("transformers-5.15.1+koaxia.1-py3-none-any.whl",
                 "c959e1cd35973d33bbb819aae1652a627ce14aa2820ad1f4d499c3793a0f6ded", 47877428)
INPUTS = (
    ("transformers", "5.15.1", "transformers-5.15.1.tar.gz",
     "27c996bd9075ddc82d40f8590dfdc81ea45f611bfca477e0db5d7fd257a482f7", 9378434),
    ("setuptools", "84.2.1", "setuptools-84.2.1-py3-none-any.whl",
     "ca140b45d5325a9478f880e351484f62fef15f336462e449ca0c03c873d589c2", 876263),
    ("wheel", "0.45.1", "wheel-0.45.1-py3-none-any.whl",
     "708e7481cc80179af0e556bbf0cc00b8444c7321e2700b8d8580231d13017248", 72494),
)


def inputs_digest_ok() -> bool:
    return receipt(PATCH.read_bytes())[0] == PATCH_SHA and receipt(NOTICE.read_bytes())[0] == NOTICE_SHA


def unpack_source(data: bytes, root: Path) -> Path:
    source = root / "transformers-5.15.1"
    total = 0
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        for member in archive:
            target = safe_path(root, member.name)
            if target != source and source not in target.parents:
                raise ValueError("unexpected Transformers source path")
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
                continue
            total += member.size
            if not member.isfile() or target.exists() or total > 150_000_000:
                raise ValueError("unexpected Transformers source entry")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(archive.extractfile(member).read())
    return source


def build(destination: Path, expected: tuple[str, int]) -> None:
    name, sha, size = WHEEL_RECEIPT
    if (destination.name, *expected) != (name, sha, size) or not inputs_digest_ok():
        raise ValueError("Transformers backport receipt changed")
    if destination.is_file() and receipt(destination.read_bytes()) == expected:
        return
    python = os.environ.get("KOAXIA_TRANSFORMERS_BUILD_PYTHON")
    if not python or not Path(python).is_file():
        raise ValueError("set KOAXIA_TRANSFORMERS_BUILD_PYTHON to the exact Python 3.13.18 executable")
    verify = subprocess.run([python, "-I", "-S", "-B", "-c",
                             "import sys; assert sys.version_info[:3] == (3,13,18)"],
                            capture_output=True, timeout=30)
    if verify.returncode:
        raise ValueError("Transformers backport builder must be Python 3.13.18")
    with tempfile.TemporaryDirectory(prefix="tfb-") as tmp:
        root = Path(tmp)
        source = unpack_source(fetch_input(*INPUTS[0]), root)
        tools = root / "tools"
        tools.mkdir()
        for item in INPUTS[1:]:
            unpack_tools(fetch_input(*item), tools)
        for args in (["--check"], []):
            process = subprocess.run(["git", "-c", "core.autocrlf=false", "-c", "core.eol=lf",
                                      "apply", *args, str(PATCH)], cwd=source,
                                     capture_output=True, text=True, timeout=30)
            if process.returncode:
                raise RuntimeError(f"pinned Transformers patch failed: {process.stderr[-1500:]}")
        (source / "NOTICE.KOAXIA.txt").write_bytes(NOTICE.read_bytes())
        output = root / "wheel"
        output.mkdir()
        command = "import sys; sys.path.insert(0,sys.argv[1]); import setuptools.build_meta as b; print(b.build_wheel(sys.argv[2]))"
        env = dict(os.environ, SOURCE_DATE_EPOCH="315532800", PYTHONDONTWRITEBYTECODE="1")
        process = subprocess.run([python, "-I", "-S", "-B", "-c", command, str(tools), str(output)],
                                 cwd=source, env=env, capture_output=True, text=True, timeout=240)
        built = output / name
        if process.returncode or not built.is_file():
            raise RuntimeError(f"isolated Transformers build failed: {process.stderr[-1500:]}")
        canonical = root / name
        canonicalize(built, canonical)
        if receipt(canonical.read_bytes()) != expected:
            raise ValueError("Transformers backport wheel did not reproduce its exact SHA-256 and size")
        destination.parent.mkdir(parents=True, exist_ok=True)
        staging = destination.with_suffix(".whl.part")
        shutil.copyfile(canonical, staging)
        staging.replace(destination)

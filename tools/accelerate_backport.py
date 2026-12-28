"""Strict reproduction of the separately attributed Accelerate shard-validation candidate."""
from __future__ import annotations

import io
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile

from qwen_inference import canonicalize, fetch_input, receipt, safe_path, unpack_tools

PACKAGE = "accelerate"
VERSION = "1.12.0+koaxia.1"
PATCH = Path(__file__).resolve().parent / "kit-inputs" / "accelerate-backport.patch"
PATCH_SHA = "ec62aabf7e15ca64efbc16d1e49a74cca5ca6b6d9322d331e76ab6f214ceb688"
WHEEL_RECEIPT = ("accelerate-1.12.0+koaxia.1-py3-none-any.whl",
                 "9d49507a4fd15aa542215e170e133e5c304a1942df1560c0d86bbbd37a1f35b7", 1511571)
INPUTS = (
    ("accelerate", "1.12.0", "accelerate-1.12.0.tar.gz",
     "70988c352feb481887077d2ab845125024b2a137a5090d6d7a32b57d03a45df6", 398399),
    ("setuptools", "84.2.1", "setuptools-84.2.1-py3-none-any.whl",
     "ca140b45d5325a9478f880e351484f62fef15f336462e449ca0c03c873d589c2", 876263),
    ("wheel", "0.45.1", "wheel-0.45.1-py3-none-any.whl",
     "708e7481cc80179af0e556bbf0cc00b8444c7321e2700b8d8580231d13017248", 72494),
)


def inputs_digest_ok() -> bool:
    return receipt(PATCH.read_bytes())[0] == PATCH_SHA


def unpack_source(data: bytes, root: Path) -> Path:
    source = root / "accelerate-1.12.0"
    total = 0
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        for member in archive:
            target = safe_path(root, member.name)
            if target != source and source not in target.parents:
                raise ValueError("unexpected Accelerate source path")
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
                continue
            total += member.size
            if not member.isfile() or target.exists() or total > 16_000_000:
                raise ValueError("unexpected Accelerate source entry")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(archive.extractfile(member).read())
    return source


def build(destination: Path, expected: tuple[str, int]) -> None:
    name, sha, size = WHEEL_RECEIPT
    if (destination.name, *expected) != (name, sha, size) or not inputs_digest_ok():
        raise ValueError("Accelerate backport receipt changed")
    if destination.is_file() and receipt(destination.read_bytes()) == expected:
        return
    # Use the already pinned isolated Python 3.13.18 build interpreter.
    python = os.environ.get("KOAXIA_TRANSFORMERS_BUILD_PYTHON")
    if not python or not Path(python).is_file():
        raise ValueError("set KOAXIA_TRANSFORMERS_BUILD_PYTHON to the exact Python 3.13.18 executable")
    verify = subprocess.run([python, "-I", "-S", "-B", "-c",
                             "import sys; assert sys.version_info[:3] == (3,13,18)"],
                            capture_output=True, timeout=30)
    if verify.returncode:
        raise ValueError("Accelerate backport builder must be Python 3.13.18")
    with tempfile.TemporaryDirectory(prefix="acb-") as tmp:
        root = Path(tmp)
        source = unpack_source(fetch_input(*INPUTS[0]), root)
        tools = root / "tools"
        tools.mkdir()
        for item in INPUTS[1:]:
            unpack_tools(fetch_input(*item), tools)
        for args in (["--check"], []):
            process = subprocess.run(["git", "-c", "core.autocrlf=false", "-c", "core.eol=lf",
                                      "apply", "--unidiff-zero", *args, str(PATCH)], cwd=source,
                                     capture_output=True, text=True, timeout=30)
            if process.returncode:
                raise RuntimeError(f"pinned Accelerate patch failed: {process.stderr[-1500:]}")
        output = root / "wheel"
        output.mkdir()
        command = "import sys; sys.path.insert(0,sys.argv[1]); import setuptools.build_meta as b; print(b.build_wheel(sys.argv[2]))"
        env = dict(os.environ, SOURCE_DATE_EPOCH="315532800", PYTHONDONTWRITEBYTECODE="1")
        process = subprocess.run([python, "-I", "-S", "-B", "-c", command, str(tools), str(output)],
                                 cwd=source, env=env, capture_output=True, text=True, timeout=120)
        built = output / name
        if process.returncode or not built.is_file():
            raise RuntimeError(f"isolated Accelerate build failed: {process.stderr[-1500:]}")
        canonical = root / name
        canonicalize(built, canonical)
        if receipt(canonical.read_bytes()) != expected:
            raise ValueError("Accelerate backport wheel did not reproduce its exact SHA-256 and size")
        destination.parent.mkdir(parents=True, exist_ok=True)
        staging = destination.with_suffix(".whl.part")
        shutil.copyfile(canonical, staging)
        staging.replace(destination)

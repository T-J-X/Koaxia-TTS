#!/usr/bin/env python3
"""Builds the full Kafka kit from public downloads, checks it, and cuts it into parts for a release.

    python3 tools/kit.py check-remote
        Compares what PyPI, the PyTorch index and Hugging Face say about every input with
        tools/kit-inputs/kit-files.sha256, without downloading the big files.
    python3 tools/kit.py fetch --out <folder> [--model-revision <rev>]
        Downloads Python, every wheel, the model and the VC++ installer into <folder>, checks each
        against tools/kit-inputs, and writes <folder>/locked.txt: ready for
        tools/make_kit.sh --with-model <folder>/model --offline <folder> --runtime <folder>/runtime.
    python3 tools/kit.py runtime --out <folder>
        Puts ONNX Runtime, DirectML and their licences into <folder>, checked against tools/kit-inputs:
        for tools/make_kit.sh --runtime <folder>. They go beside the app, in the kit and in the update zip.
    python3 tools/kit.py verify <kit.zip> [--name KafkaTTS_v4] [--no-input-hashes]
        Opens the zip and checks its layout, its kit-manifest.txt, every CRC, the app's exe header,
        the inputs' hashes and markers of the fixes made after real installs. Exits 1 on any failure.
    python3 tools/kit.py split <kit.zip> --out <folder> [--part-mb 1900]
        Cuts the zip into parts under 2 GB (GitHub's limit for a release file), and writes
        Join-Kafka-kit.cmd (joins and checks them on Windows), SHA256SUMS.txt and release-notes.md.

Only the standard library: it runs on a bare runner and on a PC.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.parse
import urllib.request
import zipfile
import zlib
from html.parser import HTMLParser
from pathlib import Path

from hygiene import is_weights
import qwen_inference
import transformers_backport
import accelerate_backport

ROOT = Path(__file__).resolve().parent.parent
INPUTS = ROOT / "tools" / "kit-inputs"
KIT_FILES = INPUTS / "kit-files.sha256"
LOCK = INPUTS / "requirements-lock.txt"

# python-build-standalone's relocatable CPython for Windows (what kit v3 carried), pinned.
PYTHON_URL = ("https://github.com/astral-sh/python-build-standalone/releases/download/20261201/"
              "cpython-3.12.16%2B20261201-x86_64-pc-windows-msvc-install_only.tar.gz")
PYTHON_SHA256 = "67d952ecde2c1e0b8d1ccc2912944e44399a7b6d67e5d23184d63c8ae6e8f4fa"
PYTHON_SIZE = 47528372
PYTHON_FILES = ("python.exe", "pythonw.exe", "python312.dll")

MODEL_REPO = "Qwen/Qwen3-TTS-12Hz-1.7B-Base"
MODEL_DIR = "models/Qwen--Qwen3-TTS-12Hz-1.7B-Base"
# The files themselves are pinned by their SHA-256 in kit-files.sha256: whatever revision is asked
# for, a file that differs from kit v3's stops the build.
MODEL_REVISION = "main"
TORCH_INDEX = "https://download.pytorch.org/whl/cu128"
TORCH_PACKAGES = ("torch", "torchaudio")
VCREDIST_URL = "https://aka.ms/vs/17/release/vc_redist.x64.exe"
# Packages PyPI has only as source: the kit's wheel is built from the pinned source, so its bytes
# (file dates inside it) differ from kit v3's while its contents are the same.
SDIST_BUILT = {"sox": ("sox-1.5.0.tar.gz", "12c7be5bb1f548d891fe11e82c08cf5f1a1d74e225298f60082e5aeb2469ada0", 63905)}
# Wheels the kit carries that are not in the lock: the installer upgrades pip from the kit first.
EXTRA_WHEELS = ("pip",)
# What GPT-SoVITS runs on (app/shell/src/sovits.rs), out of this wheel: the build that the sovits workflow tests with.
# kit-files.sha256 has the files themselves. DirectML.dll is 1.15.4, under Microsoft's own terms: they are not in the wheel,
# so they are in kit-inputs/directml-licenses.txt, as the NuGet package Microsoft.AI.DirectML 1.15.4 has them.
RUNTIME_WHEEL = "onnxruntime_directml-1.24.4-cp312-cp312-win_amd64.whl"
RUNTIME_DLLS = ("onnxruntime.dll", "DirectML.dll")
RUNTIME_LICENSES = "onnxruntime-licenses.txt"
RUNTIME_FILES = (*RUNTIME_DLLS, RUNTIME_LICENSES)
# onnxruntime.dll was linked by this version of Microsoft's C++ tools, and needs their runtime at least as new: an older
# msvcp140.dll crashes it.
VC_RUNTIME_MIN = (14, 44)

PART_LIMIT = 2 * 1024 ** 3  # GitHub refuses release files of 2 GiB or more
JOINER = "Join-Kafka-kit.cmd"  # GitHub turns spaces in a release file's name into dots
JOINER_LABEL = "Join Kafka kit.cmd"
USER_AGENT = "kafka-kit-builder"


# ---- inputs: what kit v3 carried ------------------------------------------------------------------

def read_kit_files(path: Path = KIT_FILES) -> dict[str, tuple[str, int]]:
    """kit-files.sha256: {kit path: (sha256, size)}."""
    files = {}
    for line in path.read_text().splitlines():
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        digest, size, name = line.split(None, 2)
        files[name] = (digest.lower(), int(size))
    return files


def norm(name: str) -> str:
    return re.sub(r"[-_.]+", "-", name).lower()


def read_lock(path: Path = LOCK) -> dict[str, str]:
    """requirements-lock.txt: {normalised name: version}."""
    lock = {}
    for line in path.read_text().splitlines():
        line = line.split("#", 1)[0].strip()
        if line:
            name, version = line.split("==")
            lock[norm(name)] = version.strip()
    return lock


def wheel_name_version(filename: str) -> tuple[str, str]:
    name, version = Path(filename).name.split("-")[:2]
    return norm(name), version


def check_lock_against_wheels(lock: dict[str, str], wheels: list[str]) -> list[str]:
    """Problems: a lock entry without exactly one wheel at its version, or a wheel not in the lock."""
    problems = []
    found: dict[str, list[str]] = {}
    for w in wheels:
        name, version = wheel_name_version(w)
        found.setdefault(name, []).append(version)
    for name, version in sorted(lock.items()):
        got = found.get(name, [])
        if got != [version]:
            problems.append(f"{name}=={version} in the lock, wheels: {got or 'none'}")
    for name in sorted(set(found) - set(lock) - set(EXTRA_WHEELS)):
        problems.append(f"wheel {name} {found[name]} is not in the lock")
    return problems


# ---- downloads ------------------------------------------------------------------------------------

def http_get(url: str, timeout: float = 60) -> bytes:
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    for attempt in range(4):
        try:
            with urllib.request.urlopen(req, timeout=timeout) as r:
                return r.read()
        except OSError as e:
            if attempt == 3:
                raise RuntimeError(f"{url}: {e}") from e
            time.sleep(2 ** (attempt + 1))
    raise AssertionError


def download(url: str, dest: Path) -> tuple[str, int]:
    """Downloads url to dest (through a .part file, retrying), returning (sha256, size)."""
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp = dest.with_name(dest.name + ".part")
    for attempt in range(4):
        try:
            h = hashlib.sha256()
            size = 0
            req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
            with urllib.request.urlopen(req, timeout=120) as r, open(tmp, "wb") as f:
                while chunk := r.read(1 << 20):
                    f.write(chunk)
                    h.update(chunk)
                    size += len(chunk)
            tmp.replace(dest)
            return h.hexdigest(), size
        except OSError as e:
            if attempt == 3:
                raise RuntimeError(f"downloading {url} failed: {e}") from e
            print(f"  retrying {url} ({e})", flush=True)
            time.sleep(5 * (attempt + 1))
    raise AssertionError


def sha256_file(path: Path) -> tuple[str, int]:
    h = hashlib.sha256()
    size = 0
    with open(path, "rb") as f:
        while chunk := f.read(1 << 20):
            h.update(chunk)
            size += len(chunk)
    return h.hexdigest(), size


class _Links(HTMLParser):
    """The links of a PEP 503 simple index page."""

    def __init__(self) -> None:
        super().__init__()
        self.links: list[str] = []

    def handle_starttag(self, tag, attrs):
        if tag == "a":
            href = dict(attrs).get("href")
            if href:
                self.links.append(href)


def torch_index_links(package: str) -> dict[str, tuple[str, str | None]]:
    """{wheel filename: (absolute url, sha256 from the link or None)} from the PyTorch index."""
    base = f"{TORCH_INDEX}/{package}/"
    parser = _Links()
    parser.feed(http_get(base).decode("utf-8", "replace"))
    out = {}
    for href in parser.links:
        url, _, frag = href.partition("#")
        name = urllib.parse.unquote(url.rsplit("/", 1)[-1])
        digest = frag[len("sha256="):] if frag.startswith("sha256=") else None
        out[name] = (urllib.parse.urljoin(base, url), digest)
    return out


def pypi_file(name: str, version: str, filename: str) -> tuple[str, str, int]:
    """(url, sha256, size) of one release file, from PyPI's JSON API."""
    data = json.loads(http_get(f"https://pypi.org/pypi/{name}/{version}/json"))
    for f in data["urls"]:
        if f["filename"] == filename:
            return f["url"], f["digests"]["sha256"], f["size"]
    raise RuntimeError(f"PyPI has no {filename} for {name} {version}")


def wheel_sources(kit_files: dict[str, tuple[str, int]]) -> dict[str, tuple[str, str | None, int | None]]:
    """{kit path of each wheel: (url, sha256 the source states or None, size it states or None)}."""
    torch_links: dict[str, tuple[str, str | None]] = {}
    out = {}
    for path in sorted(p for p in kit_files if p.startswith("wheels/")):
        filename = path.split("/", 1)[1]
        name, version = wheel_name_version(filename)
        if name in SDIST_BUILT or name in (qwen_inference.PACKAGE, transformers_backport.PACKAGE, accelerate_backport.PACKAGE):
            continue  # built in fetch, from its source
        if name in TORCH_PACKAGES:
            if not torch_links.get(filename):
                torch_links.update(torch_index_links(name))
            if filename not in torch_links:
                raise RuntimeError(f"{TORCH_INDEX}/{name}/ has no {filename}")
            url, digest = torch_links[filename]
            out[path] = (url, digest, None)
        else:
            out[path] = pypi_file(name, version, filename)
    return out


def hf_url(path_in_repo: str, revision: str) -> str:
    return f"https://huggingface.co/{MODEL_REPO}/resolve/{revision}/{urllib.parse.quote(path_in_repo)}"


def hf_revision(revision: str) -> str:
    """The commit a branch or tag of the model's repository points at."""
    data = json.loads(http_get(f"https://huggingface.co/api/models/{MODEL_REPO}/revision/{revision}"))
    return data["sha"]


def hf_tree(revision: str) -> dict[str, tuple[str | None, int]]:
    """{path: (sha256 of an LFS file or None, size)} of the model's files at a revision."""
    data = json.loads(http_get(f"https://huggingface.co/api/models/{MODEL_REPO}/tree/{revision}?recursive=true"))
    out = {}
    for item in data:
        if item.get("type") == "file":
            lfs = item.get("lfs") or {}
            out[item["path"]] = (lfs.get("oid"), lfs.get("size", item.get("size")))
    return out


# ---- check-remote ---------------------------------------------------------------------------------

def cmd_check_remote(args) -> int:
    kit_files = read_kit_files()
    ok = True

    def report(good: bool | None, what: str, detail: str = "") -> None:
        nonlocal ok
        mark = {True: "ok  ", False: "FAIL", None: "skip"}[good]
        print(f"[{mark}] {what}{': ' + detail if detail else ''}", flush=True)
        if good is False:
            ok = False

    problems = check_lock_against_wheels(read_lock(), [p.split("/", 1)[1] for p in kit_files if p.startswith("wheels/")])
    report(not problems, "every lock entry has exactly one wheel", "; ".join(problems))

    try:
        sums = http_get(PYTHON_URL.rsplit("/", 1)[0] + "/SHA256SUMS").decode()
        want = urllib.parse.unquote(PYTHON_URL.rsplit("/", 1)[1])
        listed = [line.split()[0] for line in sums.splitlines() if line.endswith("  " + want) or line.endswith(" " + want)]
        report(listed == [PYTHON_SHA256], f"Python {want}", f"SHA256SUMS says {listed}")
    except RuntimeError as e:
        report(None, "Python", f"cannot reach the release: {e}")

    torch_links: dict[str, tuple[str, str | None]] = {}
    for path in sorted(p for p in kit_files if p.startswith("wheels/")):
        digest, size = kit_files[path]
        filename = path.split("/", 1)[1]
        name, version = wheel_name_version(filename)
        try:
            if name == accelerate_backport.PACKAGE:
                report((filename, digest, size) == accelerate_backport.WHEEL_RECEIPT, filename,
                       "derived Accelerate shard-validation backport wheel receipt")
                report(accelerate_backport.inputs_digest_ok(), "Accelerate backport patch", "exact SHA-256")
                for package, version, source_name, source_sha, source_size in accelerate_backport.INPUTS:
                    _, remote, remote_size = pypi_file(package, version, source_name)
                    report((remote, remote_size) == (source_sha, source_size), source_name,
                           "pinned Accelerate source/build input")
                continue
            if name == transformers_backport.PACKAGE:
                report((filename, digest, size) == transformers_backport.WHEEL_RECEIPT, filename,
                       "derived Transformers serving backport wheel receipt")
                report(transformers_backport.inputs_digest_ok(), "Transformers backport patch and notice", "exact SHA-256")
                for package, version, source_name, source_sha, source_size in transformers_backport.INPUTS:
                    _, remote, remote_size = pypi_file(package, version, source_name)
                    report((remote, remote_size) == (source_sha, source_size), source_name,
                           "pinned Transformers source/build input")
                continue
            if name == qwen_inference.PACKAGE:
                report((filename, digest, size) == qwen_inference.WHEEL_RECEIPT, filename,
                       "derived inference-only wheel receipt")
                report(qwen_inference.patch_digest_ok(), "Qwen inference source patch", "exact SHA-256")
                for package, version, source_name, source_sha, source_size in qwen_inference.INPUTS:
                    _, remote, remote_size = pypi_file(package, version, source_name)
                    report((remote, remote_size) == (source_sha, source_size), source_name,
                           "pinned Qwen source/build input")
                continue
            if name in SDIST_BUILT:
                sdist, want, want_size = SDIST_BUILT[name]
                _, remote, remote_size = pypi_file(name, version, sdist)
                report(remote == want and remote_size == want_size, f"{sdist} (the wheel is built from it)",
                       "" if remote == want else f"PyPI says {remote} {remote_size}")
                continue
            if name in TORCH_PACKAGES:
                if filename not in torch_links:
                    torch_links.update(torch_index_links(name))
                if filename not in torch_links:
                    report(False, filename, f"not on {TORCH_INDEX}/{name}/")
                    continue
                remote = torch_links[filename][1]
                report(remote == digest if remote else None, filename, f"index says sha256 {remote}")
            else:
                _, remote, remote_size = pypi_file(name, version, filename)
                report(remote == digest and remote_size == size, filename,
                       "" if remote == digest and remote_size == size else f"PyPI says {remote} {remote_size}")
        except RuntimeError as e:
            report(None, filename, f"cannot reach the source: {e}")

    try:
        commit = hf_revision(args.model_revision)
        tree = hf_tree(commit)
        report(True, f"model {MODEL_REPO}", f"revision {args.model_revision} is commit {commit}")
        for path in sorted(p for p in kit_files if p.startswith(MODEL_DIR + "/")):
            digest, size = kit_files[path]
            rel = path[len(MODEL_DIR) + 1:]
            if rel not in tree:
                report(False, rel, "not in the repository at that revision")
                continue
            remote, remote_size = tree[rel]
            report((remote == digest if remote else None) if remote_size == size else False, rel,
                   f"remote sha256 {remote}, size {remote_size}" if remote != digest or remote_size != size else "")
    except RuntimeError as e:
        report(None, f"model {MODEL_REPO}", f"cannot reach Hugging Face: {e}")
    print("all reachable sources match kit v3" if ok else "MISMATCH: see FAIL lines")
    return 0 if ok else 1


# ---- fetch ----------------------------------------------------------------------------------------

def cmd_fetch(args) -> int:
    out = Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    kit_files = read_kit_files()
    lock = read_lock()
    failures: list[str] = []

    def fetch_checked(url: str, dest: Path, digest: str, size: int, what: str) -> None:
        if dest.exists() and sha256_file(dest) == (digest, size):
            print(f"  have {what}", flush=True)
            return
        got = download(url, dest)
        if got != (digest, size):
            failures.append(f"{what}: got sha256 {got[0]} size {got[1]}, expected {digest} size {size}")
            print(f"  MISMATCH {what}", flush=True)
        else:
            print(f"  ok {what} ({size / 1e6:.1f} MB)", flush=True)

    print("== bridge DLL (bridge/dist)", flush=True)
    dll = ROOT / "bridge" / "dist" / "kafka_sapi.dll"
    want = (ROOT / "bridge" / "dist" / "kafka_sapi.dll.sha256").read_text().split()[0].lower()
    got = sha256_file(dll)[0]
    if got != want:
        failures.append(f"bridge/dist/kafka_sapi.dll is {got}, its .sha256 file says {want}")
    print(f"  {'ok' if got == want else 'MISMATCH'} kafka_sapi.dll {got}", flush=True)

    print("== Python", flush=True)
    tarball = out / "downloads" / urllib.parse.unquote(PYTHON_URL.rsplit("/", 1)[1])
    fetch_checked(PYTHON_URL, tarball, PYTHON_SHA256, PYTHON_SIZE, tarball.name)
    if tarball.exists() and sha256_file(tarball)[0] == PYTHON_SHA256:
        shutil.rmtree(out / "python", ignore_errors=True)
        with tarfile.open(tarball) as t:
            t.extractall(out, filter="data")  # the tarball's top folder is python/
        missing = [f for f in PYTHON_FILES if not (out / "python" / f).is_file()]
        if missing:
            failures.append(f"the Python tarball has no {', '.join(missing)}")
        print(f"  extracted to {out / 'python'}" + (f", MISSING {missing}" if missing else ""), flush=True)

    print("== wheels", flush=True)
    wheels = sorted(p for p in kit_files if p.startswith("wheels/"))
    problems = check_lock_against_wheels(lock, [p.split("/", 1)[1] for p in wheels])
    failures += [f"lock: {p}" for p in problems]
    for path, (url, _, _) in wheel_sources(kit_files).items():
        digest, size = kit_files[path]
        fetch_checked(url, out / path, digest, size, path)
    for path in wheels:
        name = wheel_name_version(path)[0]
        if name == qwen_inference.PACKAGE:
            try:
                qwen_inference.build(out / path, kit_files[path])
            except (OSError, RuntimeError, ValueError) as exc:
                failures.append(f"Qwen inference-only wheel: {exc}")
        elif name == accelerate_backport.PACKAGE:
            try:
                accelerate_backport.build(out / path, kit_files[path])
            except (OSError, RuntimeError, ValueError) as exc:
                failures.append(f"Accelerate shard-validation backport wheel: {exc}")
        elif name == transformers_backport.PACKAGE:
            try:
                transformers_backport.build(out / path, kit_files[path])
            except (OSError, RuntimeError, ValueError) as exc:
                failures.append(f"Transformers serving backport wheel: {exc}")
        elif name in SDIST_BUILT:
            build_from_sdist(path, kit_files[path], out, failures)
    shutil.copyfile(LOCK, out / "locked.txt")  # make_kit.sh --offline installs it as wheels/requirements-lock.txt
    resolve_lock(out / "wheels", out / "locked.txt", failures)

    print("== model", flush=True)
    revision = args.model_revision
    try:
        commit = hf_revision(revision)
        print(f"  {MODEL_REPO} at {revision}: commit {commit}", flush=True)
        revision = commit  # every file from the same commit
    except RuntimeError as e:
        print(f"  could not resolve {revision} to a commit ({e}); downloading at {revision}", flush=True)
    for path in sorted(p for p in kit_files if p.startswith(MODEL_DIR + "/")):
        digest, size = kit_files[path]
        rel = path[len(MODEL_DIR) + 1:]
        fetch_checked(hf_url(rel, revision), out / "model" / rel, digest, size, rel)

    print("== ONNX Runtime and DirectML", flush=True)
    failures += runtime_files(out / "runtime", kit_files)

    print("== Visual C++ runtime", flush=True)
    vc = out / "vc_redist.x64.exe"
    digest, size = download(VCREDIST_URL, vc)
    head = vc.read_bytes()[:2]
    if head != b"MZ" or size < 10_000_000:
        failures.append(f"vc_redist.x64.exe is not a Windows program ({size} bytes, starts {head!r})")
    elif (version := file_version(vc.read_bytes())) < VC_RUNTIME_MIN:
        failures.append(f"vc_redist.x64.exe is version {version}: onnxruntime.dll needs {VC_RUNTIME_MIN} or newer")
    elif (digest, size) != kit_files["vcredist/vc_redist.x64.exe"]:
        # Microsoft replaces this file in place with each runtime update.
        print(f"  note: vc_redist.x64.exe differs from kit v3's ({digest}, {size} bytes): Microsoft has updated it", flush=True)
    else:
        print("  ok vc_redist.x64.exe (same as kit v3)", flush=True)

    if failures:
        print("\nFAILED:\n  " + "\n  ".join(failures))
        return 1
    print(f"\nall inputs in {out}")
    return 0


def file_version(program: bytes) -> tuple[int, ...]:
    """The FileVersion a Windows program states, as numbers; () when it states none."""
    m = re.search(re.escape("FileVersion".encode("utf-16-le")) + rb"(?:\0\0)+((?:[0-9.]\0)+)", program)
    return tuple(int(n) for n in m[1].decode("utf-16-le").split(".") if n) if m else ()


def runtime_files(out: Path, kit_files: dict[str, tuple[str, int]]) -> list[str]:
    """Puts RUNTIME_FILES into `out`; what is wrong comes back as a list."""
    out.mkdir(parents=True, exist_ok=True)
    if not all((out / n).is_file() and sha256_file(out / n) == kit_files[f"app/{n}"] for n in RUNTIME_FILES):
        with tempfile.TemporaryDirectory() as tmp:
            wheel = Path(tmp) / RUNTIME_WHEEL
            url, digest, size = pypi_file(*wheel_name_version(RUNTIME_WHEEL), RUNTIME_WHEEL)
            if download(url, wheel) != (digest, size):
                return [f"{RUNTIME_WHEEL} came down damaged"]
            with zipfile.ZipFile(wheel) as z:
                for name in RUNTIME_DLLS:
                    (out / name).write_bytes(z.read(f"onnxruntime/capi/{name}"))
                ours = [z.read(f"onnxruntime/{name}") for name in ("LICENSE", "ThirdPartyNotices.txt")]
        parts = [b"onnxruntime.dll: ONNX Runtime 1.24.4, by Microsoft, under this licence", *ours,
                 b"DirectML.dll: DirectML 1.15.4, by Microsoft, under these terms",
                 (INPUTS / "directml-licenses.txt").read_bytes()]
        text = b"\n\n\n".join(part.replace(b"\r\n", b"\n").strip() for part in parts) + b"\n"
        (out / RUNTIME_LICENSES).write_bytes(text)
    failures = []
    for name in RUNTIME_FILES:
        got, want = sha256_file(out / name), kit_files[f"app/{name}"]
        print(f"  {'ok' if got == want else 'MISMATCH'} {name} ({got[1] / 1e6:.1f} MB)", flush=True)
        if got != want:
            failures.append(f"{name}: got sha256 {got[0]} size {got[1]}, expected {want[0]} size {want[1]}")
    return failures


def cmd_runtime(args) -> int:
    failures = runtime_files(Path(args.out).resolve(), read_kit_files())
    if failures:
        print("\nFAILED:\n  " + "\n  ".join(failures))
    return 1 if failures else 0


def build_from_sdist(path: str, expected: tuple[str, int], out: Path, failures: list[str]) -> None:
    """Builds a wheel PyPI does not have from its pinned source (pure Python: the same on any OS)."""
    filename = path.split("/", 1)[1]
    name, version = wheel_name_version(filename)
    sdist, digest, size = SDIST_BUILT[name]
    url, _, _ = pypi_file(name, version, sdist)
    src = out / "downloads" / sdist
    got = download(url, src)
    if got != (digest, size):
        failures.append(f"{sdist}: got sha256 {got[0]} size {got[1]}, expected {digest} size {size}")
        return
    (out / path).unlink(missing_ok=True)
    env = dict(os.environ, SOURCE_DATE_EPOCH="315532800")  # fixed file dates inside the wheel
    r = subprocess.run([sys.executable, "-m", "pip", "wheel", "--quiet", "--disable-pip-version-check", "--use-pep517",
                        "--no-deps", "-w", str(out / "wheels"), str(src)], capture_output=True, text=True, env=env)
    if r.returncode != 0 or not (out / path).is_file():
        failures.append(f"building {filename} from {sdist} failed:\n{(r.stderr or r.stdout)[-1500:]}")
        return
    same = sha256_file(out / path) == expected
    print(f"  ok {filename}, built from {sdist}" + ("" if same else " (its bytes differ from kit v3's: file dates)"), flush=True)


def resolve_lock(wheels: Path, lock: Path, failures: list[str]) -> None:
    """Resolves the lock for Windows and Python 3.12 from the kit's wheels alone, and checks that it
    needs exactly what the lock lists: a package that needs something the kit lacks shows here, not
    on a PC with no internet. uv, not pip: pip judges markers like platform_system by the machine it
    runs on (Linux here), not the target."""
    with tempfile.TemporaryDirectory() as tmp:
        resolved = Path(tmp) / "resolved.txt"
        cmd = [sys.executable, "-m", "uv", "pip", "compile", "--quiet", "--no-header", "--no-annotate",
               "--python-platform", "x86_64-pc-windows-msvc", "--python-version", "3.12", "--no-index",
               "--find-links", str(wheels), "--only-binary", ":all:", str(lock), "-o", str(resolved)]
        try:
            r = subprocess.run(cmd, capture_output=True, text=True)
        except OSError as e:
            failures.append(f"cannot run uv ({e}): pip install uv")
            return
        if r.returncode != 0:
            failures.append("the lock does not resolve from the kit's wheels alone (Windows, Python 3.12):\n"
                            + (r.stderr or r.stdout)[-2000:])
            print("  FAIL resolving the lock", flush=True)
            return
        got = read_lock(resolved)
    want = read_lock(lock)
    extra = sorted(f"{n}=={v}" for n, v in got.items() if want.get(n) != v)
    unused = sorted(f"{n}=={v}" for n, v in want.items() if got.get(n) != v)
    if extra or unused:
        failures.append(f"the lock is not exactly what its packages need: needed but not locked {extra}, "
                        f"locked but not needed {unused}")
        print("  FAIL the lock is not complete", flush=True)
    else:
        print(f"  ok the lock resolves to itself from the kit's wheels ({len(got)} packages, Windows, Python 3.12)", flush=True)


# ---- verify ---------------------------------------------------------------------------------------

APP_EXE = "app/Koaxia TTS.exe"  # the Rust app (tools/make_kit.sh --app); the installer copies it from here
REQUIRED = [
    "Install Kafka.cmd", "READ ME FIRST.txt", "kit-manifest.txt", "kit-version.txt",
    "install/Install.cmd", "install/install.ps1", "install/installer-ui.ps1", "install/common.ps1", "install/doctor.ps1",
    "install/test-voice.ps1", "install/uninstall.ps1", "install/kafka_tray.py", "install/tray-helper.ps1", "install/tutorial.html",
    "install/assets/tjx_logo.png", "install/assets/kafka_hero.png", "install/assets/kafka_avatar.png",
    "bridge/dist/kafka_sapi.dll", "bridge/dist/kafka_sapi.dll.sha256",
    "server/kafka_server.py", "server/kafkatts/httpd.py", "refs/kafka_ref_clean.wav", "refs/kafka_ref_clean.txt",
    "refs/kafka_ref_short.wav", "refs/kafka_ref_short.txt",  # Qwen3-TTS clones from the first, LuxTTS the second
    "piper/en_US-kafka-medium.onnx", "piper/en_US-kafka-medium.onnx.json",
    "python/python.exe", "python/pythonw.exe", "python/python312.dll",
    "wheels/requirements-lock.txt", "vcredist/vc_redist.x64.exe", APP_EXE,
    *(f"app/{name}" for name in RUNTIME_FILES),
]
# Only what the checks below read is kept in memory.
TEXT_FILES = {"kit-manifest.txt", "wheels/requirements-lock.txt", "bridge/dist/kafka_sapi.dll.sha256",
              "install/install.ps1", "install/doctor.ps1", "install/common.ps1",
              "server/kafka_server.py", "server/kafkatts/httpd.py"}
# Python code given to python -c with a double quote in it: PowerShell 5.1 breaks it (Doctor, fix 6).
PY_C_DOUBLE_QUOTE = re.compile(r"-c\s+'[^']*\"")


def pe_machine(head: bytes) -> int | None:
    """The machine field of a Windows PE file's header (0x8664 for 64-bit x86), from its first bytes;
    None when they are not a PE file's."""
    if len(head) < 0x40 or head[:2] != b"MZ":
        return None
    pe = struct.unpack_from("<I", head, 0x3C)[0]
    if pe + 6 > len(head) or head[pe:pe + 4] != b"PE\0\0":
        return None
    return struct.unpack_from("<H", head, pe + 4)[0]


class Checks:
    def __init__(self) -> None:
        self.rows: list[tuple[str, str, str]] = []

    def add(self, name: str, ok: bool | None, detail: str = "") -> bool:
        self.rows.append(({True: "ok", False: "FAIL", None: "warn"}[ok], name, detail))
        return bool(ok)

    @property
    def failed(self) -> list[str]:
        return [name for mark, name, _ in self.rows if mark == "FAIL"]

    def print(self) -> None:
        width = max(len(name) for _, name, _ in self.rows)
        for mark, name, detail in self.rows:
            print(f"  {mark:<4}  {name:<{width}}  {detail}")


def verify_zip(zip_path: Path, name: str | None = None, input_hashes: bool = True,
               kit_files: dict[str, tuple[str, int]] | None = None) -> Checks:
    c = Checks()
    kit_files = kit_files if kit_files is not None else read_kit_files()
    try:
        z = zipfile.ZipFile(zip_path)
    except (OSError, zipfile.BadZipFile) as e:
        c.add("the zip opens", False, str(e))
        return c
    with z:
        infos = z.infolist()
        tops = {i.filename.split("/", 1)[0] for i in infos}
        top = name or (sorted(tops)[0] if tops else "")
        c.add("the zip opens", True, f"{len(infos)} entries, {zip_path.stat().st_size / 1e9:.2f} GB")
        outside = [i.filename for i in infos if not i.filename.startswith(top + "/")]
        c.add(f"everything is in one folder {top}/", not outside, f"outside: {outside[:3]}" if outside else "")
        files = {i.filename[len(top) + 1:]: i for i in infos
                 if i.filename.startswith(top + "/") and not i.is_dir()}

        required = REQUIRED + sorted(p for p in kit_files if p.startswith(MODEL_DIR + "/"))
        missing = [p for p in required if p not in files]
        c.add("layout: every required file is there", not missing, f"missing: {missing}" if missing else f"{len(required)} files")
        junk = [p for p in files if ({"__pycache__", ".pytest_cache"} & set(p.split("/")[:-1]))
                or (not p.startswith("python/") and "tests" in p.split("/")[:-1])]
        c.add("no tests or __pycache__ folders", not junk, f"{junk[:3]}" if junk else "")
        stray = [p for p in files if is_weights(p) and p not in kit_files and not p.startswith("python/")]
        c.add("no voice models or voices but the kit's own", not stray, f"{stray[:3]}" if stray else "")

        # Every member read whole: zipfile checks its CRC at the end. Hashes in the same pass.
        texts: dict[str, str] = {}
        hashes: dict[str, str] = {}
        bad_crc: list[str] = []

        def text_of(rel: str) -> str:
            """A member's text ('' when it is damaged: the CRC check has failed it already)."""
            if rel not in texts and rel in hashes:
                texts[rel] = z.read(files[rel]).decode("utf-8", "replace")
            return texts.get(rel, "")

        for rel, info in sorted(files.items()):
            h = hashlib.sha256()
            data = bytearray() if rel in TEXT_FILES else None
            try:
                with z.open(info) as f:
                    while chunk := f.read(1 << 20):
                        h.update(chunk)
                        if data is not None:
                            data += chunk
            except (zipfile.BadZipFile, OSError, EOFError, zlib.error) as e:
                bad_crc.append(f"{rel} ({e})")
                continue
            hashes[rel] = h.hexdigest()
            if data is not None:
                texts[rel] = data.decode("utf-8", "replace")
        c.add("every file's CRC is right", not bad_crc, f"bad: {bad_crc[:3]}" if bad_crc else f"{len(files)} files read")

        # The app is big: only the head of it is read again, for its PE header.
        machine = None
        if APP_EXE in hashes:
            with z.open(files[APP_EXE]) as f:
                machine = pe_machine(f.read(4096))
        c.add("the app is a 64-bit Windows exe", machine == 0x8664,
              "missing" if APP_EXE not in files else "damaged" if APP_EXE not in hashes
              else "not a PE file" if machine is None else f"machine 0x{machine:04x}")

        manifest = {}
        for line in texts.get("kit-manifest.txt", "").splitlines():
            m = re.match(r"^(\d+) (.+)$", line.rstrip("\r"))
            if m:
                manifest[m.group(2)] = int(m.group(1))
        listed = {p: i.file_size for p, i in files.items() if p != "kit-manifest.txt"}
        not_in_zip = sorted(set(manifest) - set(listed))
        not_listed = sorted(set(listed) - set(manifest))
        wrong = sorted(p for p in set(manifest) & set(listed) if manifest[p] != listed[p])
        detail = "; ".join(f"{what}: {items[:3]}" for what, items in
                           (("listed, not in the zip", not_in_zip), ("in the zip, not listed", not_listed),
                            ("wrong size", wrong)) if items)
        c.add("kit-manifest.txt matches the zip, both ways", bool(manifest) and not detail,
              detail or f"{len(manifest)} files")

        dll_sum = texts.get("bridge/dist/kafka_sapi.dll.sha256", "").split()
        c.add("kafka_sapi.dll matches its .sha256", bool(dll_sum) and dll_sum[0].lower() == hashes.get("bridge/dist/kafka_sapi.dll"),
              hashes.get("bridge/dist/kafka_sapi.dll", "missing"))

        if input_hashes:
            for prefix, what in (("wheels/", "wheels"), (MODEL_DIR + "/", "model files")):
                wanted = {p: v for p, v in kit_files.items() if p.startswith(prefix)}
                differ = [p for p, (digest, size) in wanted.items()
                          if p in files and (hashes.get(p) != digest or files[p].file_size != size)]
                built = [p for p in differ if p.startswith("wheels/") and wheel_name_version(p)[0] in SDIST_BUILT]
                differ = [p for p in differ if p not in built]
                c.add(f"{what} are kit v3's, by SHA-256", not differ, f"differ: {differ[:3]}" if differ else f"{len(wanted)} files")
                if built:
                    c.add("wheels built from source", None, f"{built}: built from the pinned source, file dates differ")
            differ = [n for n in RUNTIME_FILES if hashes.get(f"app/{n}") != kit_files.get(f"app/{n}", ("",))[0]]
            c.add("ONNX Runtime, DirectML and their licences are the pinned ones", not differ, ", ".join(differ))
            vc = kit_files.get("vcredist/vc_redist.x64.exe")
            if vc and "vcredist/vc_redist.x64.exe" in files:
                c.add("vc_redist.x64.exe is kit v3's", True if hashes["vcredist/vc_redist.x64.exe"] == vc[0] else None,
                      "" if hashes["vcredist/vc_redist.x64.exe"] == vc[0] else "newer from Microsoft (it is updated in place)")

        lock_text = texts.get("wheels/requirements-lock.txt", "")
        lock = {}
        for line in lock_text.splitlines():
            line = line.split("#", 1)[0].strip()
            if "==" in line:
                n, v = line.split("==", 1)
                lock[norm(n)] = v.strip()
        wheels = [p.split("/", 1)[1] for p in files if p.startswith("wheels/") and p.endswith(".whl")]
        problems = check_lock_against_wheels(lock, wheels)
        c.add("every lock entry has its wheel, and no stray wheels", bool(lock) and not problems, "; ".join(problems[:3]))

        # Markers of the fixes made after real installs failed (see the history in the repository).
        install = texts.get("install/install.ps1", "")
        doctor = texts.get("install/doctor.ps1", "")
        common = texts.get("install/common.ps1", "")
        c.add("fix 1: Python is bundled (winget could not install it)",
              all(f"python/{f}" in files for f in PYTHON_FILES))
        c.add("fix 2: the install checks the voice and the tray is there",
              "Get-VoiceChecks" in install and "Get-VoiceChecks" in doctor
              and "install/kafka_tray.py" in files and "install/tray-helper.ps1" in files
              and "install/tutorial.html" in files)
        c.add("fix 3: PyTorch is pinned to 2.10.0+cu128",
              lock.get("torch") == "2.10.0+cu128" and lock.get("torchaudio") == "2.10.0+cu128"
              and lock.get(qwen_inference.PACKAGE) == qwen_inference.VERSION
              and lock.get(transformers_backport.PACKAGE) == transformers_backport.VERSION
              and lock.get(accelerate_backport.PACKAGE) == accelerate_backport.VERSION
              and not qwen_inference.RETIRED_PACKAGES.intersection(lock),
              f"torch {lock.get('torch')}, torchaudio {lock.get('torchaudio')}, "
              f"qwen {lock.get(qwen_inference.PACKAGE)}, Transformers {lock.get(transformers_backport.PACKAGE)}, "
              f"Accelerate {lock.get(accelerate_backport.PACKAGE)}, retired {sorted(qwen_inference.RETIRED_PACKAGES.intersection(lock))}")
        c.add("fix 4: stopping a server that is already gone is not an error", "it may be gone by now" in common)
        c.add("fix 5: the server writes its output to server_console.log",
              "server_console.log" in texts.get("server/kafka_server.py", ""))
        quoted = []
        for rel in files:
            if rel.startswith("install/") and rel.endswith(".ps1"):
                text = text_of(rel)
                quoted += [f"{rel}:{n}" for n, line in enumerate(text.splitlines(), 1) if PY_C_DOUBLE_QUOTE.search(line)]
        c.add("fix 6: no python -c code with a double quote (Doctor)", not quoted, ", ".join(quoted[:3]))
        httpd = texts.get("server/kafkatts/httpd.py", "")
        c.add("fix 7: a broken server exits and backs off", "restarts_file" in httpd and "_exit_later" in httpd)
        piper = [rel for rel in files if rel.startswith("server/kafkatts/") and rel.endswith(".py")
                 and "piper" in text_of(rel).lower()]
        c.add("Piper fallback: the server can speak with Piper on the CPU",
              bool(piper) and "piper/en_US-kafka-medium.onnx" in files and "piper-tts" in lock,
              ", ".join(piper[:3]))
    return c


def cmd_verify(args) -> int:
    path = Path(args.zip)
    c = verify_zip(path, args.name, input_hashes=not args.no_input_hashes)
    print(f"Checks of {path}:")
    c.print()
    if c.failed:
        print(f"FAILED: {', '.join(c.failed)}")
        return 1
    print("the kit is complete and sound")
    return 0


# ---- split ----------------------------------------------------------------------------------------

def joiner_cmd(zip_name: str, parts: list[tuple[str, int]], zip_sha256: str, zip_size: int,
               *, native_unpacked: int | None = None) -> str:
    """Join-Kafka-kit.cmd: checks every part's size, joins them with copy /b, checks the SHA-256
    with certutil, and says what to do next. Sizes are compared as text: cmd's numbers stop at 2 GB."""
    join_gb = zip_size // 1024 ** 3 + 1
    if native_unpacked is None:
        # Alpha installs its own Python environment and models.
        total_gb = 2 * join_gb + 13
    else:
        # Allow one extracted tree and one fresh copy in Program Files,
        # plus the installer's extra GiB for staging and runtime setup.
        tree_gb = (native_unpacked + (1 << 30) - 1) >> 30
        total_gb = join_gb + 2 * tree_gb + 1
    n = len(parts)
    lines = [
        "@echo off",
        "rem Joins the downloaded parts of the Kafka voice kit into one zip and checks it.",
        "rem Written by tools/kit.py split. Double-click it in the folder with the parts.",
        "setlocal EnableExtensions DisableDelayedExpansion",
        'cd /d "%~dp0"',
        "title Join the Kafka voice kit",
        f'set "ZIP={zip_name}"',
        f'set "HASH={zip_sha256}"',
        f'set "JOIN_GB={join_gb}"',
        f'set "TOTAL_GB={total_gb}"',
        'set "QUIET="',
        'if "%KAFKA_JOIN_NONINTERACTIVE%"=="1" set "QUIET=1"',
        "echo.",
        f"echo   Kafka voice kit: joining {n} parts into %ZIP%",
        "echo   in %CD%",
        "echo.",
        "rem Joined before (perhaps the parts were deleted since): only check it again.",
        'if not exist "%ZIP%" goto parts',
        "echo   %ZIP% is already here: checking it.",
        "call :check",
        "if defined OK goto done",
        'del /f /q "%ZIP%" >nul 2>&1',
        ":parts",
    ]
    for part, size in parts:
        lines.append(f'call :part "{part}" {size} || goto failed')
    lines += [
        f"echo   all {n} parts are here, and each is complete.",
        'set "FREE_GB="',
        "rem Free space on this folder's drive, in whole GB (nothing on a network folder: then no check).",
        "for /f %%G in ('powershell -NoProfile -Command \"[Math]::Floor((Get-Item .).PSDrive.Free / 1GB)\" 2^>nul') do set \"FREE_GB=%%G\"",
        "if not defined FREE_GB goto join",
        "if %FREE_GB% GEQ %JOIN_GB% goto roomy",
        "echo.",
        "echo   There is not enough free space on %~d0: joining needs %JOIN_GB% GB and there is %FREE_GB% GB.",
        "echo   Empty the Recycle Bin and delete what you do not need, then double-click this file again.",
        "goto failed",
        ":roomy",
        "if %FREE_GB% GEQ %TOTAL_GB% goto join",
        "echo   Note: %~d0 has %FREE_GB% GB free. Joining needs %JOIN_GB% GB, and unzipping and installing",
        "echo   need about %TOTAL_GB% GB in all: you may have to delete the parts afterwards (it offers to).",
        ":join",
        "echo.",
        "echo   Joining the parts. This takes a few minutes: wait.",
        f"copy /b {'+'.join(chr(34) + p + chr(34) for p, _ in parts)} \"%ZIP%\" >nul",
        "if errorlevel 1 goto copyfailed",
        "echo   Checking the joined file. This takes a few minutes too.",
        "call :check",
        "if defined OK goto done",
        "echo.",
        "echo   The joined file is damaged: its SHA-256 is",
        "echo     %GOT%",
        "echo   and should be",
        "echo     %HASH%",
        "echo   One of the parts is damaged although its size is right. Delete all the parts and",
        "echo   %ZIP%, download every part again into this folder, and double-click this file again.",
        'del /f /q "%ZIP%" >nul 2>&1',
        "goto failed",
        ":copyfailed",
        "echo.",
        "echo   Joining the parts failed: is the disk full? Free some space and double-click this file again.",
        'del /f /q "%ZIP%" >nul 2>&1',
        "goto failed",
        ":done",
        "echo.",
        "echo   ==============================================================",
        "echo   The kit is complete and checked: %ZIP%",
        "echo.",
        "echo   Next:",
        "echo   1. Right-click %ZIP% and choose Extract All..., then click Extract.",
        "echo      Wait until it finishes: it is big, a few minutes.",
        "echo   2. Open the folder it made, and double-click Install Kafka.",
        "echo   ==============================================================",
        "echo.",
        "if defined QUIET exit /b 0",
    ]
    # Offer to delete the parts (only those that are still here).
    lines += [
        f'if not exist "{parts[0][0]}" goto finish',
        'set "ANSWER="',
        f'set /p "ANSWER=  Delete the {n} part files now to free {join_gb} GB? They are not needed any more. Y/N: "',
        'if /i not "%ANSWER%"=="Y" goto finish',
    ]
    for part, _ in parts:
        lines.append(f'del /f /q "{part}" >nul 2>&1')
    lines += [
        "echo   Deleted the parts.",
        ":finish",
        "echo.",
        "pause",
        "exit /b 0",
        "",
        ":failed",
        "echo.",
        "echo   The kit is NOT ready: do what it says above, then double-click this file again.",
        "echo.",
        "if not defined QUIET pause",
        "exit /b 1",
        "",
        "rem :part <file> <size> - the part is here and has exactly its size (compared as text).",
        ":part",
        'if exist "%~1" goto partsize',
        "echo   MISSING: %~1",
        "echo   Download %~1 again, into this same folder: %CD%",
        "exit /b 1",
        ":partsize",
        'if "%~z1"=="%~2" exit /b 0',
        "echo   INCOMPLETE: %~1 is %~z1 bytes and should be %~2 bytes: it did not download completely.",
        "echo   Delete it, and download %~1 again, into this same folder: %CD%",
        "exit /b 1",
        "",
        "rem :check - sets OK when the zip's SHA-256 is the expected one, GOT to the one found.",
        ":check",
        'set "OK="',
        'set "GOT=none: certutil could not read the file"',
        "for /f \"delims=\" %%L in ('certutil -hashfile \"%ZIP%\" SHA256 2^>nul') do call :hashline \"%%L\"",
        "exit /b 0",
        ":hashline",
        'set "LINE=%~1"',
        "rem certutil's other lines (the title, the result) have a colon; older Windows puts spaces in the hash.",
        'if not "%LINE::=%"=="%LINE%" exit /b 0',
        'set "LINE=%LINE: =%"',
        'set "GOT=%LINE%"',
        'if /i "%LINE%"=="%HASH%" set "OK=1"',
        "exit /b 0",
    ]
    text = "\r\n".join(lines) + "\r\n"
    text.encode("ascii")  # cmd reads the file in the console's code page: ASCII only
    return text


def one_line_paragraphs(text: str) -> str:
    """The text with each paragraph and list item on one line: GitHub's release page shows every line break."""
    out: list[str] = []
    code = False
    for line in text.split("\n"):
        fence = line.startswith("```")
        starts = code or fence or not line.strip() or re.match(r"\s*(#|\||[-*] |\d+\. )", line)
        if starts or not out or not out[-1].strip() or re.match(r"#|\||```", out[-1]):
            out.append(line)
        else:
            out[-1] += " " + line.strip()
        code = code != fence
    return "\n".join(out)


def release_notes(zip_name: str, parts: list[tuple[str, int]], zip_sha256: str, zip_size: int, version: str) -> str:
    from kit_release import is_beta, title

    join_gb = zip_size // 1024 ** 3 + 1
    rows = "\n".join(f"| `{p}` | {s / 1024 ** 3:.2f} GB |" for p, s in parts)
    heading = title(version)
    if is_beta(version):
        return one_line_paragraphs(f"""# {heading}

This full kit brings the SoVITS voice and its runtime together. There is no small update for this trial.
The Beta runs without Python. Qwen3-TTS, LuxTTS and Python voice engines are available in the earlier Alpha kits.

## Trying the kit

1. Use a Windows test machine. Save a snapshot first so you can restore the Alpha after the trial.
2. Extract the dry-run artifact into an empty folder. Keep every numbered part with `{JOINER}`.
3. Run `{JOINER}` to check the parts and join them into `{zip_name}`.
4. Choose **Extract All** on that zip. Close World of Warcraft before running the installer in the extracted folder.

The filenames use `{version}` so older updaters recognise a newer kit. Apps up to 0.13.7 may show
`Alpha {version.removeprefix("kit-").removeprefix("v")}` in the update card. The optional Rust updater
in 0.13.6 and 0.13.7 expects the old repository address. For this trial, use the full kit above.

## Files

| File | Size |
| --- | --- |
{rows}

The SHA-256 of `{zip_name}` ({zip_size} bytes) is `{zip_sha256}`.
""")
    return one_line_paragraphs(f"""# {heading}

World of Warcraft's chat, read aloud in Kafka's voice, made on your own NVIDIA graphics card. For the
[Spoken Players - Chat TTS](https://www.curseforge.com/wow/addons/spoken-players-chat-tts) addon. By TJX.

**Is Koaxia TTS on your PC already?** Open it, click the download arrow at the top right, then
**Download update**. You need nothing from this page.

## What you need

- Windows 10 or 11 (64-bit) and an NVIDIA graphics card, RTX 20-series or newer, with a recent driver.
- About {2 * join_gb + 13} GB free on C: while installing. The voice keeps about 13 GB.
- World of Warcraft with the Spoken Players - Chat TTS addon.

The kit has everything else in it: Python, PyTorch, the Qwen3-TTS 1.7B voice model, Kafka's Piper voice
and the Visual C++ runtime. The app's window needs Microsoft Edge WebView2, which Windows 11 and most
Windows 10 PCs have; if yours does not, the installer downloads it.

## The easy way: one line in PowerShell

Close World of Warcraft. Click Start, type **PowerShell** and press Enter. Paste this line and press
Enter:

```
irm https://raw.githubusercontent.com/T-J-X/Koaxia-TTS/main/get-kafka.ps1 | iex
```

It downloads the kit (about {join_gb} GB), checks it and opens the installer. Click **Yes** when Windows
asks to allow changes, then **Install**. If the download stops, paste the same line again: it carries on
where it was. If something else stops it, it says why and what to do.

## By hand, if the line does not work

GitHub only takes files under 2 GB, so the kit comes in {len(parts)} parts, plus a small file that puts them back
together. The parts need another {join_gb} GB of room until you delete them.

1. Make a new, empty folder, for example `Kafka` in your Downloads.
2. Under **Assets** below, click each of these files to download it, and save every one into that
   same folder:
   - every part: {", ".join(f"`{p}`" for p, _ in parts)}
   - and `{JOINER}` (shown as "{JOINER_LABEL}").

   If the browser warns that a file "isn't commonly downloaded" or "may be dangerous", choose
   **Keep** (in Edge: the three dots next to the file, then Keep, then Show more, then Keep anyway).
   Wait until every download has finished.
3. Double-click `{JOINER}` in that folder. If a blue "Windows protected your PC" box appears, click
   **More info**, then **Run anyway**. If Windows asks "Do you want to run this file?", click **Run**.
   It checks every part, joins them into `{zip_name}`, checks the result, and offers to delete the
   parts. If a part is missing or did not download completely, it names it: download that one again
   into the same folder and double-click `{JOINER}` again.
4. When it says the kit is complete: right-click `{zip_name}` and choose **Extract All...**, then
   **Extract**, and wait (it is big).
5. Close World of Warcraft. Open the folder it made and double-click **Install Kafka**, then click
   **Install** in the window that opens. `READ ME FIRST.txt` in the same folder has every step. Kafka
   speaks at the end, and the Koaxia K by the clock then shows whether her voice is ready.

## Files

| File | Size |
| --- | --- |
{rows}

SHA-256 of `{zip_name}` ({zip_size} bytes):
`{zip_sha256}`
""")


def cmd_split(args) -> int:
    from kit_release import check_beta_zip, is_beta

    src = Path(args.zip).resolve()
    try:
        check_beta_zip(src, args.version)
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        print(f"Cannot split the Beta kit. {error}", file=sys.stderr)
        return 1
    out = Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    part_bytes = args.part_bytes or args.part_mb * 1024 * 1024
    if part_bytes >= PART_LIMIT:
        print(f"parts must be under 2 GiB ({PART_LIMIT} bytes)", file=sys.stderr)
        return 1
    whole = hashlib.sha256()
    parts: list[tuple[str, int]] = []
    sums: list[tuple[str, str]] = []
    with open(src, "rb") as f:
        index = 0
        while True:
            index += 1
            name = f"{src.name}.{index:03d}"
            h = hashlib.sha256()
            size = 0
            with open(out / name, "wb") as part:
                while size < part_bytes:
                    chunk = f.read(min(1 << 22, part_bytes - size))
                    if not chunk:
                        break
                    part.write(chunk)
                    h.update(chunk)
                    whole.update(chunk)
                    size += len(chunk)
            if size == 0:
                (out / name).unlink()
                break
            parts.append((name, size))
            sums.append((h.hexdigest(), name))
            print(f"  {name}: {size} bytes", flush=True)
    zip_sha256 = whole.hexdigest()
    zip_size = sum(s for _, s in parts)
    if zip_size != src.stat().st_size:
        print("the parts do not add up to the zip", file=sys.stderr)
        return 1
    # For get-kafka.ps1: the zip's and every part's size and SHA-256, and the room the kit takes unpacked.
    try:
        with zipfile.ZipFile(src) as z:
            unpacked = sum(i.file_size for i in z.infolist())
    except zipfile.BadZipFile:  # the tests split plain bytes
        unpacked = zip_size
    joiner = joiner_cmd(src.name, parts, zip_sha256, zip_size,
                        native_unpacked=unpacked if is_beta(args.version) else None)
    (out / JOINER).write_bytes(joiner.encode("ascii"))
    sums.insert(0, (zip_sha256, src.name))
    sums.append((hashlib.sha256(joiner.encode("ascii")).hexdigest(), JOINER))
    (out / "SHA256SUMS.txt").write_text("".join(f"{d}  {n}\n" for d, n in sums))
    (out / "release-notes.md").write_text(release_notes(src.name, parts, zip_sha256, zip_size, args.version))
    kit_json = {"version": args.version, "zip": src.name, "size": zip_size, "sha256": zip_sha256, "unpacked": unpacked,
                "parts": [{"name": n, "size": s, "sha256": d} for (n, s), (d, _) in zip(parts, sums[1:])]}
    (out / "kit.json").write_text(json.dumps(kit_json, indent=1) + "\n")
    print(f"{len(parts)} parts, {JOINER}, SHA256SUMS.txt, kit.json and release-notes.md in {out}")
    print(f"sha256 {zip_sha256}")
    if args.remove_zip:
        src.unlink()
    return 0


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="command", required=True)
    s = sub.add_parser("check-remote", help="compare the sources' hashes with kit v3's, without big downloads")
    s.add_argument("--model-revision", default=MODEL_REVISION)
    s.set_defaults(func=cmd_check_remote)
    s = sub.add_parser("fetch", help="download and check every input")
    s.add_argument("--out", required=True)
    s.add_argument("--model-revision", default=MODEL_REVISION)
    s.set_defaults(func=cmd_fetch)
    s = sub.add_parser("runtime", help="put ONNX Runtime and DirectML into a folder")
    s.add_argument("--out", required=True)
    s.set_defaults(func=cmd_runtime)
    s = sub.add_parser("verify", help="check a built kit zip")
    s.add_argument("zip")
    s.add_argument("--name", help="the kit's top folder (default: the zip's)")
    s.add_argument("--no-input-hashes", action="store_true", help="skip comparing wheels and model to kit-files.sha256")
    s.set_defaults(func=cmd_verify)
    s = sub.add_parser("split", help="cut the zip into release parts and write the joiner")
    s.add_argument("zip")
    s.add_argument("--out", required=True)
    s.add_argument("--part-mb", type=int, default=1900)
    s.add_argument("--part-bytes", type=int, help="part size in bytes (tests)")
    s.add_argument("--version", default="v4")
    s.add_argument("--remove-zip", action="store_true", help="delete the zip once split (saves disk)")
    s.set_defaults(func=cmd_split)
    args = p.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())

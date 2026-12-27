"""Build and independently read back a native Beta trial. Run only on the build host.

The archive is an allowlist. No walk of an install, checkout, cache or personal voice folder
selects what will ship. Every public voice file is pinned, including the encoded reference.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import zipfile

import bridge_dll
import kit
import kit_release
import native_notices as notices
import sovits_bundle

ROOT = kit.ROOT
PUBLIC = "voices/sovits-v2pro/"
PARTS = "native-files.sha256"
SIZES = "kit-manifest.txt"
STAMP = "kit-version.txt"
HELPER = "koaxia-phonemes.exe"
KEPT = (PUBLIC, "piper/")
BUILD_ID = b"Koaxia native kit 1 | --install --server --voice-worker --backup-voice"
TEST_HOOKS = (b"KAFKA_APP_TEST_", b"KAFKA_TTS_TEST_", b"remote-debugging")
COPY = {
    "Install.cmd": "install/native/Install.cmd",
    "Install Kafka.cmd": "install/native/Install.cmd",
    "READ ME FIRST.txt": "install/native/README.txt",
    "install/Install.cmd": "install/native/Install.cmd",
    "install/install.ps1": "install/native/install.ps1",
    "install/Uninstall.cmd": "install/native/Uninstall.cmd",
    "install/tutorial.html": "install/native/tutorial.html",
    "install/setup-window.txt": "install/setup-window.txt",
    "server/lexicon.txt": "server/lexicon.txt",
    "bridge/dist/kafka_sapi.dll": "bridge/dist/kafka_sapi.dll",
    "bridge/dist/kafka_sapi.dll.sha256": "bridge/dist/kafka_sapi.dll.sha256",
    "phonemes/COPYING": "phonemes/COPYING",
    "piper/README.md": "install/native/PIPER.md",
}


def version(text: str) -> str:
    result = kit_release.plan(text, ["kit-v0.13.8"], channel="alpha", small_update=False, dry_run=True)
    if not result.beta:
        raise ValueError("Only Beta numbers belong in the native builder")
    return result.version


def safe(name: str) -> bool:
    """One portable spelling per file. Even a pin cannot introduce an interpreter."""
    reserved = {"con", "prn", "aux", "nul", *(f"{stem}{i}" for stem in ("com", "lpt") for i in range(1, 10))}
    for part in name.lower().split("/"):
        if (not re.fullmatch(r"[a-z0-9_+ .-]+", part) or part != part.strip(" .")
                or part.split(".")[0].rstrip() in reserved or part in {"venv", "wheels", "__pycache__"}
                or part.startswith("python") or part.endswith((".py", ".pyw", ".pyc", ".pyo", ".pyz", ".pyd", ".whl"))):
            return False
    return True


def linked(path: Path) -> bool:
    path = path.absolute()
    return any(p.is_symlink() or (hasattr(p, "is_junction") and p.is_junction()) for p in (path, *path.parents))


def regular(path: Path) -> None:
    if linked(path) or not path.is_file() or not path.stat().st_size:
        raise ValueError(f"Missing, linked or empty kit input: {path.name}")


def exact(folder: Path, names) -> None:
    if linked(folder) or not folder.is_dir() or {p.name for p in folder.iterdir()} != set(names):
        raise ValueError(f"Unexpected or missing inputs in {folder.name}")


def pins(stem: str) -> dict[str, tuple[str, int]]:
    items = {}
    for line in (kit.INPUTS / (stem + ".sha256")).read_text(encoding="ascii").splitlines():
        sha, size, name = line.split(None, 2)
        if (not safe(name) or name.casefold() in {p.casefold() for p in items}
                or not re.fullmatch("[a-f0-9]{64}", sha) or not size.isdecimal() or not int(size)):
            raise ValueError(f"Invalid entry in {stem}")
        items[name] = sha, int(size)
    if not items:
        raise ValueError(f"Empty pin file: {stem}")
    return items


@dataclass(frozen=True)
class File:
    data: Path | bytes
    sha: str
    size: int

    @staticmethod
    def read(data: Path | bytes, expected: tuple[str, int] | None = None) -> File:
        if isinstance(data, Path):
            regular(data)
            sha, size = kit.sha256_file(data)
        else:
            sha, size = hashlib.sha256(data).hexdigest(), len(data)
        if expected is not None and (sha, size) != expected:
            name = data.name if isinstance(data, Path) else "metadata"
            raise ValueError(f"Changed kit input: {name}")
        return File(data, sha, size)


def player_loader(data: bytes) -> None:
    """Expect the same static release and System32 dependency search as the Windows app checks."""
    try:
        libraries = set(sovits_bundle.imports(data))
        if not libraries:
            raise ValueError("The release app has no Windows imports")
        for dll in sorted(libraries):
            if dll == "webview2loader.dll" or dll.startswith(("vcruntime", "msvcp", "libgcc", "libwinpthread")):
                raise ValueError(f"The app needs an external {dll} at startup")
        pe = struct.unpack_from("<I", data, 0x3C)[0]
        optional = pe + 24
        length = struct.unpack_from("<H", data, pe + 20)[0]
        # In PE32+ the load-configuration directory is entry 10. Check
        # both lengths before trusting its DependentLoadFlags field.
        if length >= 112 + 11 * 8 and struct.unpack_from("<I", data, optional + 108)[0] > 10:
            rva, size = struct.unpack_from("<II", data, optional + 112 + 10 * 8)
            sections = struct.unpack_from("<H", data, pe + 6)[0]
            for i in range(sections):
                start, count, offset = struct.unpack_from("<III", data, optional + length + i * 40 + 12)
                if (rva and size >= 0x50 and start <= rva and rva + size <= start + count
                        and offset + count <= len(data)):
                    at = offset + rva - start
                    declared = struct.unpack_from("<I", data, at)[0]
                    flags = struct.unpack_from("<H", data, at + 0x4E)[0]
                    if 0x50 <= declared <= size and flags == 0x800:
                        return
                    break
    except (struct.error, UnicodeDecodeError) as e:
        raise ValueError("Unreadable Windows app headers") from e
    raise ValueError("The release app needs DependentLoadFlags 0x800")


def image(path: Path, *, app: bool = False) -> None:
    regular(path)
    data = path.read_bytes()
    if kit.pe_machine(data) != 0x8664:
        raise ValueError(f"Expected a Windows x64 executable: {path.name}")
    if app:
        if any(flag in data or flag.decode().encode("utf-16-le") in data for flag in TEST_HOOKS):
            raise ValueError("Test hooks in the release app")
        if BUILD_ID not in data:
            raise ValueError("Incomplete native app")
        player_loader(data)


def helper_files(folder: Path) -> dict[str, File]:
    exact(folder, [HELPER, HELPER + ".sha256", "espeak-ng-data"])
    program, checksum = folder / HELPER, folder / (HELPER + ".sha256")
    regular(checksum)
    image(program)
    exe = File.read(program)
    if checksum.read_text(encoding="ascii").strip() != f"{exe.sha}  {HELPER}":
        raise ValueError("Wrong phoneme helper from the Windows build")
    result = {"phonemes/" + HELPER: exe}
    data = folder / "espeak-ng-data"
    lines = (ROOT / "phonemes/native/data.sha256").read_text(encoding="ascii").splitlines()
    hashes = {name: sha for sha, name in (line.split() for line in lines)}
    if not hashes or len(hashes) != len(lines):
        raise ValueError("Invalid helper data inventory")
    exact(data, hashes)
    for name, sha in hashes.items():
        item = File.read(data / name)
        if item.sha != sha:
            raise ValueError(f"Different phoneme data: {name}")
        result["phonemes/espeak-ng-data/" + name] = item
    return result


def bundle_helper(folder: Path, out: Path) -> None:
    """Retain the compiler input, third-party terms and checksum with this executable."""
    helper_files(folder)
    out.mkdir()
    notices.helper_terms(out, notices.HELPER / "target/native" / notices.ARCHIVE)
    shutil.copytree(folder, out / "phonemes")
    helper_files(out / "phonemes")


def terms(root: Path) -> dict[str, File]:
    """The helper's source stays beside the download. Check it before building and again at verification."""
    folder = root / "notices"
    texts = pins("native-terms")
    exact(folder, [*texts, "Rust-library.html", "Source.sha256"])
    result = {"notices/" + name: File.read(folder / name, pin) for name, pin in texts.items()}
    toolchain = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    library = toolchain / "share/doc/rust/COPYRIGHT-library.html"
    result["notices/Rust-library.html"] = File.read(folder / "Rust-library.html", kit.sha256_file(library))
    source = root / notices.SOURCE
    index = f"{File.read(source).sha}  {notices.SOURCE}\n".encode()
    result["notices/Source.sha256"] = File.read(folder / "Source.sha256", (notices.digest(index), len(index)))
    notices.check_source(source)
    return result


def check_reference() -> None:
    for name, pin in pins("native-reference").items():
        File.read(ROOT / name, pin)


def public_voice(folder: Path, qualification_version=None) -> dict[str, File]:
    """Use the same reviewed pins in the export rehearsal and the final archive."""
    check_reference()
    from beta_qualification import inventory
    voice = inventory(pins, qualification_version)
    exact(folder, voice)
    files = {}
    changed = []
    for name, pin in voice.items():
        item = File.read(folder / name)
        if (item.sha, item.size) != pin:
            changed.append(f"{name}: expected {pin[0]} ({pin[1]} bytes), "
                           f"got {item.sha} ({item.size} bytes)")
        files[PUBLIC + name] = item
    if changed:
        # These are reviewed public files only. Report all mismatches rather
        # than hiding any graph drift behind the first changed reference file.
        raise ValueError("Changed kit input: " + "; ".join(changed))
    return files


def public_stage_digest(stage: str, shape: tuple[int, ...], dtype: str, data: bytes) -> None:
    # Never log the values, audio, transcript, paths or embeddings in the public CI log.
    print(f"Public reference stage: {stage} shape={shape} dtype={dtype} "
          f"sha256={hashlib.sha256(data).hexdigest()}", flush=True)


def check_public_source(source: Path) -> None:
    # Recheck the downloader's allowlist before enabling stage digests, including when this
    # command is called directly rather than through the controlled build script.
    from fetch_sovits_weights import FILES, PLUS_CHECKPOINT

    for _, name, digest, size in FILES:
        if name != PLUS_CHECKPOINT:
            File.read(source / name, (digest, size))


def export_voice(source: Path, out: Path, qualification_version=None) -> None:
    """Only for the kit builder. Keep the starter pack and player inference unchanged."""
    if linked(out) or out.exists():
        raise ValueError("The exported voice needs a new directory")
    check_reference()
    # Set the dispatch controls before importing any numerical library. One thread alone
    # still gives different speaker embeddings on AVX2 and AVX-512.
    if "torch" in sys.modules or "numpy" in sys.modules:
        raise ValueError("Run export-voice in a fresh process")
    check_public_source(source)
    os.environ.update(OMP_NUM_THREADS="1", MKL_NUM_THREADS="1", OPENBLAS_NUM_THREADS="1",
                      MKL_CBWR="COMPATIBLE", ATEN_CPU_CAPABILITY="default", TOKENIZERS_PARALLELISM="false")
    if qualification_version is not None:
        from beta_qualification import require_environment
        require_environment()
    import torch

    if qualification_version is not None and (torch.__version__ != "2.8.0+cpu" or torch.version.cuda is not None):
        raise ValueError("Expected pinned CPU-only qualification exporter")
    torch.backends.mkldnn.enabled = False
    if torch.get_num_threads() != 1 or torch.backends.cpu.get_cpu_capability() != "NO AVX":
        raise ValueError("The build requires the single-threaded baseline x86 CPU kernels")
    cpu = platform.processor() or platform.machine()
    if sys.platform == "linux":
        try:
            lines = Path("/proc/cpuinfo").read_text(encoding="ascii", errors="replace").splitlines()
        except OSError:
            lines = []
        for line in lines:
            if line.startswith("model name") and ":" in line:
                cpu = line.split(":", 1)[1].strip()
                break
    print(f"Public export host: {platform.system()} {platform.machine()}, CPU {cpu}, "
          f"Python {platform.python_version()}, PyTorch {torch.__version__}")
    print(torch.__config__.parallel_info())
    import export_sovits_onnx
    magnitude = None
    if qualification_version is not None:
        from beta_qualification import VERSION, candidate_magnitude
        if qualification_version != VERSION:
            raise ValueError("Unknown qualification version")
        magnitude = candidate_magnitude

    if export_sovits_onnx.main(["--gpt-sovits", str(source), "--out", str(out),
                                "--two-graphs", "--fp16", "--int8", "--verify"],
                               diagnostic=public_stage_digest, magnitude=magnitude):
        raise ValueError("The exported graphs failed the PyTorch comparisons")
    voice = json.loads((out / "voice.json").read_text(encoding="utf-8"))
    for field in ("prompt", "ge"):
        value = voice[field]
        public_stage_digest(f"voice.{field}.json", (len(value),), "json",
                            json.dumps(value).encode("utf-8"))
    files = public_voice(out, qualification_version)
    print(f"Verified {len(files)} public voice files against the reviewed hashes.")


def payload(root: Path, app: Path, qualification_version=None) -> dict[str, File]:
    """Reopen every expected file. Unrelated material in the voice or binary directories is an error."""
    if bridge_dll.problems():
        raise ValueError("The committed bridge is stale or damaged")
    image(app, app=True)
    result = {name: File.read(ROOT / rel) for name, rel in COPY.items()}
    result[kit.APP_EXE] = File.read(app)
    runtime = kit.read_kit_files()
    exact(root / "runtime", kit.RUNTIME_FILES)
    for name in kit.RUNTIME_FILES:
        result["app/" + name] = File.read(root / "runtime" / name, runtime["app/" + name])
    redist = "vcredist/vc_redist.x64.exe"
    result[redist] = File.read(root / "vc_redist.x64.exe", runtime[redist])
    for name, pin in pins("native-backup").items():
        result[name] = File.read(ROOT / name, pin)
    for name, pin in pins("native-assets").items():
        path = "install/assets/" + name
        result[path] = File.read(ROOT / path, pin)
    result.update(public_voice(root / "voice", qualification_version))
    result.update(helper_files(root / "phonemes"))
    result.update(terms(root))
    return result


def inventory(files: dict[str, File], tag: str, *, small: bool = False) -> dict[str, File]:
    files = files.copy()
    if (any(name.casefold() in {STAMP, PARTS, SIZES} for name in files) or not all(map(safe, files))
            or len({n.casefold() for n in files}) != len(files)):
        raise ValueError("Unsafe, duplicate or reserved kit file")
    files[STAMP] = File.read((version(tag) + "\n").encode())
    # The small update still lists every hash. Its installer must compare the files it plans to reuse.
    hashes = "".join(f"{item.sha} {item.size} {name}\n" for name, item in sorted(files.items()))
    files[PARTS] = File.read(hashes.encode("ascii"))
    if small:
        files = {name: item for name, item in files.items() if not name.startswith(KEPT)}
    sizes = "".join(f"{item.size} {name}\n" for name, item in sorted(files.items()))
    files[SIZES] = File.read(sizes.encode("ascii"))
    return files


def prefix(tag: str, small: bool) -> str:
    return ("KafkaTTS_update" if small else f"KafkaTTS_{version(tag)}") + "/"


def build(out: Path, files: dict[str, File], tag: str, *, small: bool = False) -> None:
    entries = inventory(files, tag, small=small)
    root = prefix(tag, small)
    out.parent.mkdir(parents=True, exist_ok=True)
    if out.exists() or out.is_symlink():
        raise ValueError("Choose a new output file")
    with tempfile.TemporaryDirectory(dir=out.parent) as tmp:
        archive = Path(tmp) / "build.zip"
        with zipfile.ZipFile(archive, "x") as z:
            for name, item in sorted(entries.items()):
                info = zipfile.ZipInfo(root + name)
                info.compress_type = zipfile.ZIP_STORED if name.endswith(".onnx") else zipfile.ZIP_DEFLATED
                info.external_attr = (stat.S_IFREG | 0o644) << 16
                with z.open(info, "w") as dst:
                    if isinstance(item.data, bytes):
                        dst.write(item.data)
                    else:
                        with item.data.open("rb") as src:
                            shutil.copyfileobj(src, dst, length=1024 * 1024)
        verify(archive, files, tag, small=small)
        os.link(archive, out)


def verify(path: Path, files: dict[str, File], tag: str | None = None, *, small: bool = False) -> str:
    regular(path)
    with zipfile.ZipFile(path) as z:
        names = z.namelist()
        if not names or "/" not in names[0]:
            raise ValueError("Missing kit folder")
        if tag is None:
            if small:
                raise ValueError("Supply --version for a small update")
            tag = version(names[0].partition("/")[0].removeprefix("KafkaTTS_"))
        root = prefix(tag, small)
        expected = {root + name: item for name, item in inventory(files, tag, small=small).items()}
        if len(names) != len(expected) or set(names) != expected.keys():
            raise ValueError("The archive has missing, extra or duplicate files")
        for info in z.infolist():
            item = expected[info.filename]
            if (info.orig_filename != info.filename or info.file_size != item.size or info.flag_bits & 1
                    or not stat.S_ISREG(info.external_attr >> 16)
                    or info.compress_type not in (zipfile.ZIP_DEFLATED, zipfile.ZIP_STORED)):
                raise ValueError(f"Invalid kit member: {info.filename}")
            with z.open(info) as f:
                if hashlib.file_digest(f, "sha256").hexdigest() != item.sha:
                    raise ValueError(f"Different file in kit: {info.filename}")
    return tag


def main() -> int:
    cli = argparse.ArgumentParser(description=__doc__)
    sub = cli.add_subparsers(dest="command", required=True)
    check = sub.add_parser("check-app", help="check the MSVC release before assembling the kit")
    check.add_argument("--app", type=Path, required=True)
    voice = sub.add_parser("export-voice", help="build and check only the public voice in a fresh process")
    voice.add_argument("--source", type=Path, required=True)
    voice.add_argument("--out", type=Path, required=True)
    voice.add_argument("--qualification-version", choices=["v0.100.1"])
    helper = sub.add_parser("bundle-helper", help="stage the standalone Windows helper with corresponding source")
    helper.add_argument("--helper", type=Path, required=True)
    helper.add_argument("--out", type=Path, required=True)
    for name in ("build", "verify"):
        command = sub.add_parser(name)
        command.add_argument("--inputs", type=Path, required=True)
        command.add_argument("--app", type=Path, required=True)
        command.add_argument("--small", action="store_true", help="check a future native-to-native update locally")
        command.add_argument("--version", required=name == "build")
        command.add_argument("--qualification-version", choices=["v0.100.1"])
        if name == "build":
            command.add_argument("--out", type=Path, required=True)
        else:
            command.add_argument("archive", type=Path)
    args = cli.parse_args()
    try:
        if args.command == "export-voice":
            export_voice(args.source, args.out, args.qualification_version)
            return 0
        if args.command == "bundle-helper":
            bundle_helper(args.helper, args.out)
            print("Checked the helper and staged its source and licences.")
            return 0
        if args.command == "check-app":
            image(args.app, app=True)
            print("Checked the native build ID, Windows loader and absence of test hooks.")
            return 0
        from beta_qualification import require_version
        require_version(args.version, args.qualification_version)
        files = payload(args.inputs, args.app, args.qualification_version)
        if args.command == "build":
            build(args.out, files, args.version, small=args.small)
            tag = args.version
        else:
            tag = verify(args.archive, files, args.version, small=args.small)
        print(f"Verified native trial {tag}, {len(files)} payload files, small update: {args.small}")
        return 0
    except (ValueError, OSError, KeyError, zipfile.BadZipFile, subprocess.CalledProcessError) as error:
        print(f"Cannot package the native trial. {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())

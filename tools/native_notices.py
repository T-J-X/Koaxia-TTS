"""Collect the native trial's notices and corresponding helper source on the build host.

No player runs this. The helper and its source are distinct from the app and bridge.
A complete inventory does not decide whether the voice or the art may be redistributed.
"""

from __future__ import annotations

import argparse
import hashlib
from importlib.metadata import distribution
import json
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tempfile
import zipfile

import kit

ROOT = kit.ROOT
PINS = kit.INPUTS / "native-notices.json"
HELPER = ROOT / "phonemes"
SOURCE = "koaxia-phonemes-source.zip"
ESPEAK = "724808c5a83f9ef95fdd0db886ba7ba537ff224a"
ARCHIVE = f"espeak-ng-{ESPEAK}.tar.gz"
WEBVIEW = "WebView2.1.0.3800.47.nupkg"
NOTICE = re.compile(r"^(?:un)?licen[sc]e|^copying|^notice|^copyright|third[-_ ]?party", re.I)
# For crates whose workspace's licence is not in the published crate. The upstream revisions are
# the source revisions in each locked .crate's .cargo_vcs_info.json. selectors uses the MPL text.
SUPPLEMENTS = {
    "alloc-stdlib-0.3.0": "alloc-stdlib.txt",
    "selectors-0.41.0": "MPL-2.0.txt",
    "webview2-com-0.39.1": "webview2.txt",
    "webview2-com-macros-0.8.1": "webview2.txt",
    "webview2-com-sys-0.39.1": "webview2.txt",
}
TERMS = """Koaxia TTS | Native trial

This is a test build. The owner's source licence decision, voice and artwork permissions,
and approval for distribution are separate from the file checks. Do not redistribute this trial.
The original project code, voices, pictures and third-party files have separate terms.

- Rust.txt lists the Windows dependencies by program, with their licence texts. See also the
  Rust library notices. MPL sources are available unmodified at the precise URLs listed there.
- WebView2: both Microsoft SDK files are included. The Visual C++ terms are the English
  licence from the unmodified redistributable. Confirm the separate Visual C++
  redistribution entitlement before publishing. The kit carries the ONNX Runtime
  and DirectML notices in app/onnxruntime-licenses.txt. Setup installs that file
  beside Koaxia TTS.exe as onnxruntime-licenses.txt.
- The Rust SAPI bridge uses GNU Windows support code. See MinGW-w64.txt,
  MinGW-public-domain.txt and GCC-runtime-exception.txt. The GPL version 3 text is
  also in phonemes/COPYING. Runtime terms apply to their respective components.
- The Phosphor icons are used as CSS masks. The four OFL texts cover the five font families.
- GPT-SoVITS v2 Pro: see voices/sovits-v2pro/LICENSES.txt for file provenance and changes.
  This kit contains the public v2 Pro voice and ten ONNX graphs. Four run the
  split GPT, two run the full GPT, and four run the decoder in two stages.
  The optional voice encoders and Plus weights mentioned by the exporter are absent.
  The English homographs and network come from g2p_en 2.1.0, the word counts from
  wordsegment 1.3.1. Their terms do not grant rights to recordings or voices.
- The backup model is described in piper/README.md. Its provenance is not a licence grant.
- koaxia-phonemes and espeak-ng are a separate program. See phonemes/COPYING.
  Corresponding source is in koaxia-phonemes-source.zip next to the trial download.
"""


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def checked(data: bytes, sha: str, name: str) -> bytes:
    if digest(data) != sha:
        raise ValueError(f"Unexpected content of {name}")
    return data


def inputs(cache: Path, *, fetch: bool) -> dict[str, Path]:
    result = {}
    for name, (sha, size, url) in json.loads(PINS.read_text(encoding="utf-8")).items():
        path = cache / name
        if fetch and not path.exists():
            cache.mkdir(parents=True, exist_ok=True)
            kit.download(url, path)
        if path.is_symlink() or not path.is_file() or kit.sha256_file(path) != (sha, size):
            raise ValueError(f"Missing or changed source of notices: {name}")
        result[name] = path
    return result


def run(cwd: Path, *args: str) -> str:
    return subprocess.check_output(args, cwd=cwd, encoding="utf-8")


def crates(folder: Path, target: str):
    """The normal dependency graph for this target, resolved from the build's Cargo.lock."""
    # CI forces terminal colours. The repeat marker must remain plain " (*)" for the
    # exact join with metadata, even when the calling workflow colours its build logs.
    tree = run(folder, "cargo", "tree", "--locked", "--color", "never", "--target", target, "--edges", "normal",
               "--prefix", "none", "--format", "{p}")
    ids = {line.partition(" (")[0] for line in tree.splitlines() if line.strip()}
    metadata = json.loads(run(folder, "cargo", "metadata", "--locked", "--format-version", "1",
                              "--filter-platform", target))
    for package in metadata["packages"]:
        label = f"{package['name']} v{package['version']}"
        if label in ids:
            ids.remove(label)
            if package["source"] is None:
                if package["id"] not in metadata["workspace_members"]:
                    raise ValueError(f"Unreviewed path dependency {label}")
                continue
            if package["source"] != "registry+https://github.com/rust-lang/crates.io-index":
                raise ValueError(f"Unreviewed crate source {label}")
            yield package
    if ids:
        raise ValueError(f"No metadata for {sorted(ids)}")


def rust_notices(files: dict[str, Path], *, helper_only: bool = False) -> bytes:
    sections = []
    texts = {}
    for name, toolchain in (("app", "msvc"), ("bridge", "gnu"), ("phonemes", "msvc")):
        if helper_only and name != "phonemes":
            continue
        packages = sorted(crates(ROOT / name, "x86_64-pc-windows-" + toolchain), key=lambda p: p["id"])
        if not packages:
            raise ValueError(f"No dependencies for {name}")
        sections.append(f"\n{name} | Windows x64 {toolchain} | {len(packages)} packages\n")
        for package in packages:
            key, version = package["name"], package["version"]
            label = f"{key}-{version}"
            folder = Path(package["manifest_path"]).parent
            paths = sorted(p for p in folder.iterdir() if p.is_file() and NOTICE.match(p.name))
            if not paths and label in SUPPLEMENTS:
                paths = [files[SUPPLEMENTS[label]]]
            if not paths or not package["license"]:
                raise ValueError(f"Licence review needed for {label}")
            sections.append(f"\n{label} | {package['license']}\n"
                            f"https://static.crates.io/crates/{key}/{label}.crate\n")
            for path in paths:
                text = path.read_text(encoding="utf-8").strip()
                if not text:
                    raise ValueError(f"Empty notice for {label}")
                ref = texts.setdefault(text, len(texts) + 1)
                sections.append(f"  {path.name} [{ref}]\n")
    return ("".join(sections) + "".join(f"\n[{i}]\n{text}\n" for text, i in texts.items())).encode()


def espeak_terms(archive: Path) -> dict[str, bytes]:
    result = {}
    with tarfile.open(archive) as source:
        for name in ("COPYING", "COPYING.APACHE", "COPYING.BSD2", "COPYING.UCD",
                     "src/ucd-tools/COPYING", "src/ucd-tools/COPYING.UCD"):
            entry = source.getmember(f"espeak-ng-{ESPEAK}/{name}")
            if not entry.isfile():
                raise ValueError(f"Expected licence text {name}")
            result["espeak-" + name.replace("/", "-") + ".txt"] = source.extractfile(entry).read()
    return result


def library_terms() -> bytes:
    sysroot = Path(run(ROOT, "rustc", "--print", "sysroot").strip())
    return (sysroot / "share/doc/rust/COPYRIGHT-library.html").read_bytes()


def notices(files: dict[str, Path], redist: Path) -> dict[str, bytes]:
    from cabarchive import CabArchive

    result = {n: p.read_bytes() for n, p in files.items() if n.endswith(".txt")}
    for name in ("OFL-Geist.txt", "OFL-Sora.txt"):
        result[name] = (ROOT / "install" / "assets" / "fonts" / name).read_bytes()
    g2p = distribution("g2p_en").read_text("LICENSE.txt")
    if not g2p:
        raise ValueError("Missing g2p_en licence")
    result["g2p_en-Apache-2.0.txt"] = checked(
        g2p.encode(), "b40930bbcf80744c86c46a12bc9da056641d722716c378f5659b9e555ef833e1", "g2p_en")
    with zipfile.ZipFile(files[WEBVIEW]) as sdk:
        for name in ("LICENSE.txt", "NOTICE.txt"):
            result["WebView2-" + name] = sdk.read(name)
    if kit.sha256_file(redist) != kit.read_kit_files()["vcredist/vc_redist.x64.exe"]:
        raise ValueError("Check the Visual C++ redistributable before extracting its licence")
    # This particular pinned Burn bundle stores the English licence as u4 in the first cabinet.
    cabinet = CabArchive(redist.read_bytes()[479744:479744 + 195988])
    result["Visual-C++-Licence.rtf"] = checked(
        cabinet["u4"].buf, "8099dc3cf9502c335da829e5c755948a12e3e6de490eb492a99deb673d883d8b", "VC++ terms")
    result.update(espeak_terms(files["espeak-source.tar.gz"]))
    result["Rust.txt"] = rust_notices(files)
    result["Rust-library.html"] = library_terms()
    result["Distribution.txt"] = TERMS.encode()
    if any(not content.strip() for content in result.values()):
        raise ValueError("An empty licence or notice")
    return result


def source_files(archive: bytes, temp: Path, *, offline: bool):
    """No build outputs or untracked files. Vendor from the locked crate checksums, including build dependencies."""
    listed = run(ROOT, "git", "ls-files", "-z", "--", "phonemes").split("\0")
    for rel in filter(None, listed):
        path = ROOT / rel
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"Missing or linked helper source {rel}")
        if not rel.startswith("phonemes/tools/"):  # optional Python reference check, unused in the build
            yield rel, path.read_bytes()
    yield "phonemes/" + ARCHIVE, archive
    vendor = temp / "vendor"
    run(HELPER, "cargo", "vendor", "--locked", "--versioned-dirs", "--quiet", *(["--offline"] if offline else []), str(vendor))
    for path in sorted(vendor.rglob("*")):
        if path.is_symlink():
            raise ValueError("Unexpected link in vendored source")
        if path.is_file():
            yield path.relative_to(temp).as_posix(), path.read_bytes()
    yield ".cargo/config.toml", (b'[source.crates-io]\nreplace-with = "vendored"\n\n'
                                 b'[source.vendored]\ndirectory = "vendor"\n')
    yield "BUILD.txt", (f"From the extracted folder, with Rust, CMake and a C compiler:\n"
                        "cd phonemes\n"
                        f'cmake -S native -B target/native -DCMAKE_BUILD_TYPE=Release -DESPEAK_ARCHIVE:FILEPATH="%CD%\\{ARCHIVE}"\n'
                        "cmake --build target/native --config Release\n"
                        "cargo build --offline --release --locked\n"
                        "cargo test --offline --release --locked\n"
                        "These commands use Windows cmd. On Linux use $PWD/ in place of %CD%\\.\n"
                        "See phonemes/README.md for the data folder and protocol.\n").encode()


def espeak_source(data: bytes) -> bytes:
    pin = json.loads(PINS.read_text(encoding="utf-8"))["espeak-source.tar.gz"]
    return checked(data, pin[0], "espeak-ng source")


def check_source(source: Path, *, offline: bool = True) -> None:
    """Compare every member to the tree and Cargo.lock even if the ZIP checksum was regenerated."""
    with tempfile.TemporaryDirectory() as tmp, zipfile.ZipFile(source) as z:
        remaining = set(z.namelist())
        if len(remaining) != len(z.namelist()):
            raise ValueError("Duplicate helper source")
        name = "phonemes/" + ARCHIVE
        pin = json.loads(PINS.read_text(encoding="utf-8"))["espeak-source.tar.gz"]
        if name not in remaining or z.getinfo(name).file_size != pin[1]:
            raise ValueError("Missing or different espeak-ng source")
        archive = espeak_source(z.read(name))
        for name, data in source_files(archive, Path(tmp), offline=offline):
            if name not in remaining or z.getinfo(name).file_size != len(data) or z.read(name) != data:
                raise ValueError(f"Missing or different helper source: {name}")
            remaining.remove(name)
        if remaining:
            raise ValueError("Unexpected helper source")


def write_source(source: Path, archive: Path, supplied: Path | None = None) -> None:
    """Preserve the compiler host's source ZIP when assembling the kit."""
    if supplied is not None:
        with supplied.open("rb") as src, source.open("xb") as dest:
            shutil.copyfileobj(src, dest)
        check_source(source, offline=False)
        return
    data = espeak_source(archive.read_bytes())
    with tempfile.TemporaryDirectory() as tmp, zipfile.ZipFile(source, "x") as z:
        for name, content in source_files(data, Path(tmp), offline=False):
            z.writestr(zipfile.ZipInfo(name), content, compress_type=zipfile.ZIP_DEFLATED)
    check_source(source)


def helper_terms(root: Path, archive: Path) -> None:
    """Even a Windows intermediate download must include its source and licences."""
    write_source(root / SOURCE, archive)
    texts = espeak_terms(archive)
    texts["Rust.txt"] = rust_notices({}, helper_only=True)
    texts["Rust-library.html"] = library_terms()
    texts["COPYING"] = (HELPER / "COPYING").read_bytes()
    texts["README.md"] = (HELPER / "README.md").read_bytes()
    texts["Source.sha256"] = f"{kit.sha256_file(root / SOURCE)[0]}  {SOURCE}\n".encode()
    for name, data in texts.items():
        if not data.strip():
            raise ValueError(f"Empty helper notice: {name}")
        (root / name).write_bytes(data)


def assemble(root: Path, cache: Path, supplied: Path | None = None) -> None:
    files = inputs(cache, fetch=True)
    out = root / "notices"
    out.mkdir()
    for name, content in notices(files, root / "vc_redist.x64.exe").items():
        (out / name).write_bytes(content)
    source = root / SOURCE
    write_source(source, files["espeak-source.tar.gz"], supplied)
    (out / "Source.sha256").write_text(f"{kit.sha256_file(source)[0]}  {SOURCE}\n", encoding="ascii", newline="\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--helper-source", type=Path, help="source which accompanied the Windows helper")
    args = parser.parse_args()
    assemble(args.root, args.cache, args.helper_source)

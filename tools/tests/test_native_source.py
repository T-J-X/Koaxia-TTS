"""No network, Rust installation, or real binaries needed for these helper distribution checks."""

import hashlib
import json
from pathlib import Path
import sys
import zipfile

import pytest

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import native_kit as native  # noqa: E402
import native_notices as notices  # noqa: E402


def test_coloured_ci_keeps_repeated_crates_in_the_notice_inventory(tmp_path, monkeypatch):
    package = {"name": "shared", "version": "1.0.0", "source": "registry+https://github.com/rust-lang/crates.io-index"}

    def tool(cwd, *args):
        assert cwd == tmp_path and "--locked" in args
        if args[:2] == ("cargo", "tree"):
            marker = "(*)" if ("--color", "never") in zip(args, args[1:]) else "\x1b[33m\x1b[2m(*)\x1b[39m\x1b[22m"
            return f"shared v1.0.0\nshared v1.0.0 {marker}\n"
        assert args[:2] == ("cargo", "metadata")
        return json.dumps({"packages": [package]})

    monkeypatch.setenv("CARGO_TERM_COLOR", "always")
    monkeypatch.setattr(notices, "run", tool)
    assert list(notices.crates(tmp_path, "x86_64-pc-windows-msvc")) == [package]
    package["version"] = "2.0.0"
    with pytest.raises(ValueError, match="No metadata"):
        list(notices.crates(tmp_path, "x86_64-pc-windows-msvc"))


@pytest.fixture
def inputs(tmp_path, monkeypatch):
    # A small tree, a stand-in locked vendor directory and the real offline build instructions.
    folder = tmp_path / "inputs"
    terms = folder / "notices"
    terms.mkdir(parents=True)
    docs = tmp_path / "share/doc/rust"
    docs.mkdir(parents=True)
    for target in (terms, docs):
        (target / ("Rust-library.html" if target == terms else "COPYRIGHT-library.html")).write_bytes(b"library")
    monkeypatch.setattr(native, "pins", lambda _: {})
    monkeypatch.setattr(native.subprocess, "check_output", lambda *a, **kw: str(tmp_path))
    pin = tmp_path / "pins.json"
    archive = tmp_path / "espeak.tar.gz"
    archive.write_bytes(b"upstream")
    pin.write_text(json.dumps({"espeak-source.tar.gz": [*native.kit.sha256_file(archive), "unused"]}))
    monkeypatch.setattr(notices, "PINS", pin)

    def tool(cwd, *args):
        if args[:2] == ("git", "ls-files"):
            return "phonemes/src/main.rs\0phonemes/tests/stdio.rs\0"
        assert args[:3] == ("cargo", "vendor", "--locked")
        dep = Path(args[-1]) / "dep-1.0"
        dep.mkdir(parents=True)
        (dep / "Cargo.toml").write_bytes(b"package")
        (dep / "lib.rs").write_bytes(b"library source")
        return ""

    monkeypatch.setattr(notices, "run", tool)
    source = folder / notices.SOURCE
    notices.write_source(source, archive)
    return folder, source, archive


def manifest(folder, source):
    digest = hashlib.sha256(source.read_bytes()).hexdigest()
    (folder / "notices/Source.sha256").write_bytes(f"{digest}  {notices.SOURCE}\n".encode())


def test_helper_source_travels_unchanged_and_uses_the_pinned_compiler_input(inputs, tmp_path):
    folder, source, archive = inputs
    manifest(folder, source)
    native.terms(folder)
    destination = tmp_path / "copy.zip"
    notices.write_source(destination, archive, source)
    assert destination.read_bytes() == source.read_bytes()
    archive.write_bytes(b"modified")
    with pytest.raises(ValueError, match="espeak-ng source"):
        notices.write_source(tmp_path / "bad.zip", archive)


@pytest.mark.parametrize("name, replacement", [
    ("BUILD.txt", None),
    (".cargo/config.toml", None),
    ("phonemes/tests/stdio.rs", None),
    ("phonemes/src/main.rs", b"other tree"),
    ("phonemes/" + notices.ARCHIVE, b"tampered"),
    ("vendor/dep-1.0/lib.rs", None),
    ("vendor/dep-1.0/lib.rs", b"library sourcE"),
    ("vendor/unexpected/file.rs", b"extra"),
])
def test_even_a_new_checksum_cannot_mask_an_incomplete_or_wrong_source(inputs, name, replacement):
    folder, source, _ = inputs
    with zipfile.ZipFile(source) as z:
        members = {x: z.read(x) for x in z.namelist()}
    if replacement is None:
        del members[name]
    else:
        members[name] = replacement
    with zipfile.ZipFile(source, "w") as z:
        for key, value in members.items():
            z.writestr(key, value)
    manifest(folder, source)
    with pytest.raises(ValueError, match="source"):
        native.terms(folder)


def test_duplicate_offline_instructions_are_rejected(inputs):
    folder, source, _ = inputs
    with zipfile.ZipFile(source, "a") as z, pytest.warns(UserWarning, match="Duplicate"):
        z.writestr("BUILD.txt", b"different instructions")
    manifest(folder, source)
    with pytest.raises(ValueError, match="Duplicate helper source"):
        native.terms(folder)


def test_workflows_keep_the_intermediate_executable_and_its_source_in_one_download():
    for workflow, artifact in (("kit", "koaxia-phonemes-windows"), ("app", "koaxia-phonemes-msvc-review")):
        content = (TOOLS.parent / f".github/workflows/{workflow}.yml").read_text(encoding="utf-8")
        step = content.index("name: " + artifact)
        assert content.index("tools/native_kit.py bundle-helper") < step
        assert "path: ${{ runner.temp }}/helper-bundle/" in content[step:].split("      - ", 1)[0]

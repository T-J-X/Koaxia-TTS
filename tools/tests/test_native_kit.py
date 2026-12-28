"""Small build-host fixtures, no model, account or Windows installation needed."""

from __future__ import annotations

import hashlib
from pathlib import Path
import stat
import struct
import sys
import zipfile

import pytest

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import native_kit as native  # noqa: E402

TAG = "v0.100.0"
ROOT = f"KafkaTTS_{TAG}/"


def sample():
    names = [*native.COPY, native.kit.APP_EXE, "phonemes/koaxia-phonemes.exe",
             "voices/sovits-v2pro/voice.json", "voices/sovits-v2pro/sovits-onnx.json",
             "piper/voice.onnx", "notices/Distribution.txt"]
    return {p: native.File.read(p.encode()) for p in names}


@pytest.mark.parametrize("raw", ["0.100.0", "kit-v0.100.0", "v0.100.0"])
def test_release_name(raw):
    assert native.prefix(raw, False) == ROOT


@pytest.mark.parametrize("raw", ["0.1.0", "v0.14.0", "v0.101.0", "v00.100.0", "v1.0.0", "1", "../v0.100.0"])
def test_no_alpha_or_ambiguous_number(raw):
    with pytest.raises(ValueError):
        native.version(raw)


@pytest.mark.parametrize("name", ["Python.EXE", "python312.dll", "a/b/Other.pY", "c.pyc", "d.WHL", "a.pyw",
                                  "APP/WHeels/hello", "venv/py", "pythOnw.exe", "dir/__pycache__/f",
                                  "/app/file", "server\\x", "../file", "a/../../app", "voice:stream",
                                  "dir/con.txt", "dir/aux", "App/a ", "piper/a.", "a. /b", "nul", "A//b",
                                  "app/a\x00b", "a\nb", "app/Koaхia.exe", "kit-manifest.txt", "kit-version.txt",
                                  "NATIVE-FILES.sha256", "Kit-Manifest.txt", "app/Aux .dat", "test.pyz", "x.pyo"])
def test_only_portable_native_payload_names(name):
    with pytest.raises(ValueError):
        native.inventory({name: native.File.read(b"x")}, TAG)


def test_duplicate_even_with_different_case():
    with pytest.raises(ValueError):
        native.inventory({"a": native.File.read(b"1"), "A": native.File.read(b"2")}, TAG)


def test_full_and_small_have_one_list_of_parts(tmp_path):
    inputs = sample()
    first, second = tmp_path / "a.zip", tmp_path / "b.zip"
    native.build(first, inputs, TAG)
    native.build(second, dict(reversed(list(inputs.items()))), TAG)
    assert first.read_bytes() == second.read_bytes()
    assert native.verify(first, inputs) == TAG
    native.kit_release.check_beta_zip(first, TAG)
    with pytest.raises(ValueError, match="new output"):
        native.build(first, inputs, TAG)
    with zipfile.ZipFile(first) as z:
        assert z.read(ROOT + native.STAMP) == b"v0.100.0\n"
        manifest = z.read(ROOT + native.SIZES).decode().splitlines()
        assert len(manifest) == len(z.namelist()) - 1
        for line in manifest:
            size, path = line.split(" ", 1)
            assert len(z.read(ROOT + path)) == int(size)
        hashes = z.read(ROOT + native.PARTS)
        for line in hashes.decode().splitlines():
            sha, size, path = line.split(" ", 2)
            data = z.read(ROOT + path)
            assert len(data) == int(size) and hashlib.sha256(data).hexdigest() == sha
        assert len(hashes.splitlines()) == len(z.namelist()) - 2

    small = tmp_path / "update.zip"
    native.build(small, inputs, TAG, small=True)
    native.verify(small, inputs, TAG, small=True)
    with zipfile.ZipFile(small) as z:
        assert z.read("KafkaTTS_update/" + native.PARTS) == hashes
        assert not any("/voices/" in n or "/piper/" in n for n in z.namelist())
    with pytest.raises(ValueError):
        native.verify(small, inputs, TAG)


@pytest.mark.parametrize("change", ["voice", "permissions", "missing", "escape", "renamed", "duplicate",
                                    "links", "size", "licences", "executable", "parts", "stamp", "script"])
def test_verify_never_trusts_an_archives_own_manifest(tmp_path, change):
    original = tmp_path / "ok.zip"
    broken = tmp_path / "broken.zip"
    native.build(original, sample(), TAG)
    reject = {
        "voice": "voices/sovits-v2pro/voice.json",
        "stamp": native.STAMP,
        "parts": native.PARTS,
        "size": native.SIZES,
        "licences": "notices/Distribution.txt",
        "executable": native.kit.APP_EXE,
    }
    with zipfile.ZipFile(original) as z, zipfile.ZipFile(broken, "x") as out:
        for i, info in enumerate(z.infolist()):
            data = z.read(info)
            if not i:
                if change == "missing":
                    continue
                if change == "duplicate":
                    with pytest.warns(UserWarning):
                        out.writestr(info, data)
                        out.writestr(info, data)
                    continue
                if change == "permissions":
                    info.external_attr = 0
                if change == "links":
                    info.external_attr = (stat.S_IFLNK | 0o777) << 16
                if change == "renamed":
                    info.filename = info.filename.upper()
            if info.filename == ROOT + reject.get(change, "-"):
                data = bytes([data[0] ^ 1]) + data[1:]
            out.writestr(info, data)
        if change == "escape":
            out.writestr(ROOT + "../extra", b"x")
        if change == "script":
            out.writestr(ROOT + "s/late.PY", b"x")
    with pytest.raises(ValueError):
        native.verify(broken, sample(), TAG)


def test_staged_inputs_do_not_change_between_hash_and_zip(tmp_path):
    f = tmp_path / "voice"
    f.write_bytes(b"public")
    verified = native.File.read(f)
    f.write_bytes(b"secret")
    with pytest.raises(ValueError, match="Different file"):
        native.build(tmp_path / "bad.zip", {"voice": verified}, TAG)
    assert not (tmp_path / "bad.zip").exists()
    with pytest.raises(ValueError, match="Changed kit input"):
        native.File.read(f, (verified.sha, verified.size))


def test_rejects_linked_inputs_and_unexpected_assets(tmp_path):
    p = tmp_path / "input"
    p.write_bytes(b"data")
    with pytest.raises(ValueError):
        native.exact(tmp_path, ["file"])
    try:
        (tmp_path / "other").symlink_to(p)
    except OSError:
        pytest.skip("This host cannot create symbolic links")
    with pytest.raises(ValueError):
        native.File.read(tmp_path / "other")
    (tmp_path / "sub").mkdir()
    (tmp_path / "sub/data").write_bytes(b"voice")
    (tmp_path / "alias").symlink_to(tmp_path / "sub", target_is_directory=True)
    with pytest.raises(ValueError):
        native.File.read(tmp_path / "alias/data")


def windows_image(imported=b"KERNEL32.dll"):
    """One PE32+ section with an import descriptor and a load configuration."""
    raw = bytearray(0x600)
    raw[:2] = b"MZ"
    pe = 0x40
    optional = pe + 24
    struct.pack_into("<I", raw, 0x3C, pe)
    struct.pack_into("<4sHH", raw, pe, b"PE\0\0", 0x8664, 1)
    struct.pack_into("<H", raw, pe + 20, 240)
    struct.pack_into("<H", raw, optional, 0x20B)
    struct.pack_into("<I", raw, optional + 108, 16)
    struct.pack_into("<II", raw, optional + 112 + 8, 0x1000, 40)
    struct.pack_into("<II", raw, optional + 112 + 8 * 10, 0x1100, 0x80)
    struct.pack_into("<IIII", raw, optional + 240 + 8, 0x400, 0x1000, 0x400, 0x200)
    struct.pack_into("<I", raw, 0x200 + 12, 0x1040)
    raw[0x240:0x240 + len(imported)] = imported
    struct.pack_into("<I", raw, 0x300, 0x80)
    struct.pack_into("<H", raw, 0x34E, 0x800)
    return raw


@pytest.mark.parametrize("dll", [b"WebView2Loader.dll", b"VCRUNTIME140_1.DLL", b"MSVCP140.dll", b"libgcc_s_seh-1.dll"])
def test_the_player_app_needs_no_external_loader_or_compiler_runtime(dll):
    with pytest.raises(ValueError, match="external"):
        native.player_loader(windows_image(dll))
    # The name in an informational message is not an import.
    native.player_loader(windows_image() + dll)


@pytest.mark.parametrize("offset,value", [(0x34E, 0), (0x300, 24), (0x58 + 108, 4), (0x58 + 112 + 8 * 10, 0)])
def test_system_loader_search_must_be_in_the_declared_load_configuration(offset, value):
    image = windows_image()
    struct.pack_into("<I", image, offset, value)
    with pytest.raises(ValueError, match="DependentLoadFlags"):
        native.player_loader(image)
    with pytest.raises(ValueError):
        native.player_loader(image[:0x160])


def test_release_image_shape_and_hooks(tmp_path):
    exe = tmp_path / "Koaxia TTS.exe"
    raw = windows_image()
    exe.write_bytes(raw)
    with pytest.raises(ValueError, match="Incomplete"):
        native.image(exe, app=True)
    raw.extend(b"--server --voice-worker --backup-voice --install")
    exe.write_bytes(raw)
    with pytest.raises(ValueError, match="Incomplete"):
        native.image(exe, app=True)
    recorded = (native.ROOT / "app/core/src/install/native.rs").read_text(encoding="utf-8")
    assert f'pub const BUILD_ID: &str = "{native.BUILD_ID.decode()}";' in recorded
    raw.extend(native.BUILD_ID)
    exe.write_bytes(raw)
    native.image(exe, app=True)
    for flag in native.TEST_HOOKS:
        for encoded in (flag, flag.decode().encode("utf-16-le")):
            exe.write_bytes(raw + encoded)
            with pytest.raises(ValueError, match="Test hooks"):
                native.image(exe, app=True)


def test_public_pin_inventory_excludes_unneeded_encoders():
    names = set(native.pins("sovits-v2pro"))
    assert names == {"LICENSES.txt", "en_homographs.txt", "en_names.txt", "en_dict.txt", "en_g2p.bin",
                     "en_bigrams.txt", "en_unigrams.txt", "symbols.txt", "sovits-onnx.json", "voice.json",
                     "t2s.onnx", "t2s_int8.onnx",
                     *(stem + suffix for stem in ("t2s_step", "t2s_start", "vits_latent", "vits_sound")
                       for suffix in (".onnx", "_fp16.onnx"))}
    for group in ("native-backup", "native-reference"):
        for name, pin in native.pins(group).items():
            native.File.read(native.ROOT / name, pin)
    required = {"OFL-Geist.txt", "OFL-Exo2.txt", "OFL-JetBrainsMono.txt", "OFL-Sora.txt",
                "Rust.txt", "MIT-GPT.txt", "MPL-2.0.txt", "espeak-COPYING.txt", "phosphor.txt",
                "GCC-runtime-exception.txt", "MinGW-public-domain.txt", "MinGW-w64.txt",
                "WebView2-LICENSE.txt", "WebView2-NOTICE.txt", "Visual-C++-Licence.rtf"}
    assert required.issubset(native.pins("native-terms"))


def test_voice_export_checks_the_same_pins_as_packaging(tmp_path, monkeypatch):
    out = tmp_path / "graphs"
    source = tmp_path / "public"
    out.mkdir()
    (out / "voice.json").write_bytes(b"good")
    original = native.pins
    fake = {"voice.json": (hashlib.sha256(b"good").hexdigest(), 4)}
    monkeypatch.setattr(native, "pins", lambda name: fake if name == "sovits-v2pro" else original(name))
    assert set(native.public_voice(out)) == {native.PUBLIC + "voice.json"}
    with pytest.raises(ValueError, match="new directory"):
        native.export_voice(source, out)
    (out / "voice.json").write_bytes(b"evil")
    with pytest.raises(ValueError, match="Changed kit input"):
        native.public_voice(out)
    (out / "extra.onnx").write_bytes(b"unreviewed")
    with pytest.raises(ValueError, match="Unexpected or missing"):
        native.public_voice(out)


def test_public_export_reports_every_changed_pin(tmp_path, monkeypatch):
    out = tmp_path / "graphs"
    out.mkdir()
    expected = {"voice.json": b"reference", "t2s.onnx": b"graph", "LICENSES.txt": b"notice"}
    observed = {"voice.json": b"reference!", "t2s.onnx": b"other", "LICENSES.txt": b"notice"}
    for name, data in observed.items():
        (out / name).write_bytes(data)
    pins = {name: (hashlib.sha256(data).hexdigest(), len(data)) for name, data in expected.items()}
    original = native.pins
    monkeypatch.setattr(native, "pins", lambda stem: pins if stem == "sovits-v2pro" else original(stem))
    with pytest.raises(ValueError, match="Changed kit input") as err:
        native.public_voice(out)
    message = str(err.value)
    for name in ("voice.json", "t2s.onnx"):
        assert name in message
        assert pins[name][0] in message
        assert hashlib.sha256(observed[name]).hexdigest() in message
    assert "LICENSES.txt" not in message
    for name, data in expected.items():
        (out / name).write_bytes(data)
    assert set(native.public_voice(out)) == {native.PUBLIC + name for name in expected}


def test_public_stage_diagnostic_logs_only_shape_dtype_and_digest(capsys):
    data = b"private-marker"
    native.public_stage_digest("voice.ge", (2, 3), "<f4", data)
    assert capsys.readouterr().out == (
        "Public reference stage: voice.ge shape=(2, 3) dtype=<f4 "
        f"sha256={hashlib.sha256(data).hexdigest()}\n"
    )


def test_public_source_is_checked_before_diagnostics(tmp_path, monkeypatch):
    import fetch_sovits_weights as weights

    data = b"public"
    monkeypatch.setattr(weights, "FILES", (
        ("unused", "model.bin", hashlib.sha256(data).hexdigest(), len(data)),
        ("unused", weights.PLUS_CHECKPOINT, "0" * 64, 1),
    ))
    path = tmp_path / "model.bin"
    path.write_bytes(data)
    native.check_public_source(tmp_path)
    path.write_bytes(b"other!")
    with pytest.raises(ValueError, match="Changed kit input: model.bin"):
        native.check_public_source(tmp_path)


@pytest.mark.parametrize("library", ["numpy", "torch"])
def test_voice_export_needs_a_fresh_process(tmp_path, monkeypatch, library):
    monkeypatch.setitem(sys.modules, library, object())
    with pytest.raises(ValueError, match="fresh process"):
        native.export_voice(tmp_path / "public", tmp_path / "new")


def test_guide_assets_are_local_pinned_and_have_no_other_voices():
    assets = native.pins("native-assets")
    assert len(assets) == 36 and "kafka_app.ico" in assets
    for name, pin in assets.items():
        assert Path(name).suffix in {".jpg", ".png", ".ico", ".svg", ".woff2", ".txt"}
        native.File.read(native.ROOT / "install/assets" / name, pin)
    assert native.COPY["install/tutorial.html"] == "install/native/tutorial.html"


def test_native_backup_readme_matches_the_installed_programs():
    notes = (native.ROOT / native.COPY["piper/README.md"]).read_text(encoding="utf-8")
    assert "8daf16e" in notes and "koaxia-phonemes.exe" in notes and "GPT-SoVITS" in notes
    assert "piper-tts" not in notes and "supervisor.py" not in notes

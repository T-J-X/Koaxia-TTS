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


def test_release_image_shape_and_hooks(tmp_path):
    exe = tmp_path / "Koaxia TTS.exe"
    raw = bytearray(b"MZ" + bytes(128))
    struct.pack_into("<I", raw, 0x3C, 0x40)
    struct.pack_into("<4sH", raw, 0x40, b"PE\0\0", 0x8664)
    exe.write_bytes(raw)
    with pytest.raises(ValueError, match="Incomplete"):
        native.image(exe, app=True)
    raw.extend(b"--server --voice-worker --backup-voice --install")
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
                "WebView2-LICENSE.txt", "WebView2-NOTICE.txt", "Visual-C++-Licence.rtf"}
    assert required.issubset(native.pins("native-terms"))


def test_guide_assets_are_local_pinned_and_have_no_other_voices():
    assets = native.pins("native-assets")
    assert len(assets) == 36 and "kafka_app.ico" in assets
    for name, pin in assets.items():
        assert Path(name).suffix in {".jpg", ".png", ".ico", ".svg", ".woff2", ".txt"}
        native.File.read(native.ROOT / "install/assets" / name, pin)
    assert native.COPY["install/tutorial.html"] == "install/native/tutorial.html"

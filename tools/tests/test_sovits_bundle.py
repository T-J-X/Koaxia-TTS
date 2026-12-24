"""The owner's speed test, packed (tools/sovits_bundle.py), and its table (tools/sovits_table.py), with stand-ins for
the big files. The script itself runs on Windows in the `sovits` workflow."""

from __future__ import annotations

import json
import re
import sys
import threading
import zipfile
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

import pytest

TOOLS = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(TOOLS))
import sovits_bundle as bundle  # noqa: E402
import sovits_table as table  # noqa: E402

# A real Windows library of this repository.
DLL = (TOOLS.parent / "bridge" / "dist" / "kafka_sapi.dll").read_bytes()
SCRIPT = (TOOLS / "sovits_speed_test.ps1").read_text(encoding="ascii")


@pytest.fixture
def parts(tmp_path, monkeypatch):
    """What the workflow hands over, small; the stand-in DLL's own imports count as Windows'."""
    monkeypatch.setattr(bundle, "KNOWN", bundle.KNOWN | set(bundle.imports(DLL)))
    model, vc = tmp_path / "model", tmp_path / "vc"
    for folder, names in ((model, (*bundle.VOICE, "symbols.txt", "en_dict.txt", "en_g2p.bin", "hubert.onnx")), (vc, bundle.VC_RUNTIME)):
        folder.mkdir()
        for name in names:
            (folder / name).write_text(name)
    for kind, names in bundle.RUNTIMES.items():
        with zipfile.ZipFile(tmp_path / f"{kind}.whl", "w") as z:
            for name in names:
                z.writestr(f"onnxruntime/capi/{name}", DLL)
            z.writestr("onnxruntime/ThirdPartyNotices.txt", "MIT")
    (tmp_path / "say.exe").write_text("exe")
    return tmp_path


def run(parts, *more) -> int:
    return bundle.main(["--model", str(parts / "model"), "--exe", str(parts / "say.exe"), "--directml", str(parts / "directml.whl"),
                        "--cuda", str(parts / "cuda.whl"), "--vc-runtime", str(parts / "vc"), "--made-from", "abc1234",
                        "--out", str(parts / "out"), *more])


def test_the_bundle_has_what_the_script_looks_for(parts):
    assert run(parts) == 0
    out = parts / "out"
    listed = dict(reversed(line.split(" ", 1)) for line in (out / "files.txt").read_text().splitlines())
    there = {p.relative_to(out).as_posix(): str(p.stat().st_size) for p in out.rglob("*") if p.is_file()}
    assert there.pop("files.txt") and listed == there
    assert "voice/hubert.onnx" not in listed and "voice/en_g2p.bin" in listed
    for name in re.findall(r"Join-Path \$here '([\w.-]+\.\w+)'", SCRIPT):
        assert name in {*listed, "files.txt", "report.txt", "work.json"}, name
    for way in re.findall(r"Runtime = '(\w+)'", SCRIPT):
        # An older C++ runtime of Windows' must not get in: beside the library is where Windows looks first.
        assert {f"{way}/{name}" for name in ("onnxruntime.dll", *bundle.VC_RUNTIME)} <= set(listed)


def test_a_part_that_is_missing_stops_it(parts, capsys):
    (parts / "model" / "voice.json").unlink()
    (parts / "vc" / "msvcp140.dll").unlink()
    assert run(parts) == 1
    assert "voice.json, msvcp140.dll" in capsys.readouterr().err and not (parts / "out").exists()


def test_the_imports_of_a_library():
    names = bundle.imports(DLL)
    assert "kernel32.dll" in names and all(re.fullmatch(r"[\w.-]+\.(dll|drv)", n) for n in names)
    with pytest.raises(ValueError, match="64-bit"):
        bundle.imports(b"MZ" + bytes(200))


def test_a_cuda_file_that_pytorch_lacks_is_named(parts, monkeypatch, capsys):
    monkeypatch.setattr(bundle, "imports", lambda _: ["kernel32.dll", "cudart64_12.dll", "cudnn64_9.dll"])
    with zipfile.ZipFile(parts / "torch.whl", "w") as z:
        z.writestr("torch/lib/cudart64_12.dll", "")
    assert run(parts, "--torch-files", str(parts / "torch.whl")) == 1
    said = capsys.readouterr().err
    assert "the kit's PyTorch has no cudnn64_9.dll" in said and "PyTorch has no cudart64_12.dll" not in said


def test_a_wheel_on_a_server_is_listed_in_pieces(tmp_path):
    with zipfile.ZipFile(tmp_path / "torch.whl", "w") as z:
        z.writestr("torch/big", bytes(3 << 20))
        z.writestr("torch/lib/cublas64_12.dll", "")
    data, sent = (tmp_path / "torch.whl").read_bytes(), []

    class Server(BaseHTTPRequestHandler):
        def do_HEAD(self):
            self.send_response(200)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()

        def do_GET(self):
            start, end = map(int, self.headers["Range"].removeprefix("bytes=").split("-"))
            sent.append(end + 1 - start)
            self.send_response(206)
            self.end_headers()
            self.wfile.write(data[start:end + 1])

        def log_message(self, *_):
            pass

    server = HTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        url = f"http://127.0.0.1:{server.server_port}/torch.whl"
        assert bundle.torch_has(url, ["cublas64_12.dll", "cudnn64_9.dll"]) == ["cudnn64_9.dll"]
    finally:
        server.shutdown()
    assert sum(sent) < len(data)


def test_the_script_names_every_device_and_never_auto():
    assert re.findall(r"--provider (\w+)", SCRIPT) == ["directml", "cuda", "cpu"]
    paste = (TOOLS / "sovits_speed_test_paste.txt").read_text(encoding="ascii")
    assert paste.count("\n") == 1 and "koaxia-speed-test*.zip" in paste and "speed-test.ps1" in paste
    assert "Remove-Item" not in paste, "a second paste keeps the first report"


def test_the_table_reads_whole_and_broken_reports(tmp_path, capsys, monkeypatch):
    spread = {"n": 2, "median": 1.0, "p95": 2.0}
    line = {"text": "Hello.", "fragments": [{}], "runs": 2, "first_audio_s": 0.5, "total_s": 0.75, "rtf": 0.25}
    whole = {"device": "DirectML", "card": "A card", "driver": "1.2", "runtime_version": "1.24.4", "load_ms": 1500, "peak_rss_mb": 800,
             "peak_card_mb": 900, "first_line_after_load_s": 1.25, "lines": [line],
             "all": {"takes": 2, "cost_per_second_overall": 0.25, "first_audio_s": spread, "token_ms": spread, "start_of_line_ms": spread,
                     "decoder_ms": spread, "decoder_per_second": 0.1}}
    (tmp_path / "whole.json").write_text(json.dumps(whole))
    (tmp_path / "broken.json").write_text(json.dumps({"load_ms": 10, "runtime_version": None, "error": "no such card"}))
    monkeypatch.setattr(sys, "argv", ["t", f"A={tmp_path / 'broken.json'}", f"B={tmp_path / 'whole.json'}"])
    assert table.main() == 0
    said = capsys.readouterr().out
    assert "| Hello. (1) | - | 0.50 s, 0.75 s, 0.25 |" in said
    assert "| First sound, middle / 95 of 100 | - / - | 1.00 s / 2.00 s |" in said
    assert "DirectML A card 1.2" in said and "A failed: no such card" in said

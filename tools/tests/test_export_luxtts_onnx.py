"""The LuxTTS ONNX export (tools/export_luxtts_onnx.py) gives the kit's PyTorch output, on random weights.

A tiny ZipVoice-Distill of random weights (plus the full-size Vocos head) goes through the export, then one
line runs through `kafkatts.luxtts.LuxTTSBackend` and through the three graphs with the same noise. Lines of
different lengths check that no sequence length is baked into the graphs. The real weights are checked the
same way by hand: `python tools/export_luxtts_onnx.py --checkpoint <LuxTTS> --out <dir> --verify`.
"""

from __future__ import annotations

import os
import sys
from pathlib import Path

import pytest

pytest.importorskip("torch")
pytest.importorskip("torchaudio")
pytest.importorskip("onnx")
pytest.importorskip("onnxruntime")
pytest.importorskip("piper_tts")
os.environ.setdefault("NUMBA_CACHE_DIR", str(Path.home() / ".cache" / "numba"))

TOOLS = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(TOOLS))
import export_luxtts_onnx as lux  # noqa: E402

LINES = (
    "Hi.",
    "Hello there, Trailblazer. Shall we take a little walk?",
    "A much longer line, with commas, clauses and a question at the very end of it, to stretch the frame "
    "count well past the example used when tracing; then one more clause, to be sure?",
)


@pytest.fixture(scope="module")
def exported(tmp_path_factory):
    out = tmp_path_factory.mktemp("lux-onnx")
    checkpoint = lux.make_random_checkpoint(out / "random-checkpoint", "tiny")
    ref_text = (lux.ROOT / "refs" / "kafka_ref_clean.txt").read_text(encoding="utf-8").strip()
    ref_audio = lux.ROOT / "refs" / "kafka_ref_clean.wav"
    lux.export(lux.load_backend(checkpoint, ref_audio, ref_text), out, lux.TINY_CONFIG)
    return out, lux.load_backend(checkpoint, ref_audio, ref_text)


def test_files(exported):
    out, _ = exported
    for name in ("text_encoder.onnx", "fm_decoder.onnx", "vocos.onnx", "tokens.txt", "luxtts-onnx.json"):
        assert (out / name).is_file(), name


@pytest.mark.parametrize("text", LINES)
def test_matches_pytorch(exported, text):
    out, backend = exported
    res = lux.verify(backend, out, text)
    assert res["frames"] > 0 and res["audio_rms"] > 1e-4, res
    assert res["text_condition_err"] < 1e-4, res
    assert res["mel_err"] < 1e-4, res
    assert res["audio_err"] < 1e-4, res
    assert res["istft_err"] < 1e-5, res


def test_fixtures(exported, tmp_path):
    out, backend = exported
    lux.verify(backend, out, LINES[1], fixtures=tmp_path)
    for name in ("fixture.json", "prompt_features.f32", "noise.f32", "features.f32", "audio.f32"):
        assert (tmp_path / name).is_file(), name


def test_time_steps():
    ts = lux.time_steps(4, 0.5)
    assert ts[0] == 0.0 and ts[-1] == 1.0
    assert ts.tolist() == pytest.approx([0.0, 1 / 7, 1 / 3, 0.6, 1.0], abs=1e-6)

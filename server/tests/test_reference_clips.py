"""LuxTTS clones Kafka from the 4.75 s clip, Qwen3-TTS from the 9.5 s one (the owner's decision of 2026-12-14).

refs/kafka_ref_short.wav is the start of refs/kafka_ref_clean.wav, cut in the pause after "work" (so no word
is clipped), with the same format; its transcript is the matching start of the 9.5 s clip's transcript.
"""

import wave
from pathlib import Path

import numpy as np
import pytest

import kafka_server
from kafkatts import backends, luxtts
from kafkatts.luxtts import short_reference

REFS = Path(__file__).resolve().parents[2] / "refs"
FULL, SHORT = REFS / "kafka_ref_clean.wav", REFS / "kafka_ref_short.wav"


def read(path: Path) -> tuple[wave._wave_params, np.ndarray]:
    with wave.open(str(path)) as w:
        return w.getparams(), np.frombuffer(w.readframes(w.getnframes()), dtype=np.int16)


def test_the_short_clip_is_the_start_of_the_full_one():
    full_params, full = read(FULL)
    params, short = read(SHORT)
    assert (params.nchannels, params.sampwidth, params.framerate) == (
        full_params.nchannels, full_params.sampwidth, full_params.framerate)
    seconds = len(short) / params.framerate
    assert 4.0 <= seconds <= 5.0, seconds
    # The same samples up to the cut (the last 87 ms are a fade and the room tone of the pause).
    same = int(4.66 * params.framerate)
    assert np.array_equal(short[:same], full[:same])
    # It ends quietly: no word is cut off.
    tail = short[-int(0.05 * params.framerate):].astype(np.float64)
    assert np.sqrt(np.mean(tail ** 2)) < 30


def test_the_short_transcript_is_the_start_of_the_full_one():
    full = (REFS / "kafka_ref_clean.txt").read_text(encoding="utf-8").strip()
    short = (REFS / "kafka_ref_short.txt").read_text(encoding="utf-8").strip()
    assert short == "Before I joined the Stellaron Hunters, the nature of my work"
    assert full.startswith(short + " ")


def test_luxtts_swaps_the_kits_clip_for_the_short_one():
    audio, text = short_reference(str(FULL), "the full transcript")
    assert Path(audio) == SHORT
    assert text == "Before I joined the Stellaron Hunters, the nature of my work"


def test_any_other_clip_is_kept(tmp_path):
    own = tmp_path / "my_voice.wav"
    own.write_bytes(SHORT.read_bytes())
    assert short_reference(str(own), "mine") == (str(own), "mine")
    assert short_reference(None, None) == (None, None)
    # The kit's clip in a folder without the short one (an older install): kept as it is.
    lone = tmp_path / "kafka_ref_clean.wav"
    lone.write_bytes(SHORT.read_bytes())
    assert short_reference(str(lone), "full") == (str(lone), "full")


class Built(Exception):
    pass


def built_with(monkeypatch, tmp_path, backend: str) -> dict:
    """The worker's command line as the supervisors write it: which clip does the chosen backend get?"""
    seen = {}

    def capture(*args, **kw):
        seen.update(kw)
        raise Built

    monkeypatch.setattr(luxtts, "LuxTTSBackend", capture)
    monkeypatch.setattr(backends, "QwenBackend", capture)
    monkeypatch.setattr(kafka_server, "boost_worker_priority", lambda: None)
    monkeypatch.setenv("LOCALAPPDATA", str(tmp_path))
    with pytest.raises(Built):
        kafka_server.main(["--backend", backend, "--checkpoint", str(tmp_path), "--ref-audio", str(FULL),
                           "--ref-text", str(REFS / "kafka_ref_clean.txt"), "--log", str(tmp_path / "s.log")])
    return seen


def test_the_worker_gives_luxtts_the_short_clip(monkeypatch, tmp_path):
    seen = built_with(monkeypatch, tmp_path, "luxtts")
    assert Path(seen["ref_audio"]) == SHORT
    assert seen["ref_text"].endswith("the nature of my work")


def test_the_worker_gives_qwen_the_full_clip(monkeypatch, tmp_path):
    seen = built_with(monkeypatch, tmp_path, "qwen")
    assert Path(seen["ref_audio"]) == FULL
    assert seen["ref_text"].endswith("saw the same person twice.")

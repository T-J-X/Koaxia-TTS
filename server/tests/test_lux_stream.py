"""LuxTTS clause streaming (`LuxStream`): where sentences split, the setting, clean joins, and the order and pacing
of what LuxTTSBackend sends, with a stand-in for the model (no torch)."""

from __future__ import annotations

import numpy as np
import pytest

from kafkatts.clauses import clause_splits, split_at
from kafkatts.luxtts import (
    JOIN_GAP_MS,
    LuxTTSBackend,
    join_head,
    join_rest,
    lux_stream_setting,
)
from kafkatts.pacing import SAMPLE_RATE, Cancelled


def heads(text: str) -> list[str]:
    return [split_at(text, i)[0] for i in clause_splits(text)]


# ------------------------------------------------------------------------------------------------ splitter


@pytest.mark.parametrize("text, want", [
    ("Before you leave, take this map to the guard.", ["Before you leave,"]),
    ("The Horde will not forget this; the Alliance will pay for it.", ["The Horde will not forget this;"]),
    ("Listen carefully: the gate opens at dawn.", ["Listen carefully:"]),
    ("Kafka smiled - the plan was working perfectly.", ["Kafka smiled -"]),
    ("Kafka smiled -- the plan was working perfectly.", ["Kafka smiled --"]),
    ("Kafka smiled — the plan was working perfectly.", ["Kafka smiled —"]),
    ("Kafka smiled—the plan was working perfectly.", ["Kafka smiled—"]),
    ("First, second, and third of the many travellers.", ["First, second,"]),
    ("We need wood, stone, iron and patience here.", ["We need wood,", "We need wood, stone,"]),
    ("Bring herbs, e.g., peacebloom and silverleaf to me.", ["Bring herbs,"]),  # not after "e.g.,"
])
def test_splits_at_clause_marks(text, want):
    assert heads(text) == want


@pytest.mark.parametrize("text", [
    "It costs 1,000 gold and opens at 3:30 sharp today.",  # numbers stay whole
    "Yes, of course.",                                      # too little on one side
    "No clause marks in this sentence at all, really",       # too little after the mark
    "A well-known half-elf ranger walked in.",               # hyphens inside words are not dashes
    "",
])
def test_does_not_split(text):
    assert heads(text) == []


def test_split_at_strips_both_sides():
    text = "Before you leave,   take this map."
    head, rest = split_at(text, clause_splits(text)[0])
    assert (head, rest) == ("Before you leave,", "take this map.")


# ------------------------------------------------------------------------------------------------- setting


@pytest.mark.parametrize("env, hkcu, hklm, want", [
    ({}, None, None, True),
    ({}, "0", None, False),
    ({}, "off", "1", False),
    ({}, None, "0", False),
    ({}, "1", "0", True),
    ({"KAFKA_LUX_STREAM": "0"}, "1", None, False),
    ({"KAFKA_LUX_STREAM": "on"}, "0", None, True),
    ({}, "  ", "no", False),
])
def test_setting(env, hkcu, hklm, want):
    reg = {"HKEY_CURRENT_USER": hkcu, "HKEY_LOCAL_MACHINE": hklm}
    assert lux_stream_setting(read=lambda hive, name: reg[hive] if name == "LuxStream" else None, env=env) is want


# --------------------------------------------------------------------------------------------------- joins


def tone(seconds: float, lead_s: float = 0.0, tail_s: float = 0.0) -> np.ndarray:
    n = int(seconds * SAMPLE_RATE)
    t = np.arange(n) / SAMPLE_RATE
    voiced = (0.3 * np.sin(2 * np.pi * 220 * t)).astype(np.float32)
    return np.concatenate([np.zeros(int(lead_s * SAMPLE_RATE), np.float32), voiced,
                           np.zeros(int(tail_s * SAMPLE_RATE), np.float32)])


def test_joins_trim_fade_and_leave_a_pause():
    head = join_head(tone(1.0, lead_s=0.05, tail_s=0.4))
    rest = join_rest(tone(1.0, lead_s=0.3, tail_s=0.1))
    gap = int(JOIN_GAP_MS / 1000 * SAMPLE_RATE)
    # The head keeps its own start, keeps 20 ms of its 0.4 s tail (within one 10 ms frame), ends faded and
    # then silent for the gap.
    assert len(head) <= int((0.05 + 1.0 + 0.02 + 0.01) * SAMPLE_RATE) + gap
    assert np.all(head[-gap:] == 0.0)
    assert abs(head[-gap - 1]) < 1e-3
    # The rest starts faded, within 10 ms (plus a 10 ms frame) of its sound.
    assert abs(rest[0]) < 1e-3
    assert len(rest) <= int(1.1 * SAMPLE_RATE) + int(0.03 * SAMPLE_RATE)
    joined = np.concatenate([head, rest])
    # No click: no sample-to-sample jump larger than the tone itself makes.
    assert np.max(np.abs(np.diff(joined))) <= np.max(np.abs(np.diff(tone(0.1)))) + 1e-6


def test_joins_of_silence_and_of_tiny_pieces():
    assert len(join_head(np.zeros(100, np.float32))) >= int(JOIN_GAP_MS / 1000 * SAMPLE_RATE)
    assert len(join_rest(np.zeros(100, np.float32))) == 100


# ------------------------------------------------------------------------------- the backend, model stood in


class FakeLux(LuxTTSBackend):
    """LuxTTSBackend with the model, phonemizer and clock stood in: one token per letter, 10 frames per token
    (the prompt: 100 frames for 10 tokens, at speed 1), and generation costing `cost` seconds per frame."""

    def __init__(self, stream=True, cost=0.0005):
        super().__init__("unused", stream=stream, speed_scale=1.0)
        self.model = self.vocos = object()
        self.prompt_features_lens = [100]
        self.prompt_tokens = [[1] * 10]
        self.cost = cost
        self.made: list[int] = []

    def _text_to_ids(self, text):
        return [1] * max(1, sum(c.isalpha() for c in text))

    def _seed(self):
        pass

    def _generate(self, ids):
        frames = self._line_frames(len(ids))
        self.made.append(len(ids))
        self._note_cost(frames, self.cost * (self._prompt_frames() + frames))
        # a piece of "speech" with some silence at both ends, so the joins have something to trim
        return tone(frames * 256 / SAMPLE_RATE, lead_s=0.1, tail_s=0.2)


LINE = "Before you leave, take this map and show it to the guard at the gate."


def run(backend, text=LINE, **kw):
    sent = []
    stats = backend._say(text, sent.append, kw.get("playback", 1.0), kw.get("banked_s", 0.0), kw.get("alive"),
                         Cancelled)
    return sent, stats


def test_no_streaming_before_the_speed_is_known():
    b = FakeLux()
    sent, stats = run(b)
    assert stats["clauses"] == 1 and len(sent) == 1 and b.frame_cost_s is not None


def test_fast_model_streams_the_first_clause_then_the_rest():
    b = FakeLux(cost=0.0005)
    run(b)  # calibrates, as the warm-up does
    sent, stats = run(b)
    assert stats["clauses"] == 2 and len(sent) == 2
    assert b.made[-2:] == [len("Beforeyouleave"), sum(c.isalpha() for c in LINE) - len("Beforeyouleave")]
    gap = int(JOIN_GAP_MS / 1000 * SAMPLE_RATE)
    assert np.all(sent[0][-gap:] == 0.0)  # the head ends in the join's pause, the rest follows it
    assert stats["first_audio_ms"] <= 1000 and stats["frames"] > 0


def test_slow_model_keeps_the_sentence_whole():
    b = FakeLux(cost=0.05)  # 0.05 s a frame: the rest would take far longer than the head plays
    run(b)
    sent, stats = run(b)
    assert stats["clauses"] == 1 and len(sent) == 1


def test_queued_audio_lets_a_slow_model_stream():
    b = FakeLux(cost=0.01)
    run(b)
    assert run(b)[1]["clauses"] == 1
    assert run(b, banked_s=20.0)[1]["clauses"] == 2


def test_off_means_whole():
    b = FakeLux(stream=False)
    run(b)
    assert run(b)[1]["clauses"] == 1


def test_a_sentence_without_clauses_is_whole():
    b = FakeLux()
    run(b)
    assert run(b, text="Shall we take a little walk together?")[1]["clauses"] == 1


def test_hanging_up_between_clauses_stops_before_the_rest():
    b = FakeLux()
    run(b)
    sent = []
    calls = iter([True, False])
    with pytest.raises(Cancelled):
        b._say(LINE, sent.append, 1.0, 0.0, lambda: next(calls, False), Cancelled)
    assert sent == []  # cancelled right after the head was made, before it was sent


# ------------------------------------------------------------------- through the worker's HTTP service


class TwoTone(FakeLux):
    """The head says a 220 Hz tone, the rest 440 Hz; records how much audio was written when the rest began."""

    def __init__(self, written):
        super().__init__(cost=0.0005)
        self.written = written
        self.written_when_rest_began = None

    def _generate(self, ids):
        frames = self._line_frames(len(ids))
        if self.made:
            self.written_when_rest_began = sum(len(w) for w in self.written)
        self.made.append(len(ids))
        self._note_cost(frames, 0.0005 * (self._prompt_frames() + frames))
        hz = 220 if len(self.made) % 2 else 440
        n = frames * 256
        t = np.arange(n) / SAMPLE_RATE
        voiced = (0.3 * np.sin(2 * np.pi * hz * t)).astype(np.float32)
        quiet = np.zeros(int(0.1 * SAMPLE_RATE), np.float32)
        return np.concatenate([quiet, voiced, quiet])


def test_the_service_sends_the_head_before_the_rest_is_made(tmp_path):
    from kafkatts.httpd import Service
    from kafkatts.textnorm import LexiconFile

    (tmp_path / "lexicon.txt").write_text("", encoding="utf-8")
    written: list[bytes] = []
    backend = TwoTone(written)
    service = Service(backend, LexiconFile(tmp_path / "lexicon.txt"))
    backend._say("Calibrate the speed of this line, please.", lambda w: None, 1.0, 0.0, None, Cancelled)
    backend.made.clear()
    info = service.speak(LINE, 0, written.append)
    assert len(backend.made) == 2
    assert backend.written_when_rest_began and backend.written_when_rest_began > 4  # the head went out first
    # The stream: length-prefixed PCM frames, then the end frame. Its tones come in order: 220 Hz, then 440 Hz.
    stream = b"".join(written)
    pcm, pos = bytearray(), 0
    while pos + 4 <= len(stream):
        n = int.from_bytes(stream[pos:pos + 4], "little")
        pcm += stream[pos + 4:pos + 4 + n]
        pos += 4 + n
    samples = np.frombuffer(bytes(pcm), dtype="<i2").astype(np.float32) / 32767.0
    hop = SAMPLE_RATE // 20
    pitches = []
    for i in range(0, len(samples) - hop, hop):
        win = samples[i:i + hop]
        if np.sqrt(np.mean(win ** 2)) > 0.2:  # fully voiced windows (not the faded edges)
            crossings = np.count_nonzero(np.diff(np.signbit(win)))
            pitches.append(220 if crossings / 2 * 20 < 330 else 440)
    assert pitches and pitches[0] == 220 and pitches[-1] == 440
    assert pitches == sorted(pitches)  # never back to the head's tone once the rest has started
    assert info["frames"] > 0

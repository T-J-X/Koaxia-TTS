import math

import numpy as np
import pytest

from kafkatts.pacing import FRAME_RATE, Pacer, SpeedMeter, estimate_frames, frame_cap
from kafkatts.stretch import Wsola, rate_to_speed

SR = 24000


def tone(seconds=2.0, freq=220.0):
    t = np.arange(int(SR * seconds)) / SR
    return (0.5 * np.sin(2 * np.pi * freq * t)).astype(np.float32)


def pitch(x):
    mid = x[len(x) // 4: 3 * len(x) // 4]
    return np.sum(np.abs(np.diff(np.sign(mid))) > 0) / 2 / (len(mid) / SR)


@pytest.mark.parametrize("speed", [0.5, 0.8, 1.25, 1.6, 2.5])
def test_wsola_changes_length_not_pitch(speed):
    x = tone()
    w = Wsola(speed)
    out = [w.push(x[i:i + 1111]) for i in range(0, len(x), 1111)]  # odd chunks, as decoding gives
    y = np.concatenate(out + [w.flush()])
    assert len(y) == round(len(x) / speed)
    assert abs(pitch(y) - 220.0) < 3.0
    rms = np.sqrt(np.mean(y[len(y) // 4: 3 * len(y) // 4] ** 2))
    assert abs(rms - 0.5 / math.sqrt(2)) < 0.03  # no dips where windows overlap


def test_wsola_passthrough_at_normal_rate():
    x = tone(0.5)
    w = Wsola(1.0)
    assert np.array_equal(w.push(x), x)
    assert len(w.flush()) == 0


def test_rate_mapping():
    assert rate_to_speed(0) == 1.0
    assert rate_to_speed(10) == 2.5 and rate_to_speed(-10) == 0.4
    assert rate_to_speed(5) == pytest.approx(3 ** 0.5)
    assert rate_to_speed(99) == 2.5


def test_pacer_fast_gpu_starts_at_once():
    pacer = Pacer(est_frames=100, prior_speed=3.0, first_frames=3)
    assert pacer.hold(3.0) == 3
    assert pacer.ready(3, 0.1)
    assert not pacer.ready(2, 0.1)


def test_pacer_slow_gpu_buffers_enough_to_never_run_dry():
    for speed in (0.3, 0.6, 0.9):
        n = 100
        pacer = Pacer(est_frames=n, prior_speed=speed, margin=1.0)
        f0 = pacer.hold(speed)
        # Simulate: generation makes `speed` frames per frame of playback time.
        t_release = f0 / speed
        for step in range(1, 2000):
            t = t_release + step * 0.1
            generated = min(n, speed * t)
            played = min(n, t - t_release)
            assert generated >= played - 1e-6, (speed, f0, t)


def test_pacer_banked_audio_covers_the_next_sentence():
    pacer = Pacer(est_frames=50, prior_speed=0.8, margin=1.0, banked_frames=40)
    assert pacer.hold(0.8) == pacer.first_frames  # 40 * 0.8 >= 50 * 0.2
    pacer = Pacer(est_frames=50, prior_speed=0.8, margin=1.0, banked_frames=5)
    assert pacer.hold(0.8) == math.ceil(50 * 0.2)


def test_pacer_live_speed_takes_over():
    pacer = Pacer(est_frames=100, prior_speed=0.5)
    assert pacer.speed(2, 1.0) == 0.5
    live = 24 / FRAME_RATE / 0.5  # 25 frames, 24 frame times, in half a second
    assert pacer.speed(25, 0.5) == pytest.approx(live)


def test_pacer_releases_by_the_deadline():
    pacer = Pacer(est_frames=200, prior_speed=0.5, max_wait_s=4.5)
    assert not pacer.ready(10, 1.0, waited=4.0)
    assert pacer.ready(10, 1.0, waited=4.6)
    assert not pacer.ready(2, 1.0, waited=9.0)  # never with less than first_frames


def test_estimates_and_caps():
    assert estimate_frames("a" * 130) == math.ceil((10 + 0.4) * FRAME_RATE)
    assert estimate_frames("hi") == math.ceil(1.4 * FRAME_RATE)
    assert frame_cap("hi") == 120
    assert frame_cap("a" * 280) == int(280 / 14 * 12.5 * 3)


def test_speed_meter():
    meter = SpeedMeter()
    meter.add(2, 1.0)  # too few frames: ignored
    assert meter.samples == 0
    meter.add(25, 1.0)
    assert meter.value == pytest.approx(2.0)
    meter.add(25, 2.0)
    assert meter.value == pytest.approx(0.7 * 2.0 + 0.3 * 1.0)


def stretch_vector(rate):
    """A second of sound that is never the same twice, so that only one place fits best, at one of WoW's speeds."""
    noise, sound = 1, []
    for i in range(SR):
        noise = (noise * 1103515245 + 12345) & 0x7FFFFFFF
        t = i / SR
        voice = math.sin(2 * math.pi * (120 + 60 * t) * t) * (0.5 + 0.4 * math.sin(2 * math.pi * 3 * t))
        sound.append(0.5 * voice + 0.1 * (noise / (1 << 30) - 1))
    x = np.array(sound, dtype=np.float32)
    w = Wsola(rate_to_speed(rate))
    y = np.concatenate([w.push(x[i:i + 1111]) for i in range(0, len(x), 1111)] + [w.flush()])
    return {"rate": rate, "length": len(y), "every_499th": [round(float(v), 5) for v in y[::499]]}


def test_the_stretch_is_the_same_in_rust():
    """tests/voice_vectors.json, which app/core/src/server/stretch.rs reads in its tests too."""
    import json
    from pathlib import Path
    cases = json.loads((Path(__file__).parent / "voice_vectors.json").read_text(encoding="utf-8"))["stretch"]
    assert [c["rate"] for c in cases] == [-10, -5, 5, 10]
    for case in cases:
        now = stretch_vector(case["rate"])
        assert now["length"] == case["length"]
        assert now["every_499th"] == pytest.approx(case["every_499th"], abs=1e-3), case["rate"]

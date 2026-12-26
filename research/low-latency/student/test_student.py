"""Run with python -m unittest test_student from this directory."""

import io
import os
from pathlib import Path
from types import SimpleNamespace
import unittest

from experiment import fresh
from benchmark_student import CLOCK, summarize, take


def packet(pcm):
    return len(pcm).to_bytes(4, "little") + pcm


def receive(data):
    read, write = os.pipe()
    with os.fdopen(read, "rb") as stream:
        with os.fdopen(write, "wb") as sender:
            sender.write(data)
        proc = SimpleNamespace(stdin=io.BytesIO(), stdout=stream)
        return take(proc, b"test\n", CLOCK())


class MeasurementTests(unittest.TestCase):
    def test_first_packet_is_distinct_from_active_pcm(self):
        silence = bytes(960)
        sound = b"\0\x10" * 480
        data, metrics = receive(packet(silence) + packet(sound) + packet(b""))
        self.assertEqual(data, silence + sound)
        self.assertEqual(metrics["leading_ms"], 20)
        self.assertEqual(metrics["seconds"], .04)
        self.assertLessEqual(metrics["first_ms"], metrics["active_ms"])
        self.assertLessEqual(metrics["active_ms"], metrics["end_ms"])
        self.assertGreaterEqual(metrics["playout_onset_ms"], 20)
        self.assertAlmostEqual(metrics["rtf"], metrics["end_ms"] / 40)

    def test_short_frame_does_not_borrow_energy_from_the_next(self):
        _, metrics = receive(packet(bytes(480)) + packet(b"\0\x10" * 240) + packet(b""))
        self.assertEqual(metrics["leading_ms"], 10)

    def test_malformed_silent_and_truncated_replies_fail(self):
        for reply in (packet(bytes(1)), packet(bytes(962)), packet(bytes(960)) + packet(b""), packet(b"")):
            with self.assertRaises(ValueError):
                receive(reply)
        for reply in (b"", b"\0", packet(bytes(960))[:-1], packet(bytes(960))):
            with self.assertRaises(EOFError):
                receive(reply)

    def test_p95_is_nearest_rank_and_p50_is_median(self):
        metrics = ("first_ms", "active_ms", "playout_onset_ms", "end_ms", "rtf", "peak_mib", "extra_buffer_ms")
        result = summarize([dict.fromkeys(metrics, i) for i in range(1, 21)])
        self.assertEqual(result["first_ms"], {"p50": 10.5, "p95": 19})
        self.assertEqual(result["peak_mib"], 20)

    def test_raw_teacher_timings_are_separate_from_streaming(self):
        summary = summarize([dict(native_ms=50, rtf=.05, seconds=1, cpu_s=.02)], teacher=True)
        self.assertEqual(summary["cpu_s_per_audio_s"], .02)
        self.assertEqual(summary["native_ms"]["p50"], 50)
        self.assertNotIn("first_ms", summary)

    def test_reject_checkout_output(self):
        with self.assertRaises(ValueError):
            fresh(Path(__file__).parent)


if __name__ == "__main__":
    unittest.main()

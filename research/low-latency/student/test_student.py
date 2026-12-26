"""Run with python -m unittest test_student from this directory."""

import io
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest

from experiment import digest, fresh
from benchmark_student import CLOCK, RENDERERS, prosody_arms, renderer_arms, summarize, take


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

    def test_acoustic_comparison_keeps_one_dictionary_and_transport(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)

            def fake_fit(name, legacy, vocabulary=b"vocab"):
                folder = root / name
                folder.mkdir()
                model = folder / "test.bin"
                model.write_bytes(b"SSTUD002" + bytes([int(legacy)]) * 4 + vocabulary)
                report = dict(legacy_word_names=legacy, sha256=digest(model), prompts_sha256="fixture",
                              sentences=720, epochs=60, seconds=1, phones=10, network_bytes=4)
                (folder / "fit.json").write_text(json.dumps(report))
                return model

            original, fixed = fake_fit("a", True), fake_fit("b", False)
            arms = prosody_arms(fixed, original)
            self.assertEqual(arms["legacy"], (original, "stream"))
            self.assertEqual(arms["word_ids"], (fixed, "stream"))
            self.assertEqual(arms["centered"], (fixed, "stream", "--centered"))
            self.assertEqual(arms["contrast"], (fixed, "stream", "--centered", "--pitch-contrast"))
            for name, flag in RENDERERS.items():
                pair = renderer_arms(fixed, name)
                self.assertEqual(list(pair), ["word_ids", name])
                self.assertEqual(pair["word_ids"], (fixed, "stream"))
                self.assertEqual(pair[name], (fixed, "stream", flag))
                with self.assertRaisesRegex(ValueError, "word-ID"):
                    renderer_arms(original, name)
            with self.assertRaisesRegex(ValueError, "Dictionaries"):
                prosody_arms(fake_fit("c", False, b"other"), original)
            fixed.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "does not match"):
                prosody_arms(fixed, original)


if __name__ == "__main__":
    unittest.main()

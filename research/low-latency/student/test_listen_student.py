"""Exercise the private pack without any trained model or voice samples."""

import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import numpy as np
import soundfile as sf

from experiment import audio_manifest
from listen_student import build


def fixture(path, rate, *, options=()):
    path.mkdir()
    prefix = "teacher" if rate == 16000 else "line"
    for i in range(1, 7):
        samples = np.arange(rate // 10) / rate
        test_tone = .1 * np.sin(samples * (i + rate // 1000) * 100)
        sf.write(path / f"{prefix}{i}.wav", test_tone, rate, subtype="PCM_16")
    model = None
    if prefix == "line":
        model = path / "test.bin"
        model.write_bytes(b"fixture")
    audio_manifest(path, model=model, options=options)


class ListenTests(unittest.TestCase):
    def test_balanced_reproducible_and_private(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            fixture(root / "a", 16000)
            fixture(root / "b", 24000)
            for folder in ("first", "second"):
                build(root / "a", root / "b", root / folder, seed=18)
            key = json.loads((root / "first/key.json").read_text())
            self.assertEqual(key, json.loads((root / "second/key.json").read_text()))
            self.assertEqual(sum(r["control"] == "A" for r in key["trials"]), 3)
            self.assertEqual(sorted(r["line"] for r in key["trials"]), list(range(1, 7)))
            listen = root / "first/listen"
            self.assertFalse((listen / "key.json").exists())
            self.assertEqual(len(list(listen.glob("*.wav"))), 12)
            for path in listen.glob("*.wav"):
                audio, rate = sf.read(path)
                self.assertEqual(rate, 24000)
                self.assertLess(np.max(np.abs(audio)), .892)
                self.assertEqual(path.read_bytes(), (root / "second/listen" / path.name).read_bytes())

    def test_reject_multiple_changes_and_mismatched_audio(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            fixture(root / "a", 24000)
            fixture(root / "b", 24000, options=("--centered", "--pitch-contrast"))
            with self.assertRaisesRegex(ValueError, "one model"):
                build(root / "a", root / "b", root / "bad")
            (root / "a/line2.wav").write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "Modified"):
                build(root / "a", root / "b", root / "bad")
            self.assertFalse((root / "bad").exists())


if __name__ == "__main__":
    unittest.main()

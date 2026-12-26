"""Check the build-side labels. Set STUDENT_TEST_FLITE=1 for the pinned teacher."""

import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
import wave

import numpy as np

from teacher import Segment, Teacher
from train import examples, missed_edges, text_key
from experiment import audio_manifest
from holdout import ARMS, RENDERERS, check_fit, digest, parity_teacher, render_arms, save, text_sha


class TrainingTests(unittest.TestCase):
    def test_holdout_records_the_exact_fit_and_binary(self):
        with TemporaryDirectory() as temp:
            folder = Path(temp).resolve()
            identity = dict(binary_sha256="a"*64, model_sha256="b"*64)
            save(folder, "parity", [bytes(480)]*6, 24000, "word_ids", identity=identity)
            info = json.loads((folder / "parity/word_ids/report.json").read_bytes())
            self.assertTrue(identity.items() <= info.items())

    def test_optional_renderers_are_independent(self):
        self.assertEqual(render_arms(None), ARMS)
        added = render_arms(list(RENDERERS))
        for name, flag in RENDERERS.items():
            self.assertNotIn(name, ARMS)
            self.assertEqual(added[name], (flag,))
            with self.assertRaisesRegex(ValueError, "repeated"):
                render_arms([name, name])

    def test_parity_teacher_replays_and_checks_original_samples(self):
        with TemporaryDirectory() as temp:
            folder = Path(temp).resolve()
            takes = [bytes([i, 0]) * 160 for i in range(1, 7)]
            for i, pcm in enumerate(takes, 1):
                with wave.open(str(folder / f"teacher{i}.wav"), "wb") as w:
                    w.setparams((1, 2, 16000, 0, "NONE", ""))
                    w.writeframes(pcm)
            audio_manifest(folder)
            self.assertEqual(parity_teacher(folder / "student.bin"), takes)
            (folder / "teacher2.wav").write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "differs"):
                parity_teacher(folder / "student.bin")

    def test_extra_lines_must_be_unseen_in_the_verified_training_text(self):
        prompts = ["Open this door!"] * 12
        with TemporaryDirectory() as d, patch("holdout.training_inputs", return_value=([], prompts)):
            model = Path(d) / "student.bin"
            model.write_bytes(b"test model")
            fit = dict(sha256=digest(model), sentences=12, legacy_word_names=False,
                       prompts_sha256=text_sha(prompts))
            model.with_name("fit.json").write_text(json.dumps(fit), encoding="utf-8")
            check_fit(model, None, ["A new line."])
            with self.assertRaisesRegex(ValueError, "overlap"):
                check_fit(model, None, ["OPEN, this door?"])
            with self.assertRaisesRegex(ValueError, "prompts differ"):
                prompts[0] = "A different prompt."
                check_fit(model, None, ["A new line."])
            model.write_bytes(b"modified")
            with self.assertRaisesRegex(ValueError, "corrected"):
                check_fit(model, None, ["A new line."])

    def test_repeat_changes_only_two_edge_flags(self):
        labels = [Segment("pau", 0.05, 0, False, b"0")]
        for word_id in (1, 2):
            for phone in ("iy", "b", "uh", "k"):
                labels.append(Segment(phone, labels[-1].end + 0.05, word_id, phone == "iy", b"ebook"))
        labels.append(Segment("pau", 0.50, 0, False, b"0"))
        pcm, pitch = np.zeros(8000, dtype=np.int16), np.full(101, 180.)
        fixed, targets = examples(labels, pcm, pitch)
        original, previous = examples(labels, pcm, pitch, legacy_word_names=True)
        self.assertEqual(missed_edges(labels), (1, 2))
        np.testing.assert_array_equal(targets, previous)
        np.testing.assert_array_equal(fixed[3:5, -5:-3], [[0, 1], [1, 0]])
        np.testing.assert_array_equal(original[3:5, -5:-3], [[0, 0], [0, 0]])
        self.assertEqual(np.count_nonzero(fixed != original), 2)

    def test_adjacent_single_phone_repeats_count_each_row_once(self):
        labels = [Segment("iy", 0.1 * word, word, True, b"e") for word in (1, 2, 3)]
        self.assertEqual(missed_edges(labels), (2, 3))

    def test_check_whole_normalized_sentences(self):
        self.assertEqual(text_key("Say it, AGAIN!"), text_key("  say   it again."))
        self.assertNotEqual(text_key("say it"), text_key("say it again"))

    @unittest.skipUnless(os.environ.get("STUDENT_TEST_FLITE") == "1", "requires pinned Flite")
    def test_live_word_items_distinguish_adjacent_repetitions(self):
        labels, _, _ = Teacher().say("ebook ebook.")
        self.assertEqual(missed_edges(labels), (1, 2))
        self.assertEqual({s.word_id for s in labels if s.phone != "pau"}, {1, 2})


if __name__ == "__main__":
    unittest.main()

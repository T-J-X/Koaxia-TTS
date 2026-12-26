"""Check the build-side labels. Set STUDENT_TEST_FLITE=1 for the pinned teacher."""

import os
import unittest

import numpy as np

from teacher import Segment, Teacher
from train import examples, missed_edges, text_key


class TrainingTests(unittest.TestCase):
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

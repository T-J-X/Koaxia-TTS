import sys
import unittest
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from beta_qualification import inventory, require_version, VERSION, LEGACY, QUALIFIED, NEW_VOICE


def pins(stem):
    source = Path(__file__).resolve().parents[1] / "kit-inputs" / (stem + ".sha256")
    return {n: (h, int(s)) for h, s, n in (line.split(None, 2) for line in source.read_text().splitlines())}


class QualificationTests(unittest.TestCase):
    def test_legacy_and_candidate(self):
        legacy = inventory(pins)
        candidate = inventory(pins, VERSION)
        self.assertEqual(legacy, pins(LEGACY))
        self.assertEqual(candidate, pins(QUALIFIED))
        self.assertEqual(len(candidate), 20)
        self.assertEqual(candidate["voice.json"], NEW_VOICE)
        self.assertEqual([n for n in legacy if legacy[n] != candidate[n]], ["voice.json"])

    def test_manual_verifier_candidate_inventory(self):
        from verify_beta_artifact import require_candidate_voice
        actual = {"voices/sovits-v2pro/" + n: (h, str(s)) for n, (h, s) in pins(QUALIFIED).items()}
        require_candidate_voice(actual)
        actual["voices/sovits-v2pro/voice.json"] = tuple(str(v) for v in pins(LEGACY)["voice.json"])
        with self.assertRaises(ValueError):
            require_candidate_voice(actual)

    def test_version_guard(self):
        require_version(VERSION, VERSION)
        require_version("v0.100.0", None)
        with self.assertRaises(ValueError):
            require_version(VERSION, None)
        for version in (None, "v0.100.0", "v0.14.1"):
            with self.assertRaises(ValueError):
                require_version(version, VERSION)
        with self.assertRaises(ValueError):
            inventory(pins, "v0.100.0")

    def test_unrelated_drift_rejected(self):
        def drift(stem):
            result = pins(stem)
            if stem == QUALIFIED:
                result[next(n for n in result if n != "voice.json")] = ("0" * 64, 1)
            return result
        with self.assertRaises(ValueError):
            inventory(drift, VERSION)

if __name__ == "__main__": unittest.main()

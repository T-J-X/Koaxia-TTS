"""Bounded checks of the derived-wheel selection and fail-closed contract."""
import hashlib
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import kit
import transformers_backport as backport


class TransformersBackportTests(unittest.TestCase):
    def test_exact_inventory_and_sources(self):
        name, sha, size = backport.WHEEL_RECEIPT
        self.assertEqual(kit.read_lock()[backport.PACKAGE], backport.VERSION)
        self.assertEqual(kit.read_kit_files()["wheels/" + name], (sha, size))
        self.assertTrue(backport.inputs_digest_ok())
        self.assertNotIn("wheels/transformers-5.15.1-py3-none-any.whl", kit.read_kit_files())
        self.assertFalse(kit.check_lock_against_wheels(kit.read_lock(),
                         [p.split("/", 1)[1] for p in kit.read_kit_files() if p.startswith("wheels/")]))

    def test_wrong_receipt_fails_before_download(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(backport, "fetch_input") as fetch:
            with self.assertRaisesRegex(ValueError, "receipt changed"):
                backport.build(Path(tmp)/backport.WHEEL_RECEIPT[0], ("0"*64, 1))
            fetch.assert_not_called()

    def test_invalid_notice_refused_before_download(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(backport, "inputs_digest_ok", return_value=False), patch.object(backport, "fetch_input") as fetch:
            with self.assertRaisesRegex(ValueError, "receipt changed"):
                backport.build(Path(tmp)/backport.WHEEL_RECEIPT[0], backport.WHEEL_RECEIPT[1:])
            fetch.assert_not_called()

    def test_cached_corrupt_wheel_does_not_bypass_builder(self):
        with tempfile.TemporaryDirectory() as tmp, patch.dict(os.environ, {"KOAXIA_TRANSFORMERS_BUILD_PYTHON": ""}), patch.object(backport, "fetch_input") as fetch:
            target = Path(tmp)/backport.WHEEL_RECEIPT[0]
            target.write_bytes(b"wrong")
            with self.assertRaisesRegex(ValueError, "exact Python"):
                backport.build(target, backport.WHEEL_RECEIPT[1:])
            fetch.assert_not_called()


if __name__ == "__main__":
    unittest.main()

"""Small artifact guard tests; no downloads, installs or model loads."""
import json
import hashlib
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from alpha_inference_smoke import checked_wheel_expanded_size, safe_name, verify_regular, verify_receipt, RECEIPT_NAME


class AlphaSmokeArtifactTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)

    def test_safe_wheel_paths_and_expanded_size(self):
        wheel = self.root / "safe.whl"
        with zipfile.ZipFile(wheel, "w") as archive:
            archive.writestr("package/module.py", b"abc")
            archive.writestr("package.dist-info/METADATA", b"xyz")
        self.assertEqual(checked_wheel_expanded_size(wheel), 6)
        self.assertEqual(verify_regular(self.root, "safe.whl"), wheel)

    def test_reject_traversal_absolute_and_alias_paths(self):
        for name in ("../escape", "/absolute", "C:/escape", "a/../escape", "package/bad.",
                     "a" + chr(92) + "escape", "a//b"):
            self.assertFalse(safe_name(name))
            with self.assertRaises(ValueError):
                verify_regular(self.root, name)
        wheel = self.root / "bad.whl"
        with zipfile.ZipFile(wheel, "w") as archive:
            archive.writestr("package/a.py", b"1")
            archive.writestr("package/A.py", b"2")
        with self.assertRaises(ValueError):
            checked_wheel_expanded_size(wheel)


    def test_receipt_rejects_other_commit_changed_bytes_or_extra_member(self):
        member = self.root / "locked.txt"
        member.write_bytes(b"abc")
        data = {"commit": "a" * 40, "files": {"locked.txt": [hashlib.sha256(b"abc").hexdigest(), 3]},
                "expanded": 3, "largest": 3}
        (self.root / RECEIPT_NAME).write_text(json.dumps(data), encoding="utf-8")
        with patch("alpha_inference_smoke.input_names", return_value={"locked.txt"}), patch(
                "alpha_inference_smoke.verify_pinned_inputs", return_value=(3, 3)):
            self.assertEqual(verify_receipt(self.root, "a" * 40), (3, 3))
            with self.assertRaisesRegex(ValueError, "commit"):
                verify_receipt(self.root, "b" * 40)
            member.write_bytes(b"bad")
            with self.assertRaisesRegex(ValueError, "receipt mismatch"):
                verify_receipt(self.root, "a" * 40)
            member.write_bytes(b"abc")
            (self.root / "unexpected.bin").write_bytes(b"x")
            with self.assertRaisesRegex(ValueError, "unexpected file"):
                verify_receipt(self.root, "a" * 40)

"""Exact Git blob integrity must survive Windows's checkout line endings."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import alpha_inference_smoke as smoke


class AlphaSmokeGitBlobTests(unittest.TestCase):
    def test_checkout_crlf_does_not_change_exact_artifact_comparison(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "source"
            repo.mkdir()
            artifact = root / "artifact"
            artifact.mkdir()
            lock = repo / "requirements-lock.txt"
            manifest = repo / "kit-files.sha256"
            expected_lock = b"one==1.2.3\nother==0.1.0\n"
            expected_manifest = b"deadbeef 12 wheels/one.whl\n"
            lock.write_bytes(expected_lock)
            manifest.write_bytes(expected_manifest)
            def git(*args):
                return subprocess.check_output(["git", "-C", str(repo), *args], stderr=subprocess.PIPE)
            git("init", "--quiet")
            git("-c", "core.autocrlf=false", "add", "requirements-lock.txt", "kit-files.sha256")
            git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                "-c", "commit.gpgsign=false", "-c", "core.hooksPath=" + str(root/"no-hooks"),
                "commit", "--quiet", "-m", "fixture only")
            git("config", "core.autocrlf", "true")
            for p, data in ((lock, expected_lock), (manifest, expected_manifest)):
                # The actual Git checkout filter, not a loose normalization in the verifier.
                filtered = git("cat-file", "--filters", "--path=" + p.name, "HEAD:" + p.name)
                self.assertEqual(filtered, data.replace(b"\n", b"\r\n"))
                p.write_bytes(filtered)
            (artifact / smoke.LOCK_NAME).write_bytes(expected_lock)
            (artifact / smoke.MANIFEST_NAME).write_bytes(expected_manifest)
            with patch.object(smoke.kit, "ROOT", repo):
                self.assertEqual(smoke.verify_reviewed_input(artifact, smoke.LOCK_NAME, lock, "lock").read_bytes(),
                                 expected_lock)
                self.assertEqual(smoke.verify_reviewed_input(artifact, smoke.MANIFEST_NAME, manifest, "manifest").read_bytes(),
                                 expected_manifest)
                for changed in (b"one==9.9.9\nother==0.1.0\n", expected_lock.replace(b"\n", b"\r\n"), expected_lock+b" "):
                    (artifact / smoke.LOCK_NAME).write_bytes(changed)
                    with self.assertRaisesRegex(ValueError, "artifact lock differs"):
                        smoke.verify_reviewed_input(artifact, smoke.LOCK_NAME, lock, "lock")
                (artifact / smoke.MANIFEST_NAME).write_bytes(expected_manifest.replace(b"deadbeef", b"deadbeed"))
                with self.assertRaisesRegex(ValueError, "artifact manifest differs"):
                    smoke.verify_reviewed_input(artifact, smoke.MANIFEST_NAME, manifest, "manifest")


if __name__ == "__main__":
    unittest.main()

"""Synthetic checkpoint-path tests. No import of Accelerate/Torch, no weights loaded."""
import sys
import types
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import kit
import accelerate_backport as backport

# The helper is new in the exact pinned source patch; test those exact added bytes
# without importing Accelerate, Torch, or requiring a network/source download.
section = backport.PATCH.read_text(encoding="utf-8").split("+++ b/src/accelerate/utils/_checkpoint_paths.py\n", 1)[1]
section = section.split("\n--- ", 1)[0]
source = "\n".join(line[1:] for line in section.splitlines() if line.startswith("+")) + "\n"
guard = types.ModuleType("checkpoint_paths")
exec(compile(source, "_checkpoint_paths.py", "exec"), guard.__dict__)

class Paths(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.root = self.base / "model"
        self.root.mkdir()
        self.index = self.root / "model.safetensors.index.json"
        self.outside = self.base / "outside.bin"
        self.outside.write_bytes(b"not a model")
        (self.root / "shard.safetensors").write_bytes(b"x")
        (self.root / "nested").mkdir()
        (self.root / "nested/shard2.safetensors").write_bytes(b"y")

    def map(self, names):
        self.index.write_text(json.dumps({"weight_map": names}), encoding="utf-8")

    def symlink(self, path, target, directory=False):
        try:
            path.symlink_to(target, target_is_directory=directory)
        except OSError:
            self.skipTest("host does not permit symlinks")

    def test_valid_nested_and_legacy_flat_maps_and_dedup(self):
        self.map({"a": "./shard.safetensors", "b": "shard.safetensors", "c": "nested/shard2.safetensors"})
        result = guard.read_shard_index(self.index)
        self.assertEqual(set(result), {str(self.root / "shard.safetensors"), str(self.root / "nested/shard2.safetensors")})
        self.index.write_text(json.dumps({"a": "nested/shard2.safetensors"}), encoding="utf-8")
        self.assertEqual(guard.read_shard_index(self.index), [str(self.root / "nested/shard2.safetensors")])

    def test_lexical_escape_windows_and_nonregular_paths(self):
        for name in ("../outside.bin", "nested/../../outside.bin", str(self.outside), "/outside", r"C:\outside.bin",
                     r"..\outside.bin", "C:outside.bin", r"\\server\share\file", r"\\.\pipe\name",
                     "shard.safetensors:stream", "NUL", "CON.txt", "COM1.bin", "LPT9", "shard.safetensors.",
                     "nested//shard2.safetensors", "missing.safetensors", "nested", "", None, [], {}):
            with self.subTest(name=name):
                self.map({"a": "shard.safetensors", "b": name})
                with self.assertRaises(ValueError):
                    guard.read_shard_index(self.index)

    def test_duplicate_malformed_and_bounded_index(self):
        for raw in (
            '{"weight_map":{"x":"../outside.bin","x":"shard.safetensors"}}',
            '{"weight_map":{"x":"shard.safetensors","x":"../outside.bin"}}',
            '{"weight_map":{"x":"shard.safetensors"},"weight_map":{"x":"shard.safetensors"}}',
            '{"weight_map":{"x":"shard.safetensors"},"metadata":{"x":1,"x":2}}',
            '{"weight_map":{"x":"shard.safetensors"},"metadata":{"x":NaN}}',
            '{"weight_map":[]}', '{"weight_map":null}', '{"weight_map":{}}', '[]', '{broken',
        ):
            with self.subTest(raw=raw):
                self.index.write_text(raw, encoding="utf-8")
                with self.assertRaises(ValueError):
                    guard.read_shard_index(self.index)
        valid = b'{"weight_map":{"x":"shard.safetensors"}}'
        with patch.object(guard, "MAX_INDEX_BYTES", 128):
            self.index.write_bytes(valid.ljust(128, b" "))
            self.assertTrue(guard.read_shard_index(self.index))
            self.index.write_bytes(valid.ljust(129, b" "))
            with self.assertRaisesRegex(ValueError, "size limit"):
                guard.read_shard_index(self.index)

    def test_empty_file_rejected(self):
        (self.root / "empty.bin").touch()
        self.map({"x": "empty.bin"})
        with self.assertRaises(ValueError):
            guard.read_shard_index(self.index)
        with self.assertRaises(ValueError):
            guard.explicit_checkpoint_file(self.root / "empty.bin")

    def test_within_root_symlink_allowed_outside_rejected(self):
        self.symlink(self.root / "inside.safetensors", self.root / "shard.safetensors")
        self.map({"x": "inside.safetensors"})
        self.assertEqual(guard.read_shard_index(self.index), [str(self.root / "inside.safetensors")])
        self.symlink(self.root / "escape.safetensors", self.outside)
        self.map({"x": "escape.safetensors"})
        with self.assertRaises(ValueError):
            guard.read_shard_index(self.index)
        self.symlink(self.root / "outside-dir", self.base, True)
        self.map({"x": "outside-dir/outside.bin"})
        with self.assertRaises(ValueError):
            guard.read_shard_index(self.index)

    def test_index_symlink_outside_rejected(self):
        self.outside.write_text(json.dumps({"weight_map": {"x": "shard.safetensors"}}))
        self.symlink(self.index, self.outside)
        with self.assertRaises(ValueError):
            guard.read_shard_index(self.index)

    def test_cache_same_repo_direct_blob_links_supported(self):
        repo = self.base / "models--owner--model"
        rev = repo / "snapshots" / ("a" * 40)
        rev.mkdir(parents=True)
        blobs = repo / "blobs"
        blobs.mkdir()
        blob = blobs / ("b" * 64)
        blob.write_bytes(b"weights")
        blob_index = blobs / ("c" * 40)
        blob_index.write_text(json.dumps({"weight_map": {"x": "model.safetensors"}}))
        index = rev / "model.safetensors.index.json"
        self.symlink(index, blob_index)
        shard = rev / "model.safetensors"
        self.symlink(shard, blob)
        self.assertEqual(guard.read_shard_index(index), [str(shard)])
        self.assertEqual(guard.checkpoint_member(rev, shard.name), str(shard))
        # Explicit traversal in the index remains forbidden even toward the correct blobs.
        blob_index.write_text(json.dumps({"weight_map": {"x": "../../blobs/" + blob.name}}))
        with self.assertRaises(ValueError):
            guard.read_shard_index(index)
        blob_index.write_text(json.dumps({"weight_map": {"x": "model.safetensors"}}))
        other = self.base / "models--other--model" / "blobs"
        other.mkdir(parents=True)
        other_blob = other / ("d" * 64)
        other_blob.write_bytes(b"other")
        shard.unlink()
        self.symlink(shard, other_blob)
        with self.assertRaises(ValueError):
            guard.read_shard_index(index)

    def test_cache_blob_chain_and_fake_blob_directory_rejected(self):
        repo = self.base / "models--owner--fake"
        rev = repo / "snapshots" / ("a" * 40)
        rev.mkdir(parents=True)
        blobs = repo / "blobs"
        blobs.mkdir()
        linked_blob = blobs / ("b" * 64)
        self.symlink(linked_blob, self.outside)
        shard = rev / "model.safetensors"
        self.symlink(shard, linked_blob)
        with self.assertRaises(ValueError):
            guard.checkpoint_member(rev, shard.name)
        shard.unlink()
        linked_blob.unlink()
        blobs.rmdir()
        outside_blobs = self.base / "outside-blobs"
        outside_blobs.mkdir()
        outside_blob = outside_blobs / ("b" * 64)
        outside_blob.write_bytes(b"weights")
        self.symlink(blobs, outside_blobs, True)
        self.symlink(shard, blobs / outside_blob.name)
        with self.assertRaises(ValueError):
            guard.checkpoint_member(rev, shard.name)

    @unittest.skipUnless(hasattr(os, "mkfifo"), "requires POSIX FIFO")
    def test_fifo_index_and_shard_rejected_without_opening(self):
        fifo = self.root / "fifo.bin"
        os.mkfifo(fifo)
        self.map({"x": fifo.name})
        with self.assertRaises(ValueError):
            guard.read_shard_index(self.index)
        self.index.unlink()
        os.mkfifo(self.index)
        with self.assertRaises(ValueError):
            guard.read_shard_index(self.index)
        with self.assertRaises(ValueError):
            guard.explicit_checkpoint_file(fifo)

    def test_pinned_source_patch_redirects_actual_loader_to_guard(self):
        self.assertTrue(backport.inputs_digest_ok())
        text = backport.PATCH.read_text(encoding="utf-8")
        self.assertIn("+        checkpoint_files = read_shard_index(index_filename)", text)
        self.assertIn("+        checkpoint_files = [checkpoint_member(checkpoint,", text)
        self.assertIn("+        checkpoint_files = [explicit_checkpoint_file(f)", text)

    def test_exact_derived_receipt_and_not_generic_source_exemption(self):
        name, sha, size = backport.WHEEL_RECEIPT
        self.assertEqual(kit.read_lock()[backport.PACKAGE], backport.VERSION)
        self.assertEqual(kit.read_kit_files()["wheels/" + name], (sha, size))
        self.assertNotIn(backport.PACKAGE, kit.SDIST_BUILT)
        self.assertFalse(kit.wheel_sources({"wheels/" + name: (sha, size)}))

    def test_wrong_receipt_fails_before_download(self):
        with patch.object(backport, "fetch_input") as fetch:
            with self.assertRaisesRegex(ValueError, "receipt changed"):
                backport.build(self.root / backport.WHEEL_RECEIPT[0], ("0" * 64, 1))
            fetch.assert_not_called()

    def test_corrupt_cache_without_exact_builder_fails_closed(self):
        target = self.root / backport.WHEEL_RECEIPT[0]
        target.write_bytes(b"corrupt")
        with patch.dict(os.environ, {"KOAXIA_TRANSFORMERS_BUILD_PYTHON": ""}), patch.object(backport, "fetch_input") as fetch:
            with self.assertRaisesRegex(ValueError, "exact Python"):
                backport.build(target, backport.WHEEL_RECEIPT[1:])
            fetch.assert_not_called()


if __name__ == "__main__":
    unittest.main()

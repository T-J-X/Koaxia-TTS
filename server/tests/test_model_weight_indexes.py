"""Local sharded checkpoint preflight: fixtures only, never run a model loader."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from kafkatts.models import is_hf_complete, validate_local_weight_indexes


class WeightIndexTests(unittest.TestCase):
    def setUp(self):
        self.tmp = TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name) / "model"
        self.root.mkdir()
        (self.root / "config.json").write_text("{}", encoding="utf-8")
        (self.root / "model.safetensors").write_bytes(b"weights")
        self.nested = self.root / "speech_tokenizer"
        self.nested.mkdir()
        self.index = self.nested / "model.safetensors.index.json"
        (self.nested / "shard.safetensors").write_bytes(b"shard")
        self.outside = Path(self.tmp.name) / "outside.safetensors"
        self.outside.write_bytes(b"outside")

    def index_map(self, value):
        self.index.write_text(json.dumps({"weight_map": value}), encoding="utf-8")

    def test_valid_single_and_nested_sharded_models(self):
        validate_local_weight_indexes(self.root)  # unsharded
        self.assertTrue(is_hf_complete(self.root))
        self.index_map({"first": "shard.safetensors", "second": "shard.safetensors"})
        validate_local_weight_indexes(self.root)
        self.assertTrue(is_hf_complete(self.root))
        (self.nested / "subfolder").mkdir()
        (self.nested / "subfolder" / "shard.bin").write_bytes(b"nested")
        self.index_map({"first": "subfolder/shard.bin"})
        validate_local_weight_indexes(self.root)

    def test_traversal_absolute_and_malformed_maps_fail_closed(self):
        for value in ("../../outside.safetensors", "../model.safetensors", r"..\..\outside.safetensors",
                      str(self.outside), "C:/outside.safetensors", "shard.safetensors:stream",
                      "missing.safetensors", "", ["shard.safetensors"], {"bad": "path"}, None):
            with self.subTest(value=value):
                self.index_map({"weight": value})
                with self.assertRaises((OSError, ValueError)):
                    validate_local_weight_indexes(self.root)
                self.assertFalse(is_hf_complete(self.root))
        for value in ({}, [], None):
            self.index_map(value)
            self.assertFalse(is_hf_complete(self.root))
        self.index.write_text("{broken json", encoding="utf-8")
        self.assertFalse(is_hf_complete(self.root))

    def test_duplicate_json_fields_and_invalid_constants_rejected(self):
        for data in (
            '{"weight_map":{"weight":"shard.safetensors","weight":"../../outside.safetensors"}}',
            '{"weight_map":{"weight":"../../outside.safetensors","weight":"shard.safetensors"}}',
            '{"weight_map":{"weight":"shard.safetensors"},"weight_map":{"weight":"shard.safetensors"}}',
            '{"weight_map":{"weight":"shard.safetensors"},"metadata":{"x":0,"x":1}}',
            '{"weight_map":{"weight":"shard.safetensors"},"metadata":{"x":NaN}}',
        ):
            with self.subTest(data=data):
                self.index.write_text(data, encoding="utf-8")
                with self.assertRaises(ValueError):
                    validate_local_weight_indexes(self.root)
                self.assertFalse(is_hf_complete(self.root))

    def test_index_read_is_bounded(self):
        raw = b'{"weight_map":{"weight":"shard.safetensors"}}'
        # Tiny fixture with the production limit temporarily substituted.
        with patch("kafkatts.models.WEIGHT_INDEX_MAX_BYTES", 128):
            self.index.write_bytes(raw.ljust(128, b" "))
            validate_local_weight_indexes(self.root)
            self.index.write_bytes(raw.ljust(129, b" "))
            with self.assertRaisesRegex(ValueError, "exceeds 128 bytes"):
                validate_local_weight_indexes(self.root)
            self.assertFalse(is_hf_complete(self.root))

    def test_symlink_shard_outside_index_parent_rejected(self):
        link = self.nested / "link.safetensors"
        try:
            link.symlink_to(self.outside)
        except OSError:
            self.skipTest("this host does not permit file symlinks")
        self.index_map({"weight": link.name})
        with self.assertRaises(ValueError):
            validate_local_weight_indexes(self.root)

    def test_both_qwen_loading_paths_stop_before_torch_or_loader(self):
        from kafkatts.backends import QwenBackend
        self.index_map({"weight": "../../outside.safetensors"})
        for engine in ("auto", "fast", "hf"):
            with self.subTest(engine=engine):
                backend = QwenBackend(str(self.root), device="cpu", engine=engine)
                with patch.object(backend, "_load_fast") as loader:
                    with self.assertRaises(ValueError):
                        backend.load()
                    loader.assert_not_called()


if __name__ == "__main__":
    unittest.main()

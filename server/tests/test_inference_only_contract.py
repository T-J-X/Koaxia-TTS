"""Contracts for the separate inference-only Alpha dependency candidate.

The static test covers **direct imports in Koaxia-owned runtime source only**.
The opt-in subprocess test must run in the clean candidate venv where
KAFKA_TTS_REQUIRE_INFERENCE_ONLY=1, with the exact local distribution installed.
It imports the engines but does not load any weights, talk to providers or use GPU.
The existing tiny-Qwen, LuxTTS/Piper and installer suites remain separate gates.
"""

import ast
import os
from pathlib import Path
import subprocess
import sys
import unittest

SERVER = Path(__file__).resolve().parents[1]
# Optional upstream demo or historical Python tray dependencies. Custom engines
# explicitly installed by users are outside this shipped built-in source check.
FORBIDDEN = {"gradio", "gradio_client", "hf_gradio", "orjson", "PIL", "pystray"}


def direct_imports(tree):
    """Direct syntax and literal dynamic imports, not a transitive import audit."""
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            yield from ((alias.name.split(".")[0], node.lineno) for alias in node.names)
        elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
            yield node.module.split(".")[0], node.lineno
        elif isinstance(node, ast.Call) and node.args and isinstance(node.args[0], ast.Constant):
            named = isinstance(node.func, ast.Name) and node.func.id in {"__import__", "import_module"}
            qualified = (isinstance(node.func, ast.Attribute) and node.func.attr == "import_module"
                         and isinstance(node.func.value, ast.Name) and node.func.value.id == "importlib")
            if (named or qualified) and isinstance(node.args[0].value, str):
                yield node.args[0].value.split(".")[0], node.lineno


class InferenceOnlyContractTests(unittest.TestCase):
    def test_builtin_server_source_has_no_direct_demo_dependency_imports(self):
        paths = [SERVER / "kafka_server.py", *sorted((SERVER / "kafkatts").rglob("*.py"))]
        self.assertGreater(len(paths), 20, "expected shipped server source")
        unexpected = []
        for path in paths:
            tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
            unexpected.extend(f"{path.relative_to(SERVER)}:{line}: {name}"
                              for name, line in direct_imports(tree) if name in FORBIDDEN)
        self.assertFalse(unexpected, "\n".join(unexpected))

    def test_direct_import_detector_handles_normal_and_literal_dynamic_forms(self):
        tree = ast.parse("import PIL.Image\nfrom gradio import Blocks\n"
                         "__import__('orjson')\nimportlib.import_module('pystray')\n"
                         "from . import gradio\n")
        self.assertEqual({name for name, _ in direct_imports(tree)}, {"PIL", "gradio", "orjson", "pystray"})

    @unittest.skipUnless(os.environ.get("KAFKA_TTS_REQUIRE_INFERENCE_ONLY") == "1",
                         "requires explicitly selected clean inference-only candidate venv")
    def test_candidate_engine_imports_without_demo_or_legacy_tray_packages(self):
        script = r'''
from importlib import metadata, util
import os
import sys
sys.path.insert(0, sys.argv[1])
assert metadata.version("qwen-tts-hf") == "0.1.1.post1+koaxia.1"
assert metadata.version("faster-qwen3-tts") == "0.5.4"
assert metadata.version("transformers") == "5.15.1+koaxia.1"
import transformers
assert transformers.__version__ == "5.15.1+koaxia.1"
assert metadata.version("accelerate") == "1.12.0+koaxia.1"
import accelerate
from accelerate.utils.modeling import load_checkpoint_in_model
from accelerate.utils._checkpoint_paths import read_shard_index
assert accelerate.__version__ == "1.12.0+koaxia.1"
assert load_checkpoint_in_model.__globals__["read_shard_index"] is read_shard_index
for dist in ("gradio", "gradio-client", "hf-gradio", "orjson", "Pillow", "pystray"):
    try:
        value = metadata.version(dist)
    except metadata.PackageNotFoundError:
        pass
    else:
        raise AssertionError(f"Unexpected optional package: {dist}=={value}")
for module in ("gradio", "gradio_client", "hf_gradio", "orjson", "PIL", "pystray"):
    assert util.find_spec(module) is None, f"Unexpected importable module: {module}"
# Import the actual engine-side modules/symbols; no from_pretrained, loading,
# provider request, subprocess worker launch or audio generation is performed.
from faster_qwen3_tts import FasterQwen3TTS
from qwen_tts.inference.qwen3_tts_model import Qwen3TTSModel
from kafkatts.backends import QwenBackend
from kafkatts.luxtts import LuxTTSBackend
from kafkatts.supervisor import PiperFallback
import piper
assert all(obj is not None for obj in (FasterQwen3TTS, Qwen3TTSModel, QwenBackend,
                                      LuxTTSBackend, PiperFallback, piper))
assert not {"gradio", "gradio_client", "hf_gradio", "orjson", "PIL", "pystray"} & set(sys.modules)
print("candidate engine import smoke: OK")
'''
        env = dict(os.environ, HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1", CUDA_VISIBLE_DEVICES="")
        proc = subprocess.run([sys.executable, "-I", "-B", "-c", script, str(SERVER)],
                              env=env, capture_output=True, text=True, timeout=120)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("candidate engine import smoke: OK", proc.stdout)


if __name__ == "__main__":
    unittest.main()

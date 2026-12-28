"""Explicit experimental public voice export; never a release/kit builder.

Requires a clean exact signed base plus reviewed candidate additions, already
present pinned public inputs, and a manually selected candidate ID. Output is
a new private temporary directory, not a caller-supplied voice/installer path.
Does not download weights, publish, modify an inventory or call the kit builder.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from public_voice_sqrt_candidate import CANDIDATE_ID, sqrt_f32_le

BASE = "46c7a0bd3849eaafc7b4d6590810b3f5998a27a2"
CANDIDATE_PATHS = (
    "tools/public_voice_sqrt_candidate.py",
    "tools/tests/test_public_voice_sqrt_candidate.py",
    "tools/experimental_public_voice_export.py",
)
ENERGY_SHA = "0fffde8370aba68909766b50af4a467ff94af86039e8e22c46f61396cf8e6e88"
MAGNITUDE_SHA = "1110c05b86025104ff990679086975f524bd65b1d90ca1f00442957593b5bea8"
PROMPT_SHA = "d89dccaa0b5615edb6760366f5bd604051e41aaf9a16c09b02ff5649a544c6b3"
ROOT = Path(__file__).resolve().parents[1]


def check_base() -> None:
    """Reject any change to the approved tracked tree except candidate additions."""
    # git diff compares the working tree with the exact historical commit, not HEAD.
    excluded = [f":(exclude){name}" for name in CANDIDATE_PATHS]
    subprocess.run(
        ["git", "-C", str(ROOT), "diff", "--quiet", BASE, "--", ".", *excluded],
        check=True,
    )
    # Explicitly check that these are additions, never substitutions for base files.
    names = subprocess.check_output(
        ["git", "-C", str(ROOT), "ls-tree", "-r", "--name-only", BASE, "--", *CANDIDATE_PATHS],
        text=True,
    ).splitlines()
    if names:
        raise ValueError("candidate paths unexpectedly existed in the approved base")
    # Prevent untracked import shadowing alongside the exporter.
    extra = subprocess.check_output(
        ["git", "-C", str(ROOT), "ls-files", "--others", "--exclude-standard", "--", "tools"],
        text=True,
    ).splitlines()
    if set(extra) - set(CANDIDATE_PATHS):
        raise ValueError("unexpected untracked tools in candidate checkout")
    # Bind the arithmetic implementation to the model-free tested exact bytes.
    if hashlib.sha256((ROOT / CANDIDATE_PATHS[0]).read_bytes()).hexdigest() != (
        "a0a3dbf0738a63c93aaa629b6dff2d3fca1606aed644cf7c65f8e18c845ee0fc"
    ):
        raise ValueError("unexpected candidate implementation")


def candidate_magnitude(spec, diagnostic=None):
    """Preserve the legacy operation sequence up to energy; change only sqrt."""
    import torch

    squared = torch.view_as_real(spec).pow(2)
    summed = squared.sum(-1)
    energy = summed + 1e-8
    if energy.device.type != "cpu" or energy.dtype != torch.float32:
        raise ValueError("candidate expects CPU float32 energy")
    raw = energy.detach().contiguous().numpy().tobytes(order="C")
    if sys.byteorder != "little" or hashlib.sha256(raw).hexdigest() != ENERGY_SHA:
        raise ValueError("unreviewed reference energy")
    data = sqrt_f32_le(raw)
    if hashlib.sha256(data).hexdigest() != MAGNITUDE_SHA:
        raise ValueError("candidate reference digest changed")
    refer = torch.frombuffer(bytearray(data), dtype=torch.float32).reshape(energy.shape)
    if diagnostic is not None:
        for name, field in (("squared", squared), ("sum", summed), ("energy", energy)):
            ary = field.detach().cpu().contiguous().numpy()
            diagnostic("clip.magnitude." + name, tuple(ary.shape), ary.dtype.str,
                       ary.tobytes(order="C"))
        diagnostic("clip.magnitude.candidate." + CANDIDATE_ID, tuple(energy.shape), "<f4", data)
    return refer


def parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--candidate", required=True, choices=[CANDIDATE_ID])
    p.add_argument("--source", required=True, type=Path,
                   help="existing pinned public v2 Pro inputs; no download")
    return p


def main(argv=None) -> int:
    args = parser().parse_args(argv)
    if platform.system() != "Linux" or platform.machine() != "x86_64":
        raise ValueError("qualification requires Linux x86_64")
    if platform.python_version() != "3.12.16":
        raise ValueError("qualification requires Python 3.12.16")
    if "torch" in sys.modules or "numpy" in sys.modules:
        raise ValueError("qualification requires a fresh Python process")
    check_base()

    import native_kit

    source = args.source.absolute()
    if native_kit.linked(source) or not source.is_dir():
        raise ValueError("source must be existing unlinked pinned inputs")
    native_kit.check_reference()
    native_kit.check_public_source(source)

    # A private fresh child of the literal Linux scratch area. No --out option.
    scratch = Path("/tmp")
    if native_kit.linked(scratch) or not scratch.is_dir():
        raise ValueError("expected an unlinked Linux scratch directory")
    run = Path(tempfile.mkdtemp(prefix="koaxia-experimental-sqrt-rne-v1-", dir=scratch))
    out = run / "experimental-only-voice"
    if native_kit.linked(out) or out.exists() or source in (out, *out.parents):
        raise ValueError("candidate output must be isolated from existing inputs")
    # Keep optional caches and numerical dispatch private to this process.
    os.environ.update(OMP_NUM_THREADS="1", MKL_NUM_THREADS="1", OPENBLAS_NUM_THREADS="1",
                      MKL_CBWR="COMPATIBLE", ATEN_CPU_CAPABILITY="default",
                      TOKENIZERS_PARALLELISM="false", CUDA_VISIBLE_DEVICES="",
                      HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1",
                      NUMBA_CACHE_DIR=str(run / "numba-cache"))
    from importlib.metadata import version
    pinned = {
        "torch": "2.8.0+cpu", "torchaudio": "2.8.0+cpu", "numpy": "2.5.5",
        "scipy": "1.18.1", "onnx": "1.24.0", "onnxruntime": "1.32.0",
        "transformers": "4.57.6", "huggingface-hub": "0.36.2",
        "tokenizers": "0.22.2", "safetensors": "0.8.0", "resampy": "0.4.3",
        "soundfile": "0.14.0", "numba": "0.68.1", "llvmlite": "0.50.0",
        "g2p_en": "2.1.0", "wordsegment": "1.3.1", "cabarchive": "0.2.5",
    }
    for package, expected in pinned.items():
        if version(package) != expected:
            raise ValueError(f"wrong pinned package: {package}")

    import torch
    torch.backends.mkldnn.enabled = False
    if (torch.__version__ != "2.8.0+cpu" or torch.version.cuda is not None
            or torch.get_num_threads() != 1 or torch.backends.cpu.get_cpu_capability() != "NO AVX"):
        raise ValueError("expected single-threaded baseline CPU kernels")
    import export_sovits_onnx as legacy
    if legacy.checkout_around(out):
        raise ValueError("experimental output cannot be in a checkout")

    # Only this standalone process changes the function binding. The legacy
    # exporter source, default call, workflow, and approved pins stay untouched.
    original = legacy.reference_magnitude
    legacy.reference_magnitude = candidate_magnitude
    try:
        if legacy.main(["--gpt-sovits", str(source), "--out", str(out),
                        "--two-graphs", "--fp16", "--int8", "--verify"],
                       diagnostic=native_kit.public_stage_digest):
            raise ValueError("candidate graph comparison failed")
    finally:
        legacy.reference_magnitude = original

    # Read exact expected 20 names, never create a release inventory.
    approved = native_kit.pins("sovits-v2pro")
    native_kit.exact(out, approved)
    voice = json.loads((out / "voice.json").read_text(encoding="utf-8"))
    prompt = voice["prompt"]
    ge = voice["ge"]
    if (voice["format"] != 1 or voice["clips"] != 1 or len(prompt) != 133
            or hashlib.sha256(json.dumps(prompt).encode()).hexdigest() != PROMPT_SHA
            or len(ge) != 1024 or not all(type(x) in (int, float) and math.isfinite(x) for x in ge)):
        raise ValueError("candidate voice semantics changed")
    report = {}
    for name, old in approved.items():
        item = native_kit.File.read(out / name)
        report[name] = {"sha256": item.sha, "size": item.size,
                        "matches_legacy": (item.sha, item.size) == old}
    # Don't permit unrelated graph/dictionary/config drift.
    if any(not item["matches_legacy"] for name, item in report.items() if name != "voice.json"):
        raise ValueError("non-voice output differs from legacy")
    receipt = {
        "candidate": CANDIDATE_ID, "approved_base": BASE,
        "classification": "EXPERIMENTAL_ONLY_NOT_APPROVED_NOT_FOR_UPDATER",
        "cpu": next(line.split(":", 1)[1].strip() for line in
                    Path("/proc/cpuinfo").read_text().splitlines() if line.startswith("model name")),
        "python": platform.python_version(), "packages": pinned,
        "energy_sha256": ENERGY_SHA, "magnitude_sha256": MAGNITUDE_SHA,
        "voice_ge_sha256": hashlib.sha256(json.dumps(ge).encode()).hexdigest(),
        "files": report,
    }
    (run / "EXPERIMENTAL-RECEIPT.json").write_text(json.dumps(receipt, indent=2) + "\n",
                                                   encoding="utf-8")
    print(f"EXPERIMENTAL ONLY; NOT FOR RELEASE OR UPDATER: {run}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

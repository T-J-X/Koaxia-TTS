"""Explicit Beta 0.1.1 native trial configuration; not release approval."""
import hashlib
import sys
from public_voice_sqrt_candidate import CANDIDATE_ID, sqrt_f32_le

VERSION = "v0.100.1"
LEGACY = "sovits-v2pro"
QUALIFIED = "sovits-v2pro-beta-0.1.1-qualification"
ENERGY_SHA = "0fffde8370aba68909766b50af4a467ff94af86039e8e22c46f61396cf8e6e88"
MAGNITUDE_SHA = "1110c05b86025104ff990679086975f524bd65b1d90ca1f00442957593b5bea8"
NEW_VOICE = ("82ec26e0e75c7d7e48f532c8572cee5f9b861deacb81d4915103c2eaadc05d5a", 21840)


def inventory(pins, qualification_version=None):
    approved = pins(LEGACY)
    if qualification_version is None:
        return approved
    if qualification_version != VERSION:
        raise ValueError("Qualification belongs only to Beta 0.1.1")
    candidate = pins(QUALIFIED)
    if (len(approved) != 20 or candidate.keys() != approved.keys()
            or candidate["voice.json"] != NEW_VOICE or candidate["voice.json"] == approved["voice.json"]
            or any(candidate[k] != v for k, v in approved.items() if k != "voice.json")):
        raise ValueError("Qualification inventory differs from reviewed two-host receipt")
    return candidate


def require_version(requested, qualification_version):
    if requested == VERSION and qualification_version is None:
        raise ValueError("Beta 0.1.1 requires the qualification inventory")
    if qualification_version is not None and (qualification_version != VERSION or requested != VERSION):
        raise ValueError("Qualification requires explicit internal v0.100.1")


def require_environment():
    import os
    import platform
    from importlib.metadata import version
    if platform.system() != "Linux" or platform.machine() != "x86_64" or platform.python_version() != "3.12.16":
        raise ValueError("Qualification requires the reviewed Linux x86_64 / Python 3.12.16 exporter")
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
            raise ValueError(f"wrong qualification package: {package}")
    os.environ.update(CUDA_VISIBLE_DEVICES="", HF_HUB_OFFLINE="1", TRANSFORMERS_OFFLINE="1")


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

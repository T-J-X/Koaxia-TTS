"""Build a private replay fixture from the pinned public format 3 export and its upstream inputs.

Run with python -I in the matching CPU export environment. No network or kit writes.
"""
from __future__ import annotations

import argparse
from contextlib import redirect_stdout
import hashlib
import json
import os
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from assets import REPO, scratch

LEGACY = "a1f9710e8c20ca2ea4401cd35dff37a24df20c7a48886b61e2ae7d949c568e60"
REFERENCE = "0ef226346dac1e5548d22ca1251bd190cfb4c621eed9ac982d363955b12465ee"
HUBERT = Path("GPT_SoVITS/pretrained_models/chinese-hubert-base")


def sha(path):
    if path.is_symlink() or not path.is_file():
        raise ValueError("Expected a regular input")
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def destination(path, *inputs):
    """Reject overlap before creating any output, including temporary staging."""
    out = scratch(path)
    if out.exists() or any(out.is_relative_to(root.resolve()) for root in inputs):
        raise ValueError("Use a fresh scratch folder outside the inputs")
    return out


def public(folder):
    tools = REPO / "tools"
    for stem, digest in (("sovits-v2pro", LEGACY), ("native-reference", REFERENCE)):
        if sha(tools / "kit-inputs" / (stem + ".sha256")) != digest:
            raise ValueError("This CPU replay requires the reviewed legacy manifests")
    sys.path.insert(0, str(tools))
    import native_kit
    if len(native_kit.public_voice(folder)) != 20:
        raise ValueError("Expected the complete public format 3 inventory")
    return native_kit


def check_upstream(kit, source):
    from fetch_sovits_weights import FILES, PLUS_CHECKPOINT
    files = [Path(name) for _, name, _, _ in FILES if name != PLUS_CHECKPOINT]
    kit.exact(source / HUBERT, [p.name for p in files if p.parent == HUBERT])
    kit.check_public_source(source)


def match(folder, voice, ref, ids):
    """Check arrays actually used by the two decoders. Caller verifies file digests first."""
    import numpy as np
    import export_sovits_onnx as exporter

    transcript = exporter.KIT_WORDS.read_text(encoding="utf-8").strip()
    expected, _ = exporter.spoken((folder / "symbols.txt").read_text(encoding="utf-8").splitlines())
    if (voice["clips"] != 1 or voice["transcript"] != transcript or len(expected) != 40
            or ids != expected or any(type(i) is not int for i in ids)):
        raise ValueError("Expected the exact public reference and transcript phones")
    arrays = {}
    for name, shape, dtype in (("prompt", (133,), "<i8"), ("ge", (1, 1024, 1), "<f4"),
                               ("ssl", (1, 768, 267), "<f4"), ("refer", (1, 1025, 237), "<f4"),
                               ("sv_emb", (1, 20480), "<f4")):
        value = ref[name]
        if value.dtype != dtype or value.shape != shape or not np.isfinite(value).all():
            raise ValueError(f"Unexpected public fixture tensor {name}")
        arrays[name] = hashlib.sha256(value.tobytes()).hexdigest()
    ge = np.asarray(voice["ge"], dtype="<f4").reshape(1, 1024, 1)
    if ref["ge"].tobytes() != ge.tobytes() or ref["prompt"].tolist() != voice["prompt"]:
        raise ValueError("The fixture and the approved public voice differ")
    return arrays


def prepare(source, folder, out):
    kit = public(folder)
    check_upstream(kit, source)
    if "numpy" in sys.modules or "torch" in sys.modules:
        raise ValueError("Use a fresh CPU export interpreter")
    os.environ.update(OMP_NUM_THREADS="1", MKL_NUM_THREADS="1", OPENBLAS_NUM_THREADS="1",
                      MKL_CBWR="COMPATIBLE", ATEN_CPU_CAPABILITY="default", TOKENIZERS_PARALLELISM="false",
                      HF_HUB_OFFLINE="1", HF_HUB_DISABLE_TELEMETRY="1")
    import torch
    torch.backends.mkldnn.enabled = False
    if torch.get_num_threads() != 1 or torch.backends.cpu.get_cpu_capability() != "NO AVX":
        raise ValueError("Expected the single-threaded baseline CPU kernels")
    import numpy as np
    import export_sovits_onnx as exporter

    weights = source / "GPT_SoVITS/pretrained_models"
    torch.set_grad_enabled(False)
    nets = exporter.Networks.load(weights, weights / "s1v3.ckpt", weights / "v2Pro/s2Gv2Pro.pth")
    data = nets.sovits.data
    clip = exporter.read_clip(exporter.KIT_CLIP, data["sampling_rate"], data["filter_length"], data["hop_length"])
    words = exporter.KIT_WORDS.read_text(encoding="utf-8").strip()
    raw = (folder / "voice.json").read_bytes()
    if json.dumps(exporter.encode_voice(nets, [clip], words)).encode("utf-8") != raw:
        raise ValueError("Public conditioning did not reproduce. Stop without changing the approved digest.")
    voice = json.loads(raw)
    ids, _ = exporter.spoken((folder / "symbols.txt").read_text(encoding="utf-8").splitlines())
    ref = dict(ge=np.asarray(voice["ge"], dtype="<f4").reshape(1, 1024, 1),
               prompt=np.asarray(voice["prompt"], dtype="<i8"), ssl=nets.hubert(clip["heard"]).numpy(),
               refer=clip["refer"].numpy(), sv_emb=nets.speaker(clip["fbank"]).numpy())
    arrays = match(folder, voice, ref, ids)
    out.mkdir(mode=0o700, parents=True, exist_ok=False)
    np.savez(out / "ref.npz", **ref)
    (out / "lines.json").write_text(json.dumps(dict(prompt=voice["prompt"], ref_ids=ids)), encoding="utf-8")
    # compare.py reads this graph separately. Never add it to the 20-file export.
    with redirect_stdout(sys.stderr):
        exporter.export(nets, "sv", clip, out)
    check_upstream(public(folder), source)
    print(json.dumps(dict(legacy_manifest=LEGACY, reference_manifest=REFERENCE, arrays=arrays,
                          fixture_sha256=sha(out / "ref.npz"), speaker_sha256=sha(out / "sv.onnx"),
                          voice_sha256=sha(folder / "voice.json"), torch=torch.__version__), sort_keys=True))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("source", "onnx", "out"):
        parser.add_argument("--" + name, type=Path, required=True)
    args = parser.parse_args()
    if not sys.flags.isolated:
        parser.error("Run with python -I")
    prepare(args.source, args.onnx, destination(args.out, args.source, args.onnx))

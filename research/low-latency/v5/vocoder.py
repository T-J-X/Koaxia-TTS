"""Build offline CPU oracles for the Rust V5 waveform experiment. No player code."""
from __future__ import annotations

import hashlib
import json

import numpy as np
import torch
from torch import nn
from torch.nn import functional as F

from format3 import sha

WINDOW = 128
BANDS = 100
HOP = 480


class Masked(nn.Module):
    """Preserve each real edge even when a short final window has unused slots."""

    def __init__(self, generator):
        super().__init__()
        self.generator = generator

    def forward(self, mel, real):
        net = self.generator
        x = net.conv_pre(mel * real) * real
        for i, up in enumerate(net.ups):
            real = real.repeat_interleave(up.stride[0], dim=2)
            x = up(F.leaky_relu(x, 0.1)) * real
            start = i * net.num_kernels
            # The upstream residual blocks already mask both dilated and plain convolutions.
            blocks = net.resblocks[start:start + net.num_kernels]
            x = sum(block(x, real) for block in blocks) / net.num_kernels
        return torch.tanh(net.conv_post(F.leaky_relu(x))) * real


@torch.no_grad()
def export(decoder, part, seed, expected, out):
    """Recapture one complete public mel after timing. Verify the measured waveform first."""
    import onnx
    from export_sovits_onnx import rebuilds, sound_context

    net = decoder.vocoder
    captured = []
    hook = net.register_forward_pre_hook(lambda _, args: captured.append(args[0].clone()))
    try:
        with torch.inference_mode():
            audio, = decoder.decode(part["tokens"], part["ids"], seed)
    finally:
        hook.remove()
    mel, = captured
    frames = mel.shape[-1]
    if (not 233 <= frames <= 4096 or mel.shape != (1, BANDS, frames) or not torch.isfinite(mel).all()
            or audio.shape != (frames * HOP,) or not np.isfinite(audio).all()):
        raise ValueError("Expected a bounded V5 take spanning at least three windows (233 frames)")
    # The saved float fingerprint includes the 300 ms fragment pause.
    raw = np.pad(audio, (0, decoder.rate * 3 // 10)).astype("<f4")
    if hashlib.sha256(raw.tobytes()).hexdigest() != expected:
        raise ValueError("The captured mel failed to reproduce the measured public take")
    halo = sound_context(dict(upsample_rates=[10, 6, 2, 2, 2], upsample_kernel_sizes=[20, 12, 4, 4, 4],
                              resblock_kernel_sizes=[3, 7, 11], resblock_dilation_sizes=[[1, 3, 5]] * 3))
    if halo != 12:
        raise ValueError("Unexpected V5 generator context")
    out.mkdir(mode=0o700, exist_ok=False)
    mel.numpy().astype("<f4").tofile(out / "mel.f32")
    audio.astype("<f4").tofile(out / "audio.f32")
    dummy = torch.zeros(1, BANDS, WINDOW)
    for name, model, inputs, axes in (
        ("whole", net, (dummy,), {"mel": {2: "frames"}, "audio": {2: "samples"}}),
        ("window", Masked(net).eval(), (dummy, torch.ones(1, 1, WINDOW)), None),
    ):
        path = out / (name + ".onnx")
        torch.onnx.export(model, inputs, str(path), dynamo=False, opset_version=17,
                          input_names=["mel", "real"][:len(inputs)], output_names=["audio"], dynamic_axes=axes)
        onnx.checker.check_model(str(path))
        if name == "window":
            graph = onnx.load(path)
            shapes = {v.name: [d.dim_value for d in v.type.tensor_type.shape.dim]
                      for v in (*graph.graph.input, *graph.graph.output)}
            if shapes != {"mel": [1, BANDS, WINDOW], "real": [1, 1, WINDOW], "audio": [1, 1, HOP * WINDOW]}:
                raise ValueError("Unexpected fixed waveform graph dimensions")
            reasons = rebuilds(graph, {})
            if reasons:
                raise ValueError(f"Waveform graph needs a changing program: {reasons[0]}")
    records = {name: sha(out / name) for name in ("mel.f32", "audio.f32", "whole.onnx", "window.onnx")}
    doc = dict(frames=frames, window=WINDOW, halo=halo, files=records)
    receipt = out / "receipt.json"
    receipt.write_text(json.dumps(doc, sort_keys=True) + "\n", encoding="ascii")
    return sha(receipt)

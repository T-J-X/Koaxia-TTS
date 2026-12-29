"""Decoder ablations for CPU measurements. No upstream app, worker or installer required."""

from __future__ import annotations

from time import perf_counter

import numpy as np
import soundfile as sf
import torch
from torch import nn

from assets import REPO

FIRST_TOKENS = 24
CORE, FUTURE, HISTORY, FADE = 64, 12, 32, 4  # 10 ms frames
HOP = 480
INT8_VARIANTS = ("int8", "short-int8")
FIRST_REFERENCE = {"prefix": None, "short": 128, "short-int8": 128}


class StepIndex(nn.Module):
    """The only legal inputs are j / steps in the pinned V5 Euler solver, batch one."""

    def __init__(self, steps):
        super().__init__()
        self.steps = steps

    def forward(self, time):
        index = time * self.steps
        if index.shape != (1,) or not (index == index.round() and 0 <= index < self.steps):
            raise ValueError("Unexpected V5 timestep")
        return index.long()


def projection_names(estimator):
    return [f"transformer_blocks.{i}.attn_norm" for i in range(estimator.depth)] + ["norm_out"]


def omit_full_masks(estimator):
    """Skip mask expansion in every attention call only when all positions are valid."""
    prepare = estimator.prepare_static_cache

    def checked(*args):
        cache = prepare(*args)
        mask = cache["mask"]
        if mask.dtype == torch.bool and mask.numel() and mask.all():
            cache["mask"] = None
        return cache

    estimator.prepare_static_cache = checked


def quantize_blocks(estimator):
    """Only attention and feed-forward matrices. Keep reference, output and time tables in FP32."""
    from torch.ao.nn.quantized.dynamic import Linear
    from torch.ao.quantization import quantize_dynamic

    blocks = estimator.transformer_blocks
    count = sum(isinstance(m, nn.Linear) for m in blocks.modules())
    quantize_dynamic(blocks, {nn.Linear}, dtype=torch.qint8, inplace=True)
    if not count or sum(isinstance(m, Linear) for m in blocks.modules()) != count:
        raise ValueError("Unexpected V5 int8 conversion")
    return {"quantized_layers": count, "quantized_engine": torch.backends.quantized.engine}


@torch.no_grad()
def tabulate(estimator, weights, steps):
    """Replace constant-in-a-step FiLM projections before loading the other parameters.

    Each original projection is applied separately to exactly the input it receives in the
    solver. Batching the four evaluations would select a different matrix multiplication.
    """
    if estimator.d_embed is not None or steps not in (4, 32):
        raise ValueError("Only the two V5 schedules have tables")

    def load(name):
        prefix = f"cfm.estimator.{name}."
        module = estimator.get_submodule(name)
        module.load_state_dict({key: weights.pop(prefix + key) for key in module.state_dict()})
        return prefix

    load("time_embed")
    times = [estimator.time_embed(torch.tensor([j / steps])) for j in range(steps)]
    estimator.time_embed = StepIndex(steps)
    for name in projection_names(estimator):
        norm = estimator.get_submodule(name)
        prefix = load(name + ".linear")
        table = torch.cat([norm.linear(norm.silu(t)) for t in times])
        norm.silu = nn.Identity()
        norm.linear = nn.Embedding.from_pretrained(table)
        weights[prefix + "weight"] = table


class Pro:
    rate = 32000

    def __init__(self, onnx, ref, threads, *, version, speed):
        import onnxruntime as ort

        settings = ort.SessionOptions()
        settings.intra_op_num_threads = threads

        def session(name):
            return ort.InferenceSession(str(onnx / name), settings, providers=["CPUExecutionProvider"])

        self.speed = speed
        self.split = version == 3
        if self.split:
            # Reuse the exporter oracle for the exact, unpadded sentence grid.
            # Import once before the decoder clock starts.
            import export_sovits_onnx
            self.decoded = export_sovits_onnx.decoded
            self.latent = session("vits_latent.onnx")
            self.sound = session("vits_sound.onnx")
        elif version == 2 and speed == 0.95:
            self.session = session("vits.onnx")
        else:
            raise ValueError("Unsupported public decoder format")
        self.ge = ref["ge"]
        self.info = {"runtime": ort.__version__}

    def decode(self, tokens, phones, seed):
        frames = int(2 * len(tokens) / self.speed) + 1
        noise = torch.randn(1, 192, frames, generator=torch.Generator().manual_seed(seed))
        line = {
            "codes": np.array([tokens], np.int64), "phones": np.array([phones], np.int64),
            "ge": self.ge, "noise": noise.numpy(), "noise_scale": np.array(0.5, np.float32),
        }
        if self.split:
            audio = self.decoded(self.latent, self.sound, line, self.speed, False)
        else:
            audio, = self.session.run(None, line)
        if audio.shape != (1, 1, frames * 640):
            raise ValueError("Invalid v2 Pro waveform")
        peak = float(np.abs(audio).max())
        if self.split and not peak <= 1.0:
            raise ValueError("The public split sound graph returned an invalid sample")
        # Only the legacy single-graph Rust decoder normalizes a peak above one.
        yield audio[0, 0] if self.split else audio[0, 0] / max(1.0, peak)


class V5:
    rate = 48000

    def __init__(self, directory, variant, ref, transcript_ids, *, speed):
        # PyTorch 2.16 moved the decorator still used by the pinned upstream modules.
        if not hasattr(torch.jit, "script"):
            from torch.jit._script import script

            torch.jit.script = script
        from module.models import SynthesizerTrnV3, Generator
        from module.models_v5 import synthesize_v5_mel

        self.speed = speed
        self.whole = synthesize_v5_mel
        self.variant = variant
        version = "v5dev" if variant.startswith("dev") else "v5turbo"
        self.steps = 32 if version == "v5dev" else 4
        checkpoint = torch.load(directory / f"s2G{version}.pth", map_location="cpu", weights_only=True, mmap=True)
        cfg, weights = checkpoint["config"], checkpoint["weight"]
        data = cfg["data"]
        self.model = SynthesizerTrnV3(
            data["filter_length"] // 2 + 1, cfg["train"]["segment_size"] // data["hop_length"],
            n_speakers=data["n_speakers"], version=version, **cfg["model"],
        ).eval()
        # Keep the exact static cache and disable approximate reuse even if a shell sets overrides.
        self.model.cfm.use_static_cache = True
        self.model.cfm.set_dbcache(dbcache_fn=0)
        if variant not in ("turbo", "dev"):
            tabulate(self.model.cfm.estimator, weights, self.steps)
        self.model.load_state_dict(weights, strict=True)
        del weights, checkpoint
        self.info = {"runtime": torch.__version__, "steps": self.steps,
                     "decoder_parameters": sum(p.numel() for p in self.model.parameters())}
        if variant == "compact" or variant in INT8_VARIANTS:
            omit_full_masks(self.model.cfm.estimator)
        if variant in INT8_VARIANTS:
            self.info.update(quantize_blocks(self.model.cfm.estimator))

        # GPT_SoVITS/TTS_infer_pack/TTS.py, init_vocoder and using_vocoder_synthesis.
        self.vocoder = Generator(100, "1", [3, 7, 11], [[1, 3, 5]] * 3, [10, 6, 2, 2, 2],
                                 512, [20, 12, 4, 4, 4], is_bias=True)
        self.vocoder.remove_weight_norm()
        self.vocoder.load_state_dict(torch.load(directory / "vocoder.pth", map_location="cpu", weights_only=True))
        self.vocoder.eval()
        self.info["vocoder_parameters"] = sum(p.numel() for p in self.vocoder.parameters())
        start = perf_counter()
        self.prepare_reference(ref, transcript_ids)
        self.info["reference_s"] = perf_counter() - start

    def prepare_reference(self, ref, transcript_ids):
        import torchaudio
        from module.mel_processing import mel_spectrogram_torch

        prompt = self.model.extract_latent(torch.from_numpy(ref["ssl"]))
        if prompt.flatten().tolist() != ref["prompt"].tolist():
            raise ValueError("V5 and v2 Pro reference tokens differ")
        self.spec = torch.from_numpy(ref["refer"])
        features, self.ge = self.model.decode_encp(prompt, torch.tensor([transcript_ids]), self.spec)
        audio, rate = sf.read(REPO / "refs/kafka_ref_short.wav", dtype="float32")
        wav = torchaudio.transforms.Resample(rate, 32000)(torch.from_numpy(audio).unsqueeze(0))
        mel = mel_spectrogram_torch(wav, 1280, 100, 32000, 320, 1280, 0, None)
        frames = min(mel.size(-1), features.size(-1))
        self.mel = (mel[..., :frames][..., -500:] + 12) / 7 - 1
        self.features = features[..., :frames][..., -500:]
        self.info.update(reference_tokens=prompt.numel(), reference_frames=self.mel.size(-1))

    def decode(self, tokens, phones, seed):
        torch.manual_seed(seed)
        ids = torch.tensor([phones])

        def encode(prefix):
            return self.model.decode_encp(prefix, ids, self.spec, self.ge, self.speed)[0]

        if self.variant in FIRST_REFERENCE and len(tokens) > FIRST_TOKENS:
            first = torch.tensor([[tokens[:FIRST_TOKENS]]])
            yield from self.prefix(first, lambda: torch.tensor([[tokens[FIRST_TOKENS:]]]), encode)
        else:
            mel = self.whole(self.model, self.features, encode(torch.tensor([[tokens]])), self.mel)
            yield self.vocode(mel).numpy()

    def vocode(self, mel):
        return self.vocoder((mel + 1) / 2 * 14 - 12)[0, 0]

    def prefix(self, codes, receive_rest, encode):
        """Yield PCM before asking for the remaining tokens. Restore full context for the suffix."""
        if codes.size(-1) != FIRST_TOKENS:
            raise ValueError("Expected 24 initial semantic tokens")
        head = encode(codes)
        if head.size(-1) < CORE + FUTURE + 24:
            raise ValueError("The first prefix has too little future context")
        cap = FIRST_REFERENCE[self.variant] or self.mel.size(-1)
        first = self.whole(self.model, self.features[..., -cap:], head[..., :CORE + FUTURE], self.mel[..., -cap:])
        audio = self.vocode(first)[:CORE * HOP]
        fade = FADE * HOP
        yield audio[:-fade].numpy()

        # One transition between prefix and remainder. The official synthesis helper handles
        # larger suffixes in its normal windows. The last 32 frames prime the next flow pass.
        rest = encode(torch.cat((codes, receive_rest()), dim=-1))[..., CORE:]
        refs = torch.cat((self.features[..., :-HISTORY], head[..., CORE - HISTORY:CORE]), dim=-1)
        prompt = torch.cat((self.mel[..., :-HISTORY], first[..., CORE - HISTORY:CORE]), dim=-1)
        tail = self.whole(self.model, refs, rest, prompt)
        left = 24
        joined = self.vocode(torch.cat((first[..., CORE - left:CORE], tail), dim=-1))
        offset = left * HOP
        alpha = torch.linspace(0, 1, fade)
        overlap = (1 - alpha) * audio[-fade:] + alpha * joined[offset - fade:offset]
        yield torch.cat((overlap, joined[offset:])).numpy()

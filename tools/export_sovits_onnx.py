"""Export GPT-SoVITS v2 Pro or v2 Pro Plus to ONNX for the Rust engine (`app/sovits`), with the English front end's data and a voice.

    python -I tools/export_sovits_onnx.py --gpt-sovits <GPT-SoVITS folder> --out <onnx folder> \\
        [--gpt <GPT .ckpt>] [--sovits <SoVITS .pth>] [--ref-wav <clip> --ref-text <transcript>] [--aux-wav <clip>]... \\
        [--timbre extra|all] \\
        [--two-graphs [--fp16]] [--int8] [--voice-graphs] [--verify] [--fixtures <folder>] [--reference <folder>]

`--gpt-sovits` is a GPT-SoVITS install or checkout. Its data files are read (the symbol table, the English
dictionaries, and by default the pretrained weights in GPT_SoVITS/pretrained_models); none of its code is imported or
run: the networks are this repository's own (`tools/sovits_arch.py`), and weights load with `weights_only=True`.
`--gpt` and `--sovits` take your own trained weights (GPT_weights_v2Pro/*.ckpt, SoVITS_weights_v2Pro/*.pth), so your
own voice drops in. v2 Pro Plus (the folders end in v2ProPlus) differs only in sizes the checkpoint gives. Any other
version is refused: every tensor the networks need must be there, and none may be left over. `--out` may not be inside a
checkout of this repository, which is public: a trained voice is private.

What a line needs (float32; the names are the Rust engine's contract):

- t2s.onnx: phones (1, N) int64, tokens (1, M) int64, start (1) int64, k<i> and v<i> (1, heads, S, head) for each layer
  -> logits (1, 1025), k<i>_out, v<i>_out (S + N + M long). The first call takes the clip's and the line's phonemes and
  the clip's tokens with empty caches; each later call takes the last token.
- vits_latent.onnx: codes (1, T) int64, phones (1, N) int64, ge (1, gin, 1), noise (1, 192, L), noise_scale (),
  codes_real (1, 1, T), phones_real (1, 1, N), frames_real (1, 1, L), left (L) int64, right (L) int64, part (1, 1, L) ->
  latent (1, 192, L): the line's frames, 20 ms each, as the graph below reads them. A line may be shorter than its
  inputs: the three `real` are 1 for what it has and 0 after that, and what is after that changes nothing. Its own frames
  are 2 for a code, or int(2 * codes / speed) + 1 for GPT-SoVITS's speed_factor; left, right and part say which two of the
  2T content frames each frame lies between, and how far along.
- vits_sound.onnx: latent (1, 192, F), ge, frames_real (1, 1, F) -> audio (1, 1, 640 F). A frame's sound comes from it,
  the 11 before and the 11 after it. So a line can go through in windows that overlap by 22 frames, and pieces of a line
  that come one after the other join here without a seam: as latent, before there is any sound.
- voice.json: what the reference clips come to: the semantic tokens of `--ref-wav` and its transcript, and the voice
  embedding (the timbre). With `--aux-wav` clips the embedding is averaged over those alone, as GPT-SoVITS's own window
  does; `--timbre all` averages the main clip in, as its api_v2 does. With it the engine never runs HuBERT or the
  speaker model.
- sovits-onnx.json, symbols.txt, en_dict.txt, en_names.txt, en_homographs.txt, en_g2p.bin, en_unigrams.txt,
  en_bigrams.txt (see `app/sovits/src/text`), LICENSES.txt.

--two-graphs also writes the GPT as two graphs, for graphics cards: DirectML builds its program again whenever a shape
differs from the last call's, or a value it reads as a parameter does, and the cache of t2s.onnx grows with every token.

- t2s_start.onnx: phones (1, N) int64, real (1) int64, tokens (1, M) int64, room (1) int64 -> logits (1, 1025),
  k<i>_out and v<i>_out (1, heads, room, head). Of the phonemes the first `real` count, so they can be padded to a
  length that seldom changes. A cache holds the clip's tokens, then the phonemes, then room for the line's.
- t2s_step.onnx: token (1, 1) int64, at (1) int64, place (1) int64, hidden (1, 1, 1, room) bool, k<i> and v<i> (1,
  heads, room, head) -> logits, k<i>_out, v<i>_out, as long as they came. `at` is the token's place among the clip's
  and the line's, `place` = M + real + the line's tokens before it is where the cache takes it, and `hidden` is true
  for every place after that. With `room` set (512, 1024 or 2048), no shape in the graph is free.

--fp16 also writes t2s_start_fp16.onnx, t2s_step_fp16.onnx, vits_latent_fp16.onnx and vits_sound_fp16.onnx, the same
graphs in half precision: half the size, for graphics cards only. The caches are half precision too; every other input
and output stays float32.

--voice-graphs also writes the four graphs that encode clips, so the engine can take a new clip by itself (some 600 MB
more): hubert.onnx (wav16k (1, T) -> ssl (1, 768, F)), vq_encode.onnx (ssl -> codes (1, F / 2) int64), sv.onnx (fbank
(1, F, 80) -> sv_emb (1, 20480)), ref_ge.onnx (refer (1, 1025, F), sv_emb -> ge).

--int8 also writes t2s_int8.onnx (dynamic int8 weights in the GPT), for processors.

--verify runs every graph written against PyTorch and holds each error to a limit: at every token of the line that
PyTorch says with top_k 1, the logits must be the same but for rounding. It says one line after the kit's clip, whatever clip the voice is made of, so that only the weights differ from one voice to the
next. The two graphs say all six lines. The decoder's graphs are held to GPT-SoVITS's own way twice: with the line's own
lengths, and as a graphics card gets it, padded and its sound in windows. The step graph and the decoder's may have no
free shape once their lengths are given, and nothing that changes from call to call among the parameters DirectML builds
its program with. One over its limit ends the export with exit code 1 and no
sovits-onnx.json, without which the engine does not load the folder.

--fixtures writes what these networks make of the clip and the line, for the Rust engine's parity test
(`app/sovits/tests/parity.rs`). --reference takes a folder of the same layout from `tools/sovits_reference.py --top-k 1`
(GPT-SoVITS's own run) and holds these networks to it, stage by stage.
"""

from __future__ import annotations

import argparse
import ast
import json
import math
import os
import pickle
import shutil
import struct
import sys
import tempfile
import threading
import time
from importlib.util import find_spec
from itertools import zip_longest
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))

import torch  # noqa: E402
from torch import nn  # noqa: E402

import sovits_arch as arch  # noqa: E402

OPSET = 17
STOPS = "，。？！,.?!~:：—…"
VOICE_GRAPHS = ("hubert", "vq_encode", "sv", "ref_ge")
TWO_GRAPHS = ("t2s_start", "t2s_step")
DECODER = ("vits_latent", "vits_sound")
HALF_GRAPHS = tuple(f"{g}_fp16" for g in (*TWO_GRAPHS, *DECODER))
# What earlier versions of this tool wrote: the decoder in one graph.
OLD_GRAPHS = ("vits", "vits_fp16")
CONFIG = "sovits-onnx.json"
# How far the int8 GPT's logits may be from PyTorch's (RMS over RMS). The public weights give 0.03; with one of the 24
# layers zeroed, 0.06 to 0.15.
INT8_DRIFT = 0.05
# The same for the half precision GPT (the public weights give 0.001), and the decoder's audio: its error's RMS over the
# audio's (0.02; single samples are further off, at the attack of a consonant).
FP16_DRIFT, FP16_AUDIO = 0.01, 0.05
ROOT = Path(__file__).resolve().parents[1]
KIT_CLIP, KIT_WORDS = ROOT / "refs" / "kafka_ref_short.wav", ROOT / "refs" / "kafka_ref_short.txt"
# The cache lengths the step graph is for: a clip's tokens, a line's phonemes and up to a minute of speech.
ROOMS = (512, 1024, 2048)
# The most tokens the checks make of a line. Ten seconds: a voice that never ends one greedily is not their business.
LONGEST = 250
# Of a clip for the timbre, as in the Rust engine: the speaker model wants 13 GB for five minutes. In seconds.
LONGEST_CLIP = 60
# The phonemes are padded to a multiple of this in the two graphs' check.
PADDED = 128
# On a graphics card, as in `app/sovits/src/decoder.rs`: the lengths a line's codes and phonemes are padded to, the frames
# of a window of its sound, and how many of them at each inner edge are only there for the ones beside them.
DECODER_ROOMS = ((128, 128), (256, 128), (512, 256))
WINDOW, LEAD = 128, 11
# The lines of `tools/sovits_reference.py` as ARPAbet, the first of them (`LINE_TEXT`) the one most checks say, and the
# kit's clip's transcript: "Before I joined the Stellaron Hunters, the nature of my work."
LINE_TEXT = "Hello there, Trailblazer. Shall we take a little walk?"
LINES = [
    "HH AH0 L OW1 DH EH1 R , T R EY1 L B L EY2 Z ER0 . SH AE1 L W IY1 T EY1 K AH0 L IH1 T AH0 L W AO1 K ?",
    "K IY1 P Y AO1 R V OY1 S D AW1 N . DH AH0 G AA1 R D Z AE1 T DH AH0 G EY1 T AA1 R W AA1 CH IH0 NG AH1 S .",
    "AY1 F AW1 N D TH R IY1 HH AH1 N D R AH0 D AH0 N D T W EH1 L V S IH1 L V ER0 K OY1 N Z IH0 N DH AH0 CH EH1 S T !",
    "M IY1 T M IY1 AE1 T DH AH0 IH1 N IH0 N S T AO1 R M W IH0 N D AE1 F T ER0 DH AH0 R EY1 D , AH0 N D B R IH1 NG DH "
    "AH0 P OW1 SH AH0 N Z .",
    "R IH1 L IY0 ? Y UW1 TH IH1 NG K DH AE1 T W IH1 L W ER1 K ?",
    "IH2 M AE1 JH AH0 N G EH1 T IH0 NG AE0 K S EH1 P T IH0 D L AY1 K EH1 L JH IY1 D IY1 , S EH1 L AH0 B R EY2 T IH0 NG "
    "W IH1 DH T UW1 L IH1 K ER0 CH AO1 K L AH0 T S , AH0 N D S T R OW1 L IH0 NG IH1 N T UW0 W ER1 K IH0 N AH0 D R EH1 S "
    ". AE1 F T ER0 N IH1 R L IY0 G EH1 T IH0 NG HH IH1 T B AY1 AH0 F IH1 K ER0 , AY1 D S EY1 R IH0 T AY1 R IH0 NG IH1 Z "
    "DH AH0 OW1 N L IY0 S EH1 N S AH0 B AH0 L TH IH1 NG L EH1 F T T UW1 D UW1 .",
]
LINE = LINES[0]
TRANSCRIPT = ("B IH0 F AO1 R AY1 JH OY1 N D DH AH0 S T EH1 L ER0 AA1 N HH AH1 N T ER0 Z , DH AH0 N EY1 CH ER0 AH1 V M "
              "AY1 W ER1 K .")


# ---------------------------------------------------------------------------------------------------------------
# The graphs


class T2s(nn.Module):
    """`Gpt` with its caches as separate inputs and outputs."""

    def __init__(self, gpt):
        super().__init__()
        self.gpt = gpt

    def forward(self, phones, tokens, start, *cache):
        n = len(cache) // 2
        logits, keys, values = self.gpt(phones, tokens, start, cache[:n], cache[n:])
        return (logits, *keys, *values)


class T2sStep(nn.Module):
    """`Gpt.step` with its caches as separate inputs and outputs."""

    def __init__(self, gpt):
        super().__init__()
        self.gpt = gpt

    def forward(self, token, at, place, hidden, *cache):
        n = len(cache) // 2
        logits, keys, values = self.gpt.step(token, at, place, hidden, cache[:n], cache[n:])
        return (logits, *keys, *values)


class Call(nn.Module):
    """One method of a network as a graph."""

    def __init__(self, net, method: str):
        super().__init__()
        self.net, self.method = net, method

    def forward(self, *args):
        return getattr(self.net, self.method)(*args)


class Hubert(nn.Module):
    def __init__(self, folder: Path):
        super().__init__()
        from transformers import HubertModel

        model, loading = HubertModel.from_pretrained(str(folder), local_files_only=True, attn_implementation="eager",
                                                     output_loading_info=True)
        # transformers fills what a file lacks with random numbers and only prints a table.
        wrong = sorted(map(str, [*loading["missing_keys"], *loading["mismatched_keys"]]))
        if wrong:
            raise ValueError(f"not whole: {len(wrong)} tensors are missing or of another size ({wrong[0]}, ...)")
        # Stored as float16, which transformers keeps: the CPU wants float32, as GPT-SoVITS runs it with is_half off.
        self.model = model.float().eval().requires_grad_(False)

    def forward(self, wav16k):
        return self.model(wav16k)["last_hidden_state"].transpose(1, 2)


class Networks:
    """A voice's two networks, and the two that only read reference clips."""

    def __init__(self, gpt, sovits, speaker=None, hubert=None):
        self.gpt, self.sovits, self.speaker, self.hubert = gpt, sovits, speaker, hubert
        self.version = "v2ProPlus" if sovits.model["upsample_initial_channel"] > 512 else "v2Pro"

    @classmethod
    def load(cls, weights: Path, gpt: Path, sovits: Path) -> "Networks":
        def read(path, make, what=""):
            try:
                return make(path)
            except (OSError, ValueError, KeyError, RuntimeError, pickle.UnpicklingError) as e:
                raise SystemExit(f"{what}{path}: {e}") from e

        return cls(read(gpt, lambda p: arch.Gpt.from_checkpoint(arch.load_checkpoint(p)), "the GPT's file, "),
                   read(sovits, lambda p: arch.Sovits.from_checkpoint(arch.load_checkpoint(p)), "the SoVITS file, "),
                   read(weights / "sv" / "pretrained_eres2netv2w24s4ep4.ckpt", arch.SpeakerNet.from_file),
                   read(weights / "chinese-hubert-base", Hubert))

    def graph(self, name: str) -> nn.Module:
        return {
            "t2s": lambda: T2s(self.gpt),
            "t2s_start": lambda: Call(self.gpt, "start"),
            "t2s_step": lambda: T2sStep(self.gpt),
            "t2s_start_fp16": lambda: Call(self.gpt.halved(), "start"),
            "t2s_step_fp16": lambda: T2sStep(self.gpt.halved()),
            "vits_latent": lambda: Call(self.sovits, "latent"),
            "vits_sound": lambda: Call(self.sovits, "sound"),
            "vits_latent_fp16": lambda: Call(self.sovits.halved(), "latent"),
            "vits_sound_fp16": lambda: Call(self.sovits.halved(), "sound"),
            "hubert": lambda: self.hubert,
            "vq_encode": lambda: Call(self.sovits, "prompt"),
            "sv": lambda: self.speaker,
            "ref_ge": lambda: Call(self.sovits, "voice"),
        }[name]().eval()


def cache_names(layers: int, suffix: str = "") -> list[str]:
    return [f"{c}{i}{suffix}" for c in "kv" for i in range(layers)]


def export(nets: Networks, name: str, clip: dict, out: Path) -> None:
    """One graph, traced with example inputs whose lengths are all marked free."""
    gpt, m = nets.gpt, nets.sovits.model
    layers = len(gpt.layers)
    phones = torch.arange(1, 38).unsqueeze(0)
    if name == "t2s":
        # Traced with a cache, so that its length is seen to vary; the first call passes one of length 0.
        cache = [torch.zeros(1, gpt.heads, 60, gpt.width // gpt.heads) for _ in range(2 * layers)]
        args = (phones, torch.arange(23).unsqueeze(0), torch.tensor([7]), *cache)
        inputs, outputs = ["phones", "tokens", "start", *cache_names(layers)], ["logits", *cache_names(layers, "_out")]
        free = {"phones": {1: "N"}, "tokens": {1: "M"}, **{c: {2: "S"} for c in cache_names(layers)},
                **{c: {2: "S_out"} for c in cache_names(layers, "_out")}}
    elif name in ("t2s_start", "t2s_start_fp16"):
        args = (phones, torch.tensor([30]), torch.arange(23).unsqueeze(0), torch.tensor([ROOMS[0]]))
        inputs, outputs = ["phones", "real", "tokens", "room"], ["logits", *cache_names(layers, "_out")]
        free = {"phones": {1: "N"}, "tokens": {1: "M"}, **{c: {2: "room"} for c in cache_names(layers, "_out")}}
    elif name in ("t2s_step", "t2s_step_fp16"):
        kind = torch.float16 if name.endswith("_fp16") else torch.float32
        cache = [torch.zeros(1, gpt.heads, ROOMS[0], gpt.width // gpt.heads, dtype=kind) for _ in range(2 * layers)]
        hidden = torch.arange(ROOMS[0]).view(1, 1, 1, -1) > 60
        args = (torch.tensor([[7]]), torch.tensor([23]), torch.tensor([60]), hidden, *cache)
        inputs = ["token", "at", "place", "hidden", *cache_names(layers)]
        outputs = ["logits", *cache_names(layers, "_out")]
        free = {"hidden": {3: "room"}, **{c: {2: "room"} for c in inputs[4:] + outputs[1:]}}
    elif name in ("vits_latent", "vits_latent_fp16"):
        ones = [torch.ones(1, 1, n) for n in (31, phones.shape[1], 65)]
        args = (torch.arange(31).unsqueeze(0), phones, torch.zeros(1, m["gin_channels"], 1),
                torch.zeros(1, m["inter_channels"], 65), torch.tensor(0.5), *ones,
                torch.arange(65).clamp(max=61), torch.arange(1, 66).clamp(max=61), torch.zeros(1, 1, 65))
        inputs = ["codes", "phones", "ge", "noise", "noise_scale", "codes_real", "phones_real", "frames_real", "left", "right",
                  "part"]
        outputs = ["latent"]
        free = {"codes": {1: "T"}, "codes_real": {2: "T"}, "phones": {1: "N"}, "phones_real": {2: "N"}, "left": {0: "L"},
                "right": {0: "L"}, **{n: {2: "L"} for n in ("noise", "frames_real", "part", "latent")}}
    elif name in ("vits_sound", "vits_sound_fp16"):
        args = (torch.zeros(1, m["inter_channels"], 33), torch.zeros(1, m["gin_channels"], 1), torch.ones(1, 1, 33))
        inputs, outputs = ["latent", "ge", "frames_real"], ["audio"]
        free = {"latent": {2: "F"}, "frames_real": {2: "F"}, "audio": {2: "samples"}}
    elif name == "hubert":
        args, inputs, outputs = (clip["heard"],), ["wav16k"], ["ssl"]
        free = {"wav16k": {1: "samples"}, "ssl": {2: "F"}}
    elif name == "vq_encode":
        args, inputs, outputs = (torch.randn(1, 768, 267),), ["ssl"], ["codes"]
        free = {"ssl": {2: "F"}, "codes": {1: "T"}}
    elif name == "sv":
        args, inputs, outputs = (clip["fbank"],), ["fbank"], ["sv_emb"]
        free = {"fbank": {1: "F"}}
    else:
        args, inputs, outputs = (clip["refer"], torch.zeros(1, 20480)), ["refer", "sv_emb"], ["ge"]
        free = {"refer": {2: "F"}}
    t0 = time.time()
    path = out / f"{name}.onnx"
    torch.onnx.export(nets.graph(name), args, str(path), input_names=inputs, output_names=outputs, dynamic_axes=free,
                      opset_version=OPSET, do_constant_folding=True, dynamo=False)
    print(f"{path.name}: {path.stat().st_size / 1e6:.0f} MB in {time.time() - t0:.1f} s", flush=True)


def quantize(out: Path, seven_bits: bool = False) -> None:
    """Eight bits is what the engine speaks with. Its sums can overflow on a processor without VNNI, which seven avoid;
    the public weights stay clear of that (3 % off with and without VNNI) and lose more to the missing bit (5 %)."""
    import onnx
    from onnxruntime.quantization import QuantType, quantize_dynamic

    def infer_shapes_path(model: str, to: str) -> None:
        onnx.save(infer_shapes(onnx.load(model)), to)

    dst, infer_shapes, theirs = out / "t2s_int8.onnx", onnx.shape_inference.infer_shapes, onnx.shape_inference.infer_shapes_path
    # onnx's own function writes its file, on Windows, through an interface that knows no other letters than the ones of
    # the PC's language. Neither the voice's folder nor the temporary one may depend on that.
    onnx.shape_inference.infer_shapes_path = infer_shapes_path
    try:
        quantize_dynamic(str(out / "t2s.onnx"), str(dst), weight_type=QuantType.QInt8, op_types_to_quantize=["MatMul"],
                         reduce_range=seven_bits)
    finally:
        onnx.shape_inference.infer_shapes_path = theirs
    print(f"{dst.name}: {dst.stat().st_size / 1e6:.0f} MB")


# ---------------------------------------------------------------------------------------------------------------
# Reference clips


def record_stage(diagnostic, stage: str, value) -> None:
    # Only the explicitly opted-in, pinned public build supplies a callback.
    if diagnostic is not None:
        if torch.is_tensor(value):
            value = value.detach().cpu().numpy()
        array = np.ascontiguousarray(value)
        diagnostic(stage, tuple(array.shape), array.dtype.str, array.tobytes(order="C"))


def reference_magnitude(spec, diagnostic=None):
    """Keep the original float32 operation sequence; optionally compare sqrt kernels on the pinned public clip."""
    squared = torch.view_as_real(spec).pow(2)
    summed = squared.sum(-1)
    energy = summed + 1e-8
    refer = torch.sqrt(energy)
    if diagnostic is not None:
        for name, value in (("squared", squared), ("sum", summed), ("energy", energy)):
            record_stage(diagnostic, "clip.magnitude." + name, value)
        array = energy.detach().cpu().contiguous().numpy()
        baseline = refer.detach().cpu().contiguous().numpy()
        numpy_sqrt = np.sqrt(array, dtype=np.float32)
        scalar_sqrt = np.fromiter((math.sqrt(float(x)) for x in array.flat),
                                  dtype=np.float32, count=array.size).reshape(array.shape)
        for name, candidate in (("numpy_sqrt", numpy_sqrt), ("scalar_sqrt", scalar_sqrt)):
            different = int(np.count_nonzero(candidate.view(np.uint32) != baseline.view(np.uint32)))
            record_stage(diagnostic, f"clip.magnitude.{name}.different_count={different}", candidate)
    return refer


def read_clip(path: Path, rate: int, n_fft: int, hop: int, *, diagnostic=None, magnitude=None) -> dict:
    """A clip as GPT-SoVITS prepares it: what HuBERT hears (16 kHz, then 0.3 s of the model rate's count of zeros), the
    spectrogram at the model rate, and the Kaldi filterbank the speaker model reads."""
    import resampy
    import soundfile as sf
    import torchaudio

    if (seconds := sf.info(str(path)).duration) > LONGEST_CLIP:
        raise SystemExit(f"a clip is {seconds:.0f} s long: the main one may have 10 s, any other {LONGEST_CLIP} s")
    audio, sr = sf.read(str(path), dtype="float32", always_2d=True)
    mono = torch.from_numpy(audio.mean(axis=1).copy()).unsqueeze(0)
    wav16k = resampy.resample(mono[0].numpy(), sr, 16000, filter="kaiser_best").astype(np.float32) if sr != 16000 \
        else mono[0].numpy()
    full = torchaudio.transforms.Resample(sr, rate)(mono) if sr != rate else mono
    peak = full.abs().max()
    if peak > 1:
        full = full / min(2.0, float(peak))
    pad = (n_fft - hop) // 2
    padded = nn.functional.pad(full.unsqueeze(1), (pad, pad), mode="reflect").squeeze(1)
    spec = torch.stft(padded, n_fft, hop_length=hop, win_length=n_fft, window=torch.hann_window(n_fft), center=False,
                      return_complex=True)
    low = torchaudio.transforms.Resample(rate, 16000)(full) if rate != 16000 else full
    fbank = torchaudio.compliance.kaldi.fbank(low, num_mel_bins=80, sample_frequency=16000, dither=0)
    result = {
        "wav16k": wav16k,
        "heard": torch.from_numpy(np.concatenate([wav16k, np.zeros(int(rate * 0.3), np.float32)])).unsqueeze(0),
        "refer": (reference_magnitude if magnitude is None else magnitude)(spec, diagnostic),
        "fbank": fbank.unsqueeze(0),
    }
    if diagnostic is not None:
        for name, value in (("mono", mono), ("full", full), ("low", low), ("stft", spec), *result.items()):
            record_stage(diagnostic, "clip." + name, value)
    return result


TIMBRES = ("extra", "all")


def timbre_clips(clips: list, timbre: str) -> list:
    """The clips the voice embedding is averaged over, of all with the main one first. "extra": the extra clips alone
    when there are any, as GPT-SoVITS's own window does (its `inp_refs`). "all": the main one too, as its api_v2 does."""
    if timbre not in TIMBRES:
        raise ValueError(f"unknown timbre {timbre!r}")
    return clips[1:] if timbre == "extra" and len(clips) > 1 else clips


def encode_voice(nets: Networks, clips: list[dict], transcript: str, timbre: str = "extra", *, diagnostic=None) -> dict:
    """voice.json: the first clip's tokens and transcript, and the voice embedding averaged over `timbre_clips`. A voice
    of more than one clip says which way it was made; one of a single clip is written as it always was."""
    seconds = len(clips[0]["wav16k"]) / 16000
    if not 3 <= seconds <= 10:
        raise SystemExit(f"the reference clip is {seconds:.2f} s: GPT-SoVITS wants 3 to 10 s")
    features = nets.hubert(clips[0]["heard"])
    prompt = nets.sovits.prompt(features)[0]
    record_stage(diagnostic, "voice.hubert", features)
    record_stage(diagnostic, "voice.prompt", prompt)
    embeddings = []
    for i, c in enumerate(timbre_clips(clips, timbre)):
        speaker = nets.speaker(c["fbank"])
        ge_clip = nets.sovits.voice(c["refer"], speaker)
        record_stage(diagnostic, f"voice.speaker.{i}", speaker)
        record_stage(diagnostic, f"voice.ge_clip.{i}", ge_clip)
        embeddings.append(ge_clip)
    ge = torch.stack(embeddings).mean(0)
    record_stage(diagnostic, "voice.ge", ge)
    voice = {"format": 1, "transcript": transcript, "clips": len(clips), "prompt": prompt.tolist(),
             "ge": ge.flatten().tolist()}
    return {**voice, "timbre": timbre} if len(clips) > 1 else voice


# ---------------------------------------------------------------------------------------------------------------
# The English front end's data


class _PlainUnpickler(pickle.Unpickler):
    """Plain containers and strings only: refuses every global, so no code in the file can run."""

    def find_class(self, module, name):
        raise pickle.UnpicklingError(f"refused {module}.{name}")


def plain_pickle(path: Path):
    with open(path, "rb") as f:
        return _PlainUnpickler(f).load()


def read_symbols(source: str) -> list[str]:
    """GPT-SoVITS's v2 symbol table from the literals of its text/symbols2.py, in the order that file puts them,
    without running it."""
    names = {"pad", "c", "v", "ja_symbols", "arpa", "ko_symbols", "yue_symbols"}
    found = {}
    for node in ast.parse(source).body:
        if isinstance(node, ast.Assign) and isinstance(node.targets[0], ast.Name) and node.targets[0].id in names:
            found[node.targets[0].id] = ast.literal_eval(node.value)
    if set(found) != names:
        raise SystemExit(f"text/symbols2.py is not the symbol table this tool knows (missing {names - set(found)})")
    marks = ["!", "?", "…", ",", ".", "-", "SP", "SP2", "SP3", "UNK"]
    first = sorted({found["pad"], *found["c"], *found["v"], *found["ja_symbols"], *marks, *found["arpa"]})
    return [*first, "[", "]", *sorted(found["ko_symbols"]), *sorted(found["yue_symbols"])]


def package_folder(name: str) -> Path:
    spec = find_spec(name)  # finds the package without importing it
    if spec is None or not spec.submodule_search_locations:
        raise SystemExit(f"the {name} package is needed for its data files: pip install {name}")
    return Path(spec.submodule_search_locations[0])


TEXT_PACKAGES = ("g2p_en", "wordsegment")


def write_text_data(text: Path, symbols: list[str], out: Path) -> None:
    (out / "symbols.txt").write_text("\n".join(symbols) + "\n", encoding="utf-8", newline="\n")

    # english.get_dict: the cached dictionary (or CMUdict and the fast list it is built from), then the hot words.
    if (text / "engdict_cache.pickle").is_file():
        words = plain_pickle(text / "engdict_cache.pickle")
    else:
        words = {}
        for line in (text / "cmudict.rep").read_text(encoding="utf-8", errors="replace").splitlines()[56:]:
            word, phones = line.strip().split("  ", 1)
            words[word.lower()] = [phones.split(" ")]
        for line in (text / "cmudict-fast.rep").read_text(encoding="utf-8", errors="replace").splitlines():
            word, *phones = line.strip().split(" ")
            words.setdefault(word.lower(), [phones])
    for line in (text / "engdict-hot.rep").read_text(encoding="utf-8").splitlines():
        word, *phones = line.strip().split(" ")
        if word:
            words[word.lower()] = [phones]
    names = plain_pickle(text / "namedict_cache.pickle") if (text / "namedict_cache.pickle").is_file() else {}
    for file, table in (("en_dict.txt", words), ("en_names.txt", names)):
        rows = [f"{w}\t{' '.join(table[w][0])}\n" for w in sorted(table)]
        (out / file).write_text("".join(rows), encoding="utf-8", newline="\n")

    g2p = package_folder("g2p_en")
    shutil.copyfile(g2p / "homographs.en", out / "en_homographs.txt")
    arrays = np.load(g2p / "checkpoint20.npz", allow_pickle=False)
    with open(out / "en_g2p.bin", "wb") as f:
        for name in ("enc_emb", "enc_w_ih", "enc_w_hh", "enc_b_ih", "enc_b_hh", "dec_emb", "dec_w_ih", "dec_w_hh",
                     "dec_b_ih", "dec_b_hh", "fc_w", "fc_b"):
            a = np.ascontiguousarray(arrays[name], dtype="<f4")
            f.write(struct.pack("<I", a.size) + a.tobytes())
    ws = package_folder("wordsegment")
    shutil.copyfile(ws / "unigrams.txt", out / "en_unigrams.txt")
    shutil.copyfile(ws / "bigrams.txt", out / "en_bigrams.txt")
    (out / "LICENSES.txt").write_text(LICENSES, encoding="utf-8", newline="\n")


LICENSES = """The files in this folder, and where they come from. This is a list, not the licences: whoever passes the
folder on has to add their full texts and copyright lines.

- t2s.onnx, t2s_start.onnx, t2s_step.onnx, vits_latent.onnx, vits_sound.onnx, their int8 or fp16 variants,
  vq_encode.onnx, ref_ge.onnx and voice.json come from GPT-SoVITS v2 Pro or v2 Pro Plus weights
  (RVC-Boss/GPT-SoVITS and lj1995/GPT-SoVITS on Hugging Face), MIT, or from weights trained with it.
- hubert.onnx (only with --voice-graphs): chinese-hubert-base (TencentGameMate), MIT.
- sv.onnx (only with --voice-graphs): ERes2NetV2 (3D-Speaker), Apache-2.0.
  Changed in all of them: converted to ONNX; the decoder's noise and speed made inputs; the GPT's cache made an input.
- symbols.txt, en_dict.txt, en_names.txt: GPT-SoVITS's symbol table and English dictionaries, MIT, built on CMUdict
  (Carnegie Mellon University, BSD-2-Clause).
- en_homographs.txt, en_g2p.bin: g2p_en (Kyubyong Park and Jongseok Kim), Apache-2.0: homographs, and the network for
  unknown words (checkpoint20, rewritten as raw float32).
- en_unigrams.txt, en_bigrams.txt: wordsegment (Grant Jenks), Apache-2.0; counts from the Google Web Trillion Word
  Corpus via Peter Norvig's "Natural Language Corpus Data".
"""


# ---------------------------------------------------------------------------------------------------------------
# Checks


class Report:
    """Errors against their limits. `failed` names the ones over; not a number is over."""

    def __init__(self, title: str):
        print(title, flush=True)
        self.failed: list[str] = []

    def check(self, what: str, value: float, limit: float) -> None:
        good = value <= limit
        print(f"  {'ok  ' if good else 'FAIL'}  {what}: {value:.2g} (limit {limit:g})", flush=True)
        if not good:
            self.failed.append(what)


def apart(a, b) -> float:
    """The largest absolute difference; infinite when the shapes differ or a value is no number, which `max` would pass
    over."""
    a, b = np.asarray(a, np.float64), np.asarray(b, np.float64)
    most = float(np.abs(a - b).max()) if a.shape == b.shape else math.inf
    return most if math.isfinite(most) else math.inf


def differing(a: list[int], b: list[int]) -> int:
    return sum(x != y for x, y in zip_longest(a, b))


def pick(logits: np.ndarray, tokens: list[int], step: int, eos: int) -> int:
    """GPT-SoVITS's choice with top_k 1: the repetition penalty over every token so far, and no end in the first 11."""
    row = logits[: eos if step < 11 else eos + 1].copy()
    seen = sorted(set(tokens))
    row[seen] = np.where(row[seen] < 0, row[seen] * 1.35, row[seen] / 1.35)
    return int(row.argmax())


def greedy(call, prompt: list[int], phones: list[int], eos: int, longest: int) -> tuple[list[int], np.ndarray]:
    """GPT-SoVITS's decoding loop with top_k 1: the line's tokens, and the first call's logits. A line that never
    ends loses its first token, as GPT-SoVITS counts one fewer than it made."""
    tokens, n = list(prompt), len(prompt)
    first = logits = call(phones, prompt, 0)
    for step in range(1500):
        if step:
            logits = call([], tokens[-1:], len(tokens) - 1)
        token = pick(logits, tokens, step, eos)
        if token == eos:
            return tokens[n:], first
        tokens.append(token)
        if len(tokens) - n > longest:
            break
    return tokens[n + 1:], first


class Kept:
    """A GPT that keeps what it was asked and what it said."""

    def __init__(self, call):
        self.call, self.calls = call, []

    def __call__(self, *asked):
        self.calls.append((asked, self.call(*asked)))
        return self.calls[-1][1]


def led(calls: list, theirs) -> float:
    """Another GPT asked the same: the largest difference in its logits. The tokens are the first one's, so where two are
    as good as equal, a last digit does not send the rest of the line another way."""
    return max(apart(theirs(*asked), said) for asked, said in calls)


def side_by_side(ours, theirs, prompt: list[int], phones: list[int], eos: int, line: list[int]) -> tuple[float, float]:
    """Two GPTs led along the same line: the share of its steps they would pick another token at, and the second's
    logits' RMS distance from the first's, over the first's RMS."""
    tokens, other, apart2, size2 = list(prompt), 0, 0.0, 0.0
    for step, token in enumerate(line):
        said = (phones, prompt, 0) if step == 0 else ([], tokens[-1:], len(tokens) - 1)
        a, b = ours(*said).astype(np.float64), theirs(*said).astype(np.float64)
        other += pick(a, tokens, step, eos) != pick(b, tokens, step, eos)
        apart2, size2 = apart2 + float(((a - b) ** 2).mean()), size2 + float((a ** 2).mean())
        tokens.append(token)
    return other / len(line), math.sqrt(apart2 / size2)


class TorchT2s:
    def __init__(self, gpt):
        self.gpt, self.keys, self.values = gpt, gpt.empty(), gpt.empty()

    def __call__(self, phones, tokens, start):
        logits, self.keys, self.values = self.gpt(torch.tensor([phones], dtype=torch.long),
                                                  torch.tensor([tokens], dtype=torch.long), torch.tensor([start]),
                                                  self.keys, self.values)
        return logits[0].numpy()


class OnnxT2s:
    def __init__(self, session, gpt):
        self.session, self.names = session, cache_names(len(gpt.layers))
        self.cache = [c.numpy() for c in gpt.empty() + gpt.empty()]

    def __call__(self, phones, tokens, start):
        feed = {"phones": np.array([phones], np.int64).reshape(1, -1), "tokens": np.array([tokens], np.int64),
                "start": np.array([start], np.int64), **dict(zip(self.names, self.cache))}
        logits, *self.cache = self.session.run(None, feed)
        return logits[0]


class TwoGraphs:
    """t2s_start.onnx and t2s_step.onnx as one GPT."""

    def __init__(self, start, step, layers: int, room: int):
        self.start, self.step, self.names, self.room = start, step, cache_names(layers), room

    def __call__(self, phones, tokens, start):
        if start == 0:
            padded = phones + [0] * (-len(phones) % PADDED)
            self.place = len(tokens) + len(phones) - 1
            logits, *self.cache = self.start.run(None, {
                "phones": np.array([padded], np.int64), "real": np.array([len(phones)], np.int64),
                "tokens": np.array([tokens], np.int64), "room": np.array([self.room], np.int64)})
            return logits[0]
        self.place += 1
        logits, *self.cache = self.step.run(None, {
            "token": np.array([tokens], np.int64), "at": np.array([start], np.int64),
            "place": np.array([self.place], np.int64),
            "hidden": np.arange(self.room).reshape(1, 1, 1, -1) > self.place, **dict(zip(self.names, self.cache))})
        return logits[0]


# What these operators take after their data decides the program DirectML builds (the first such input of each).
PARAMETERS = {"ConstantOfShape": 0, "Range": 0, "CumSum": 1, "Expand": 1, "OneHot": 1, "Pad": 1, "ReduceSum": 1,
              "Reshape": 1, "Resize": 1, "Slice": 1, "Split": 1, "Squeeze": 1, "Tile": 1, "TopK": 1, "Trilu": 1,
              "Unsqueeze": 1, "Clip": 1, "Upsample": 1, "MaxUnpool": 2, "Col2Im": 1,
              **{f"Reduce{kind}": 1 for kind in ("L1", "L2", "LogSum", "LogSumExp", "Max", "Mean", "Min", "Prod", "SumSquare")}}


def verification_options():
    """Verification holds several sessions open together. No idle graph should spin while the next runs."""
    import onnxruntime as ort

    opts = ort.SessionOptions()
    opts.intra_op_num_threads = 1
    opts.inter_op_num_threads = 1
    opts.add_session_config_entry("session.intra_op.allow_spinning", "0")
    opts.add_session_config_entry("session.inter_op.allow_spinning", "0")
    return opts


def settled(path: Path, lengths: dict[str, int]):
    """The graph at `path` with the lengths its inputs have, and what follows from those alone worked out: a shape made of
    them is then a constant, as it is the same constant at every call with inputs of these lengths."""
    import onnx
    import onnxruntime as ort

    opts = verification_options()
    opts.log_severity_level = 3
    opts.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_BASIC
    for name, length in lengths.items():
        opts.add_free_dimension_override_by_name(name, length)
    with tempfile.TemporaryDirectory() as folder:
        opts.optimized_model_filepath = str(Path(folder) / "settled.onnx")
        ort.InferenceSession(str(path), opts, providers=["CPUExecutionProvider"])
        model = onnx.load(opts.optimized_model_filepath)
    # ONNX Runtime names every set of operators it knows, used or not.
    used = [o for o in model.opset_import if o.domain in {node.domain for node in model.graph.node}]
    del model.opset_import[:]
    model.opset_import.extend(used)
    return model


def rebuilds(model, lengths: dict[str, int]) -> list[str]:
    """Why DirectML would build a graph's program again at its next call, with the lengths its inputs have there (the names
    `export` gives them); empty is good."""
    import onnx

    model = onnx.ModelProto.FromString(model.SerializeToString())
    graph = model.graph
    for value in [*graph.input, *graph.output]:
        for dim in value.type.tensor_type.shape.dim:
            if dim.dim_param in lengths:
                dim.dim_value = lengths[dim.dim_param]
    del graph.value_info[:]
    graph = onnx.shape_inference.infer_shapes(model, strict_mode=True, data_prop=True).graph
    shapes = {v.name: v.type.tensor_type.shape for v in [*graph.input, *graph.output, *graph.value_info]}
    fixed = {name for name, shape in shapes.items() if all(d.HasField("dim_value") for d in shape.dim)}
    found = [f"{o.domain or 'ai.onnx'} {o.version} is not opset 17 to 20 of the standard operators"
             for o in model.opset_import if o.domain not in ("", "ai.onnx") or not 17 <= o.version <= 20]
    found += [f"the input {v.name} has a free shape" for v in graph.input if v.name not in fixed]
    # Every input changes from call to call, and so does all that is made of one, except its shape.
    changing = {v.name for v in graph.input}
    for node in graph.node:
        if any(a.type in (onnx.AttributeProto.GRAPH, onnx.AttributeProto.GRAPHS) for a in node.attribute):
            found.append(f"{node.op_type} {node.name} holds a graph of its own")
        first = PARAMETERS.get(node.op_type)
        if first is not None and (bad := changing.intersection(node.input[first:])):
            found.append(f"{node.op_type} {node.name} takes a changing value, {sorted(bad)[0]}, as a parameter")
        if node.op_type not in ("Shape", "Size") and changing.intersection(node.input):
            changing.update(node.output)
        found += [f"{node.op_type} {node.name} gives {out}, a free shape" for out in node.output
                  if out and out not in fixed]
    return found


def frames_for(tokens: int, speed: float) -> int:
    return 2 * tokens if speed == 1.0 else int(2 * tokens / speed) + 1


def noise_for(tokens: int, speed: float, channels: int, seed: int = 1234) -> torch.Tensor:
    torch.manual_seed(seed)
    return torch.randn(1, channels, frames_for(tokens, speed))


def decoder_room(codes: int, phones: int, speed: float) -> tuple[int, int, int]:
    """Rust's room_for in app/sovits/src/decoder.rs. Larger sentences keep their own lengths."""
    for t, n in DECODER_ROOMS:
        if codes <= t and phones <= n:
            return t, n, frames_for(t, 0.8 if speed >= 0.8 else 0.5)
    return codes, phones, frames_for(codes, speed)


def decoder_shapes(name: str) -> list[dict[str, int]]:
    """Every padded shape in the Rust engine, including the slower speed range."""
    if name.startswith("vits_sound"):
        return [{"F": WINDOW}]
    return [dict(zip(("T", "N", "L"), decoder_room(t, n, speed)))
            for t, n in DECODER_ROOMS for speed in (0.8, 0.5)]


def sound_context(model: dict) -> int:
    """How many neighbouring latent frames can affect one frame's sound in sovits_arch.Generator."""
    # Each residual block applies a dilated convolution then an ordinary one for each dilation.
    # The blocks run in parallel, so the longest path decides how far the layer reaches.
    radius = max((k // 2) * sum(d + 1 for d in ds)
                 for k, ds in zip(model["resblock_kernel_sizes"], model["resblock_dilation_sizes"]))
    # Trace the samples of frame 0 back past conv_post (kernel 7), then through the upsampling layers.
    first, last = -3, math.prod(model["upsample_rates"]) - 1 + 3
    for stride, width in reversed(list(zip(model["upsample_rates"], model["upsample_kernel_sizes"]))):
        # An input at i contributes to [i * stride - pad, i * stride - pad + width - 1].
        pad = (width - stride) // 2
        first = math.ceil((first - radius + pad - width + 1) / stride)
        last = (last + radius + pad) // stride
    return max(-first, last) + 3  # conv_pre also has kernel 7.


def decoded(latent, sound, line: dict, speed: float, on_card: bool) -> np.ndarray:
    """A line through the decoder's two graphs: with its own lengths and in one go, or as a graphics card gets it, padded to
    lengths that come again and its sound in windows. `line`: codes, phones, ge, noise and noise_scale."""
    codes, phones, frames = line["codes"].shape[1], line["phones"].shape[1], line["noise"].shape[2]
    wide = decoder_room(codes, phones, speed) if on_card else (codes, phones, frames)

    def fill(x, room):
        return np.pad(x, [(0, 0)] * (x.ndim - 1) + [(0, room - x.shape[-1])])

    def real(count, room):
        return fill(np.ones((1, 1, count), np.float32), room)

    at = np.clip((np.arange(frames) + 0.5) * (2 * codes / frames) - 0.5, 0, 2 * codes - 1)
    left = np.floor(at).astype(np.int64)
    made = latent.run(None, {
        **line, "codes": fill(line["codes"], wide[0]), "phones": fill(line["phones"], wide[1]), "noise": fill(line["noise"], wide[2]),
        "codes_real": real(codes, wide[0]), "phones_real": real(phones, wide[1]), "frames_real": real(frames, wide[2]),
        "left": fill(left, wide[2]), "right": fill(np.minimum(left + 1, 2 * codes - 1), wide[2]),
        "part": fill((at - left).astype(np.float32).reshape(1, 1, -1), wide[2])})[0][:, :, :frames]
    window, pieces, done = WINDOW if on_card else frames, [], 0
    while done < frames:
        begin = max(0, done - LEAD)
        end = min(frames, begin + window)
        audio = sound.run(None, {"latent": fill(made[:, :, begin:end], window), "ge": line["ge"],
                                 "frames_real": real(end - begin, window)})[0]
        upto, each = frames if end == frames else end - LEAD, audio.shape[2] // window
        pieces.append(audio[:, :, (done - begin) * each:(upto - begin) * each])
        done = upto
    return np.concatenate(pieces, axis=2)


def spoken(symbols: list[str]) -> tuple[list[int], list[int]]:
    """The ids of the clip's transcript and of the line."""
    ids = {s: i for i, s in enumerate(symbols)}
    return [ids[p] for p in TRANSCRIPT.split()], [ids[p] for p in LINE.split()]


def verify(nets: Networks, names: list[str], clip: dict | None, voice: dict, symbols: list[str], out: Path) -> Report:
    """Every graph in `names` and the int8 GPT if it is there, against PyTorch. `voice` holds the tokens of a clip that says
    `TRANSCRIPT`: with those of other words the GPT rambles, and what it says then measures nothing."""
    import onnxruntime as ort

    def session(name):
        return ort.InferenceSession(str(out / f"{name}.onnx"), verification_options(), providers=["CPUExecutionProvider"])

    report = Report(f"{', '.join(names)} against PyTorch, the largest errors:")
    if "hubert" in names:
        ssl, speaker = nets.hubert(clip["heard"]), nets.speaker(clip["fbank"])
        made = session("hubert").run(None, {"wav16k": clip["heard"].numpy()})[0]
        report.check("HuBERT's features", apart(made, ssl), 1e-3)
        codes = session("vq_encode").run(None, {"ssl": ssl.numpy()})[0]
        want = nets.sovits.prompt(ssl)[0].tolist()
        report.check(f"the clip's tokens that differ, of {len(want)}", differing(codes[0].tolist(), want), 0)
        made = session("sv").run(None, {"fbank": clip["fbank"].numpy()})[0]
        report.check("speaker features", apart(made, speaker), 1e-3)
        made = session("ref_ge").run(None, {"refer": clip["refer"].numpy(), "sv_emb": speaker.numpy()})[0]
        report.check("voice embedding", apart(made, nets.sovits.voice(clip["refer"], speaker)), 1e-3)

    transcript, line = spoken(symbols)
    said = (voice["prompt"], transcript + line, nets.gpt.eos, LONGEST)
    kept = Kept(TorchT2s(nets.gpt))
    want, _ = greedy(kept, *said)
    report.check(f"the logits of a line's {len(kept.calls)} calls", led(kept.calls, OnnxT2s(session("t2s"), nets.gpt)), 1e-2)
    for name in (n for n in names if n.startswith("t2s_step")):
        import onnx

        model = onnx.load(str(out / f"{name}.onnx"))
        for room in ROOMS:
            found = rebuilds(model, {"room": room})
            print("".join(f"    {what}\n" for what in found[:5]), end="")
            report.check(f"{name} with {room} places: what DirectML would build again for", len(found), 0)
    if "t2s_step" in names:
        graphs = TwoGraphs(session("t2s_start"), session("t2s_step"), len(nets.gpt.layers), ROOMS[1])
        ids, apart_, made = {s: i for i, s in enumerate(symbols)}, 0.0, 0
        for text in LINES:
            other_line = (voice["prompt"], transcript + [ids[p] for p in text.split()], nets.gpt.eos, LONGEST)
            kept = Kept(TorchT2s(nets.gpt))
            greedy(kept, *other_line)
            apart_, made = max(apart_, led(kept.calls, graphs)), made + len(kept.calls)
        report.check(f"the two graphs' logits in {made} calls for {len(LINES)} lines", apart_, 1e-2)
    if "t2s_step_fp16" in names:
        halves = TwoGraphs(session("t2s_start_fp16"), session("t2s_step_fp16"), len(nets.gpt.layers), ROOMS[1])
        share, drift = side_by_side(TorchT2s(nets.gpt), halves, *said[:3], want)
        report.check("half precision: the share of those tokens it would not pick", share, 0.1)
        report.check("half precision: its logits' distance, as a share of their size", drift, FP16_DRIFT)
    if (out / "t2s_int8.onnx").is_file():
        share, drift = side_by_side(TorchT2s(nets.gpt), OnnxT2s(session("t2s_int8"), nets.gpt), *said[:3], want)
        report.check("int8: the share of those tokens it would not pick", share, 0.2)
        report.check("int8: its logits' distance, as a share of their size", drift, INT8_DRIFT)

    for name in (n for n in names if n.startswith(DECODER)):
        for lengths in decoder_shapes(name):
            found = rebuilds(settled(out / f"{name}.onnx", lengths), lengths)
            print("".join(f"    {what}\n" for what in found[:5]), end="")
            report.check(f"{name} {lengths}: what DirectML would build again for", len(found), 0)
    ge, channels = torch.tensor(voice["ge"]).view(1, -1, 1), nets.sovits.model["inter_channels"]
    full = [session(name) for name in DECODER]
    half = [session(f"{name}_fp16") for name in DECODER if f"{name}_fp16" in names]
    for speed in (1.0, 0.95):
        noise = noise_for(len(want), speed, channels)
        audio = nets.sovits.decode(torch.tensor([want]), torch.tensor([line]), ge, noise, torch.tensor(0.5)).numpy()
        said = {"codes": np.array([want], np.int64), "phones": np.array([line], np.int64), "ge": ge.numpy(),
                "noise": noise.numpy(), "noise_scale": np.array(0.5, np.float32)}
        rms = float(np.sqrt((audio ** 2).mean()))
        for on_card, how in ((False, ""), (True, ", padded and in windows")):
            report.check(f"audio at speed {speed:g}{how}, as a share of its RMS ({rms:.3f})",
                         apart(decoded(*full, said, speed, on_card), audio) / max(rms, 1e-9), 0.01)
            if half:
                made = decoded(*half, said, speed, on_card)
                far = float(np.sqrt(((made - audio) ** 2).mean())) if made.shape == audio.shape else math.inf
                report.check(f"half precision: audio at speed {speed:g}{how}, its error's RMS as a share of the audio's",
                             far / max(rms, 1e-9), FP16_AUDIO)
    report.check("silent lines", float(rms < 1e-3), 0)
    return report


def write_fixtures(nets: Networks, clip: dict, voice: dict, symbols: list[str], folder: Path) -> None:
    """The clip and the line through these networks, laid out as `tools/sovits_reference.py` lays out GPT-SoVITS's run."""
    import soundfile as sf

    there = folder / "lines.json"
    if there.is_file() and "source" not in json.loads(there.read_text(encoding="utf-8")):
        raise SystemExit(f"{folder} holds a run of GPT-SoVITS itself (tools/sovits_reference.py): not written over")
    folder.mkdir(parents=True, exist_ok=True)
    speaker = nets.speaker(clip["fbank"])
    ref = {"wav16k": clip["wav16k"], "ssl": nets.hubert(clip["heard"]).numpy(), "prompt": np.array(voice["prompt"]),
           "refer": clip["refer"].numpy(), "fbank": clip["fbank"].numpy(), "sv_emb": speaker.numpy(),
           "ge": nets.sovits.voice(clip["refer"], speaker).numpy()}
    np.savez(folder / "ref.npz", **ref)
    for name in ("wav16k", "refer", "fbank", "ge"):
        np.ascontiguousarray(ref[name], dtype="<f4").tofile(folder / f"{name}.f32")
    transcript, line = spoken(symbols)
    tokens, _ = greedy(TorchT2s(nets.gpt), voice["prompt"], transcript + line, nets.gpt.eos, 50 * nets.gpt.max_sec)
    noise = noise_for(len(tokens), 1.0, nets.sovits.model["inter_channels"])
    audio = nets.sovits.decode(torch.tensor([tokens]), torch.tensor([line]), torch.from_numpy(ref["ge"]), noise,
                               torch.tensor(0.5))[0, 0].numpy()
    audio = audio / max(1.0, float(np.abs(audio).max()))
    np.ascontiguousarray(audio, dtype="<f4").tofile(folder / "line0.f32")
    sf.write(folder / "line0.wav", audio, nets.sovits.data["sampling_rate"], subtype="PCM_16")
    summary = {"source": "tools/export_sovits_onnx.py --fixtures", "top_k": 1, "seed": 1234, "prompt": voice["prompt"],
               "ref_ids": transcript,
               "lines": [{"text": LINE_TEXT, "symbols": LINE.split(), "ids": line, "semantic": tokens}]}
    (folder / "lines.json").write_text(json.dumps(summary), encoding="utf-8", newline="\n")
    print(f"{folder}: the clip and {len(summary['lines'])} line ({len(tokens)} tokens) for the Rust parity test")


def against_reference(nets: Networks, clip: dict, voice: dict, folder: Path) -> Report:
    """These networks against GPT-SoVITS's own run of the same clip and lines (`tools/sovits_reference.py`)."""
    import soundfile as sf

    summary = json.loads((folder / "lines.json").read_text(encoding="utf-8"))
    if "source" in summary:
        raise SystemExit(f"{folder} was written by {summary['source']}: these networks would be held to themselves")
    if summary["top_k"] != 1:
        raise SystemExit("the reference must be a greedy run (--top-k 1)")
    ref = np.load(folder / "ref.npz", allow_pickle=False)
    report = Report(f"These networks against {folder}, the largest errors:")
    report.check("the clip at 16 kHz", apart(clip["wav16k"], ref["wav16k"]), 1e-3)
    report.check("spectrogram", apart(clip["refer"], ref["refer"]), 1e-2)
    report.check("filterbank", apart(clip["fbank"], ref["fbank"]), 2e-2)
    report.check("HuBERT's features", apart(nets.hubert(clip["heard"]), ref["ssl"]), 1e-2)
    theirs = ref["prompt"].tolist()
    report.check(f"the clip's tokens that differ, of {len(theirs)}", differing(voice["prompt"], theirs), 0)
    speaker = nets.speaker(clip["fbank"])
    report.check("speaker features", apart(speaker, ref["sv_emb"]), 1e-2)
    report.check("voice embedding", apart(nets.sovits.voice(clip["refer"], speaker), ref["ge"]), 1e-2)
    ge = torch.from_numpy(ref["ge"])
    for i, line in enumerate(summary["lines"]):
        theirs = line["semantic"]
        ours, _ = greedy(TorchT2s(nets.gpt), summary["prompt"], summary["ref_ids"] + line["ids"], nets.gpt.eos,
                         50 * nets.gpt.max_sec)
        report.check(f"line {i}: greedy tokens that differ, of {len(theirs)}", differing(ours, theirs), 0)
        noise = noise_for(len(theirs), 1.0, nets.sovits.model["inter_channels"], summary["seed"])
        audio = nets.sovits.decode(torch.tensor([theirs]), torch.tensor([line["ids"]]), ge, noise, torch.tensor(0.5))
        audio = audio[0, 0].numpy()
        wav, _ = sf.read(str(folder / f"line{i}.wav"), dtype="float32")
        rms = float(np.sqrt((wav ** 2).mean()))
        report.check(f"line {i}: audio, as a share of its RMS ({rms:.3f})",
                     apart(audio / max(1.0, float(np.abs(audio).max())), wav) / max(rms, 1e-9), 0.02)
    return report


# ---------------------------------------------------------------------------------------------------------------
# The command


def checkout_around(folder: Path) -> Path | None:
    """The checkout of this repository `folder` is in, if it is in one: this one, another clone or a worktree."""
    folder = folder.resolve()
    return next((f for f in (folder, *folder.parents) if (f / "tools" / "make_kit.sh").is_file()), None)


def engine_config(nets: Networks) -> dict:
    """Fail before writing graphs if the player cannot read this model. See SovitsConfig::load."""
    data, model, gpt = nets.sovits.data, nets.sovits.model, nets.gpt
    if data["win_length"] != data["filter_length"]:
        raise SystemExit("this SoVITS checkpoint's window is not its FFT's length")
    if (data["sampling_rate"] != 32000 or data["hop_length"] != 640
            or not 640 <= data["filter_length"] <= 8192):
        raise SystemExit("v2 Pro and Plus need 32 kHz audio with 640 samples per frame and a supported FFT length")
    if math.prod(model["upsample_rates"]) != data["hop_length"]:
        raise SystemExit("this SoVITS checkpoint's generator does not match its hop length")
    if (context := sound_context(model)) > LEAD:
        raise SystemExit(f"this SoVITS decoder needs {context} frames on each side, the engine provides {LEAD}")
    if not (2 <= gpt.vocab <= 4096 and 1 <= len(gpt.layers) <= 64 and 1 <= gpt.heads <= 64
            and 1 <= gpt.width <= 2048 and gpt.width % gpt.heads == 0 and len(gpt.layers) * gpt.width <= 2 * 24 * 512
            and 1 <= model["inter_channels"] <= 512 and 1 <= model["gin_channels"] <= 4096
            and 1 <= gpt.max_sec <= 3600):
        raise SystemExit("the voice engine does not support these model dimensions")
    return {
        "format": 3, "version": nets.version, "sample_rate": data["sampling_rate"],
        "filter_length": data["filter_length"], "hop_length": data["hop_length"], "win_length": data["win_length"],
        "vocab": gpt.vocab, "layers": len(gpt.layers), "heads": gpt.heads, "hidden": gpt.width,
        "inter_channels": model["inter_channels"], "gin_channels": model["gin_channels"], "max_sec": gpt.max_sec,
        "noise_scale": 0.5,
    }


def main(argv: list[str] | None = None, *, diagnostic=None, magnitude=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--gpt-sovits", type=Path, required=True, help="a GPT-SoVITS install or checkout, for its data")
    ap.add_argument("--weights", type=Path, help="the pretrained folder (default: GPT_SoVITS/pretrained_models in it)")
    ap.add_argument("--gpt", type=Path, help="GPT weights (default: the pretrained s1v3.ckpt)")
    ap.add_argument("--sovits", type=Path, help="SoVITS weights (default: the pretrained v2Pro/s2Gv2Pro.pth)")
    ap.add_argument("--out", type=Path, required=True, help="where the graphs go: outside this repository")
    ap.add_argument("--ref-wav", type=Path, default=KIT_CLIP, help="the reference clip, 3 to 10 s (default: the kit's)")
    ap.add_argument("--ref-text", type=Path, default=KIT_WORDS, help="its exact transcript, a file")
    ap.add_argument("--aux-wav", type=Path, action="append", default=[], help="a clip for the timbre only (repeatable)")
    ap.add_argument("--timbre", choices=TIMBRES, default="extra", help="with --aux-wav: the timbre from those clips alone, "
                    "as GPT-SoVITS's own window does (the default), or from every clip, as its api_v2 does")
    ap.add_argument("--voice-graphs", action="store_true", help="also write the graphs that encode clips")
    ap.add_argument("--two-graphs", action="store_true", help="also write the GPT as two graphs, for graphics cards")
    ap.add_argument("--fp16", action="store_true", help="with --two-graphs: those and the decoder in half precision too")
    ap.add_argument("--int8", action="store_true", help="also write the GPT with int8 weights")
    ap.add_argument("--verify", action="store_true", help="hold every graph to PyTorch; exit code 1 if one is off")
    ap.add_argument("--verify-with", type=Path, metavar="VOICE", help="a voice.json made of the kit's clip, for --verify with "
                    "another clip (default: that clip is read as well)")
    ap.add_argument("--until-closed", action="store_true", help="end when the standard input does: with who started it")
    ap.add_argument("--fixtures", type=Path, help="write the Rust parity test's fixtures there")
    ap.add_argument("--reference", type=Path, help="hold these networks to a run of tools/sovits_reference.py")
    args = ap.parse_args(argv)
    if diagnostic is not None and (args.ref_wav != KIT_CLIP or args.ref_text != KIT_WORDS or args.aux_wav
                                   or args.weights or args.gpt or args.sovits):
        raise SystemExit("The public reference diagnostic accepts no alternate clip or model")
    for folder in filter(None, (args.out, args.fixtures)):
        if checkout := checkout_around(folder):
            raise SystemExit(f"{folder} is inside {checkout}, a checkout of a public repository: a trained voice is "
                             "private, so choose a folder outside it")
    if args.fp16 and not args.two_graphs:
        raise SystemExit("--fp16 needs --two-graphs")
    if args.fixtures and (args.aux_wav or args.ref_wav != KIT_CLIP or args.ref_text != KIT_WORDS):
        raise SystemExit("--fixtures is for the kit's own clip: the Rust parity test knows no other")

    if args.until_closed:
        def wait() -> None:
            while os.read(0, 4096):  # not through sys.stdin: Python cannot end while a thread holds that
                pass
            os._exit(3)

        threading.Thread(target=wait, daemon=True).start()

    torch.set_grad_enabled(False)
    weights = args.weights or args.gpt_sovits / "GPT_SoVITS" / "pretrained_models"
    nets = Networks.load(weights, args.gpt or weights / "s1v3.ckpt", args.sovits or weights / "v2Pro" / "s2Gv2Pro.pth")
    config = engine_config(nets)
    data = nets.sovits.data

    # Everything a wrong path or file could stop, before anything of an earlier export goes.
    text = args.gpt_sovits / "GPT_SoVITS" / "text"
    symbols = read_symbols((text / "symbols2.py").read_text(encoding="utf-8"))
    known = nets.sovits.enc_p.text_embedding.num_embeddings
    if (theirs := nets.gpt.phoneme_vocab) < known:
        raise SystemExit(f"the GPT's file, {args.gpt}: not the weights of v2 Pro but of an older version, probably v1: it "
                         f"knows {theirs} sounds, not {known}")
    if len(symbols) != known:
        raise SystemExit(f"the symbol table has {len(symbols)} entries; the weights were trained on {known}")

    clips = [read_clip(p, data["sampling_rate"], data["filter_length"], data["hop_length"], diagnostic=diagnostic, magnitude=magnitude)
             for p in [args.ref_wav, *args.aux_wav]]
    voice = encode_voice(nets, clips, args.ref_text.read_text(encoding="utf-8").strip(), args.timbre,
                         diagnostic=diagnostic)
    checked = voice
    if args.verify and args.verify_with:
        checked = {**voice, "prompt": json.loads(args.verify_with.read_text(encoding="utf-8"))["prompt"]}
    elif args.verify and args.ref_wav != KIT_CLIP:
        kit = read_clip(KIT_CLIP, data["sampling_rate"], data["filter_length"], data["hop_length"])
        checked = {**voice, "prompt": encode_voice(nets, [kit], "")["prompt"]}
    for package in TEXT_PACKAGES:
        package_folder(package)

    # What an earlier export left would be mixed with this one's (an int8 GPT of other weights, say). The settings
    # file is written last: without it the engine does not load the folder.
    args.out.mkdir(parents=True, exist_ok=True)
    for name in (CONFIG, "voice.json", *(f"{g}.onnx" for g in ("t2s", "t2s_int8", *TWO_GRAPHS, *HALF_GRAPHS, *DECODER, *OLD_GRAPHS,
                                                               *VOICE_GRAPHS))):
        (args.out / name).unlink(missing_ok=True)
    write_text_data(text, symbols, args.out)
    (args.out / "voice.json").write_text(json.dumps(voice), encoding="utf-8", newline="\n")
    print(f"voice.json: {voice['clips']} clip(s), {len(voice['prompt'])} tokens" + {
        "extra": "; the timbre from the extra clips alone", "all": "; the timbre from every clip"}.get(voice.get("timbre"), ""))

    names = ["t2s", *(TWO_GRAPHS if args.two_graphs else ()), *DECODER, *(HALF_GRAPHS if args.fp16 else ()),
             *(VOICE_GRAPHS if args.voice_graphs else ())]
    for name in names:
        export(nets, name, clips[0], args.out)
    if args.int8:
        quantize(args.out)
    if args.fixtures:
        write_fixtures(nets, clips[0], voice, symbols, args.fixtures)
    failed = []
    if args.verify:
        failed += verify(nets, names, clips[0], checked, symbols, args.out).failed
    if args.reference:
        failed += against_reference(nets, clips[0], voice, args.reference).failed
    if failed:
        print(f"FAILED, so no {CONFIG} is written and the engine will not load {args.out}: {'; '.join(failed)}")
        return 1
    (args.out / CONFIG).write_text(json.dumps(config, indent=1) + "\n", encoding="utf-8", newline="\n")
    print(f"{CONFIG}: {nets.version}, ready for the engine")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

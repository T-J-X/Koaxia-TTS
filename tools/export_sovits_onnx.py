"""Export GPT-SoVITS v2 Pro to ONNX for the Rust engine (`app/sovits`), with the English front end's data and a voice.

    python -I tools/export_sovits_onnx.py --gpt-sovits <GPT-SoVITS folder> --out <onnx folder> \\
        [--gpt <GPT .ckpt>] [--sovits <SoVITS .pth>] [--ref-wav <clip> --ref-text <transcript>] [--aux-wav <clip>]... \\
        [--int8] [--voice-graphs] [--verify] [--reference <folder>]

`--gpt-sovits` is a GPT-SoVITS install or checkout. Its data files are read (the symbol table, the English
dictionaries, and by default the pretrained weights in GPT_SoVITS/pretrained_models); none of its code is imported or
run: the networks are this repository's own (`tools/sovits_arch.py`), and weights load with `weights_only=True`.
`--gpt` and `--sovits` take your own trained weights (GPT_weights_v2Pro/*.ckpt, SoVITS_weights_v2Pro/*.pth), so your
own voice drops in. v2 Pro and v2 Pro Plus both work; the checkpoint says which it is.

What a line needs (float32; the names are the Rust engine's contract):

- t2s.onnx: phones (1, N) int64, tokens (1, M) int64, start (1) int64, k<i> and v<i> (1, heads, S, head) for each layer
  -> logits (1, 1025), k<i>_out, v<i>_out (S + N + M long). The first call takes the clip's and the line's phonemes and
  the clip's tokens with empty caches; each later call takes the last token.
- vits.onnx: codes (1, T) int64, phones (1, N) int64, ge (1, gin, 1), noise (1, 192, L), noise_scale () -> audio
  (1, 1, 640 L). L is 2T, or int(2T / speed) + 1 for GPT-SoVITS's speed_factor.
- voice.json: what the reference clips come to: the semantic tokens of `--ref-wav` and its transcript, and the voice
  embedding averaged over that clip and each `--aux-wav`. With it the engine never runs HuBERT or the speaker model.
- sovits-onnx.json, symbols.txt, en_dict.txt, en_names.txt, en_homographs.txt, en_g2p.bin, en_unigrams.txt,
  en_bigrams.txt (see `app/sovits/src/text`), LICENSES.txt.

--voice-graphs also writes the four graphs that encode clips, so the engine can take a new clip by itself (some 600 MB
more): hubert.onnx (wav16k (1, T) -> ssl (1, 768, F)), vq_encode.onnx (ssl -> codes (1, F / 2) int64), sv.onnx (fbank
(1, F, 80) -> sv_emb (1, 20480)), ref_ge.onnx (refer (1, 1025, F), sv_emb -> ge).

--int8 also writes t2s_int8.onnx (dynamic int8 weights in the GPT).

--verify runs every graph written against PyTorch on the clip and one line and prints the largest errors; greedy
tokens must match. --reference takes a folder from `tools/sovits_reference.py --top-k 1` (GPT-SoVITS's own run) and
compares these networks with it, stage by stage.
"""

from __future__ import annotations

import argparse
import ast
import json
import pickle
import shutil
import struct
import sys
import time
from importlib.util import find_spec
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))

import torch  # noqa: E402
from torch import nn  # noqa: E402

import sovits_arch as arch  # noqa: E402

OPSET = 17
STOPS = "，。？！,.?!~:：—…"
VOICE_GRAPHS = ("hubert", "vq_encode", "sv", "ref_ge")
# The line --verify says, and the kit's clip's transcript, as ARPAbet: "Hello there, Trailblazer. Shall we take a
# little walk?" and "Before I joined the Stellaron Hunters, the nature of my work."
LINE = ("HH AH0 L OW1 DH EH1 R , T R EY1 L B L EY2 Z ER0 . SH AE1 L W IY1 T EY1 K AH0 L IH1 T AH0 L W AO1 K ?")
TRANSCRIPT = ("B IH0 F AO1 R AY1 JH OY1 N D DH AH0 S T EH1 L ER0 AA2 N HH AH1 N T ER0 Z , DH AH0 N EY1 CH ER0 AH1 V M "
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

        # Stored as float16, which transformers keeps: the CPU wants float32, as GPT-SoVITS runs it with is_half off.
        self.model = HubertModel.from_pretrained(str(folder), local_files_only=True, attn_implementation="eager")
        self.model = self.model.float().eval().requires_grad_(False)

    def forward(self, wav16k):
        return self.model(wav16k)["last_hidden_state"].transpose(1, 2)


class Networks:
    def __init__(self, weights: Path, gpt: Path, sovits: Path):
        self.gpt = arch.Gpt.from_checkpoint(arch.load_checkpoint(gpt))
        ckpt = arch.load_checkpoint(sovits)
        self.sovits = arch.Sovits.from_checkpoint(ckpt)
        self.speaker = arch.SpeakerNet.from_file(weights / "sv" / "pretrained_eres2netv2w24s4ep4.ckpt")
        self.hubert = Hubert(weights / "chinese-hubert-base")
        self.version = "v2ProPlus" if ckpt["head"] == b"06" or self.sovits.model["upsample_initial_channel"] > 512 \
            else "v2Pro"

    def graph(self, name: str) -> nn.Module:
        return {
            "t2s": lambda: T2s(self.gpt),
            "vits": lambda: Call(self.sovits, "decode"),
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
    elif name == "vits":
        args = (torch.arange(31).unsqueeze(0), phones, torch.zeros(1, m["gin_channels"], 1),
                torch.zeros(1, m["inter_channels"], 65), torch.tensor(0.5))
        inputs, outputs = ["codes", "phones", "ge", "noise", "noise_scale"], ["audio"]
        free = {"codes": {1: "T"}, "phones": {1: "N"}, "noise": {2: "L"}, "audio": {2: "samples"}}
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


def quantize(out: Path) -> None:
    from onnxruntime.quantization import QuantType, quantize_dynamic

    dst = out / "t2s_int8.onnx"
    quantize_dynamic(str(out / "t2s.onnx"), str(dst), weight_type=QuantType.QInt8, op_types_to_quantize=["MatMul"])
    print(f"{dst.name}: {dst.stat().st_size / 1e6:.0f} MB")


# ---------------------------------------------------------------------------------------------------------------
# Reference clips


def read_clip(path: Path, rate: int, n_fft: int, hop: int) -> dict:
    """A clip as GPT-SoVITS prepares it: what HuBERT hears (16 kHz, then 0.3 s of the model rate's count of zeros), the
    spectrogram at the model rate, and the Kaldi filterbank the speaker model reads."""
    import resampy
    import soundfile as sf
    import torchaudio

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
    return {
        "wav16k": wav16k,
        "heard": torch.from_numpy(np.concatenate([wav16k, np.zeros(int(rate * 0.3), np.float32)])).unsqueeze(0),
        "refer": torch.sqrt(torch.view_as_real(spec).pow(2).sum(-1) + 1e-8),
        "fbank": fbank.unsqueeze(0),
    }


def encode_voice(nets: Networks, clips: list[dict], transcript: str) -> dict:
    """voice.json: the first clip's tokens and transcript, and the voice embedding averaged over every clip."""
    seconds = len(clips[0]["wav16k"]) / 16000
    if not 3 <= seconds <= 10:
        raise SystemExit(f"the reference clip is {seconds:.2f} s: GPT-SoVITS wants 3 to 10 s")
    prompt = nets.sovits.prompt(nets.hubert(clips[0]["heard"]))[0]
    ge = torch.stack([nets.sovits.voice(c["refer"], nets.speaker(c["fbank"])) for c in clips]).mean(0)
    return {"format": 1, "transcript": transcript, "clips": len(clips), "prompt": prompt.tolist(),
            "ge": ge.flatten().tolist()}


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


def write_text_data(text: Path, out: Path) -> list[str]:
    symbols = read_symbols((text / "symbols2.py").read_text(encoding="utf-8"))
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
    return symbols


LICENSES = """The files in this folder, and where they come from.

- t2s.onnx, vits.onnx, vq_encode.onnx, ref_ge.onnx, voice.json: converted from GPT-SoVITS v2 Pro weights
  (RVC-Boss/GPT-SoVITS; lj1995/GPT-SoVITS on Hugging Face), MIT, or from weights trained with it.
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


def greedy(call, prompt: list[int], phones: list[int], eos: int, longest: int) -> tuple[list[int], np.ndarray]:
    """GPT-SoVITS's decoding loop with top_k 1: the line's tokens, and the first call's logits."""
    tokens = list(prompt)
    first = logits = call(phones, prompt, 0)
    for i in range(1500):
        if i:
            logits = call([], tokens[-1:], len(tokens) - 1)
        row = logits[: eos if i < 11 else eos + 1].copy()
        seen = sorted(set(tokens))
        row[seen] = np.where(row[seen] < 0, row[seen] * 1.35, row[seen] / 1.35)
        token = int(row.argmax())
        if token == eos:
            break
        tokens.append(token)
        if len(tokens) - len(prompt) > longest:
            break
    return tokens[len(prompt):], first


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


def noise_for(tokens: int, speed: float, channels: int, seed: int = 1234) -> torch.Tensor:
    frames = 2 * tokens if speed == 1.0 else int(2 * tokens / speed) + 1
    torch.manual_seed(seed)
    return torch.randn(1, channels, frames)


def verify(nets: Networks, names: list[str], clip: dict, voice: dict, symbols: list[str], out: Path) -> dict:
    """Every graph written, against PyTorch: the largest absolute errors."""
    import onnxruntime as ort

    def session(name):
        return ort.InferenceSession(str(out / f"{name}.onnx"), providers=["CPUExecutionProvider"])

    def apart(a, b):
        return float(np.abs(np.asarray(a) - b.numpy()).max())

    ids = {s: i for i, s in enumerate(symbols)}
    line, transcript = ([ids[p] for p in text.split()] for text in (LINE, TRANSCRIPT))
    err = {}
    if "hubert" in names:
        ssl = nets.hubert(clip["heard"])
        speaker = nets.speaker(clip["fbank"])
        err["hubert"] = apart(session("hubert").run(None, {"wav16k": clip["heard"].numpy()})[0], ssl)
        codes = session("vq_encode").run(None, {"ssl": ssl.numpy()})[0]
        err["prompt_tokens_differing"] = int((codes != nets.sovits.prompt(ssl).numpy()).sum())
        err["speaker"] = apart(session("sv").run(None, {"fbank": clip["fbank"].numpy()})[0], speaker)
        err["voice"] = apart(session("ref_ge").run(None, {"refer": clip["refer"].numpy(), "sv_emb": speaker.numpy()})[0],
                             nets.sovits.voice(clip["refer"], speaker))
    longest = 50 * nets.gpt.max_sec
    phones = transcript + line
    want, first = greedy(TorchT2s(nets.gpt), voice["prompt"], phones, nets.gpt.eos, longest)
    got, first_onnx = greedy(OnnxT2s(session("t2s"), nets.gpt), voice["prompt"], phones, nets.gpt.eos, longest)
    err["first_logits"] = float(np.abs(first - first_onnx).max())
    err["greedy_tokens"], err["greedy_tokens_match"] = len(want), want == got
    ge = torch.tensor(voice["ge"]).view(1, -1, 1)
    vits, channels = session("vits"), nets.sovits.model["inter_channels"]
    for speed in (1.0, 0.95):
        noise = noise_for(len(want), speed, channels)
        audio = nets.sovits.decode(torch.tensor([want]), torch.tensor([line]), ge, noise, torch.tensor(0.5))
        made = vits.run(None, {"codes": np.array([want], np.int64), "phones": np.array([line], np.int64), "ge": ge.numpy(),
                               "noise": noise.numpy(), "noise_scale": np.array(0.5, np.float32)})[0]
        err[f"audio_speed_{speed}"] = apart(made, audio)
    err["audio_rms"], err["audio_seconds"] = float(audio.pow(2).mean().sqrt()), audio.shape[2] / 32000
    return err


def against_reference(nets: Networks, clip: dict, voice: dict, folder: Path) -> dict:
    """These networks against GPT-SoVITS's own run of the same clip and lines (`tools/sovits_reference.py`)."""
    import soundfile as sf

    summary = json.loads((folder / "lines.json").read_text(encoding="utf-8"))
    if summary["top_k"] != 1:
        raise SystemExit("the reference must be a greedy run (--top-k 1)")
    ref = np.load(folder / "ref.npz", allow_pickle=False)

    def apart(a, b):
        return float(np.abs(np.asarray(a, np.float64) - np.asarray(b, np.float64)).max())

    err = {
        "wav16k": apart(clip["wav16k"], ref["wav16k"]), "refer": apart(clip["refer"], ref["refer"]),
        "fbank": apart(clip["fbank"], ref["fbank"]), "hubert": apart(nets.hubert(clip["heard"]), ref["ssl"]),
        "prompt_tokens_differing": int((np.array(voice["prompt"]) != ref["prompt"]).sum()),
        "speaker": apart(nets.speaker(clip["fbank"]), ref["sv_emb"]),
        "voice": apart(nets.sovits.voice(clip["refer"], nets.speaker(clip["fbank"])), ref["ge"]), "lines": [],
    }
    ge = torch.from_numpy(ref["ge"])
    for i, line in enumerate(summary["lines"]):
        tokens, _ = greedy(TorchT2s(nets.gpt), summary["prompt"], summary["ref_ids"] + line["ids"], nets.gpt.eos,
                           50 * nets.gpt.max_sec)
        theirs = line["semantic"]
        noise = noise_for(len(theirs), 1.0, nets.sovits.model["inter_channels"], summary["seed"])
        audio = nets.sovits.decode(torch.tensor([theirs]), torch.tensor([line["ids"]]), ge, noise, torch.tensor(0.5))
        audio = audio[0, 0].numpy()
        audio = audio / max(1.0, np.abs(audio).max())
        wav, _ = sf.read(str(folder / f"line{i}.wav"), dtype="float32")
        err["lines"].append({"tokens": len(theirs), "tokens_match": tokens == theirs, "audio": apart(audio, wav),
                             "rms": float(np.sqrt((wav ** 2).mean()))})
    return err


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--gpt-sovits", type=Path, required=True, help="a GPT-SoVITS install or checkout (its data files are read)")
    ap.add_argument("--weights", type=Path, help="the pretrained folder (default: GPT_SoVITS/pretrained_models in it)")
    ap.add_argument("--gpt", type=Path, help="GPT weights (default: the pretrained s1v3.ckpt)")
    ap.add_argument("--sovits", type=Path, help="SoVITS weights (default: the pretrained v2Pro/s2Gv2Pro.pth)")
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--ref-wav", type=Path, default=Path("refs/kafka_ref_short.wav"), help="the reference clip, 3 to 10 s")
    ap.add_argument("--ref-text", type=Path, default=Path("refs/kafka_ref_short.txt"), help="a file with its exact transcript")
    ap.add_argument("--aux-wav", type=Path, action="append", default=[], help="a clip that only adds to the timbre (repeatable)")
    ap.add_argument("--voice-graphs", action="store_true", help="also write the graphs that encode clips")
    ap.add_argument("--int8", action="store_true")
    ap.add_argument("--verify", action="store_true")
    ap.add_argument("--reference", type=Path, help="compare with GPT-SoVITS's own run (tools/sovits_reference.py)")
    args = ap.parse_args()

    torch.set_grad_enabled(False)
    weights = args.weights or args.gpt_sovits / "GPT_SoVITS" / "pretrained_models"
    nets = Networks(weights, args.gpt or weights / "s1v3.ckpt", args.sovits or weights / "v2Pro" / "s2Gv2Pro.pth")
    data, model = nets.sovits.data, nets.sovits.model
    if data["win_length"] != data["filter_length"]:
        raise SystemExit("this SoVITS checkpoint's window is not its FFT's length")
    args.out.mkdir(parents=True, exist_ok=True)

    symbols = write_text_data(args.gpt_sovits / "GPT_SoVITS" / "text", args.out)
    known = nets.sovits.enc_p.text_embedding.num_embeddings
    if len(symbols) != known or nets.gpt.phoneme_vocab < known:
        raise SystemExit(f"the symbol table has {len(symbols)} entries; the weights were trained on {known}")

    clips = [read_clip(p, data["sampling_rate"], data["filter_length"], data["hop_length"])
             for p in [args.ref_wav, *args.aux_wav]]
    voice = encode_voice(nets, clips, args.ref_text.read_text(encoding="utf-8").strip())
    (args.out / "voice.json").write_text(json.dumps(voice), encoding="utf-8", newline="\n")
    print(f"voice.json: {voice['clips']} clip(s), {len(voice['prompt'])} tokens")

    names = ["t2s", "vits", *(VOICE_GRAPHS if args.voice_graphs else ())]
    for name in names:
        export(nets, name, clips[0], args.out)
    config = {
        "format": 2, "version": nets.version, "sample_rate": data["sampling_rate"],
        "filter_length": data["filter_length"], "hop_length": data["hop_length"], "win_length": data["win_length"],
        "vocab": nets.gpt.vocab, "layers": len(nets.gpt.layers), "heads": nets.gpt.heads, "hidden": nets.gpt.width,
        "inter_channels": model["inter_channels"], "gin_channels": model["gin_channels"], "max_sec": nets.gpt.max_sec,
        "noise_scale": 0.5,
    }
    (args.out / "sovits-onnx.json").write_text(json.dumps(config, indent=1) + "\n", encoding="utf-8", newline="\n")
    if args.int8:
        quantize(args.out)
    if args.verify:
        report = verify(nets, names, clips[0], voice, symbols, args.out)
        print(json.dumps(report, indent=1))
        if not report["greedy_tokens_match"]:
            return 1
    if args.reference:
        print(json.dumps(against_reference(nets, clips[0], voice, args.reference), indent=1))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

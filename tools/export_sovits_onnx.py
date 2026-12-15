"""Export GPT-SoVITS v2 Pro to ONNX for the Rust engine (`app/sovits`), with the English front end's data.

    python -I tools/export_sovits_onnx.py --upstream <GPT-SoVITS checkout> --weights <pretrained folder> \\
        --out <onnx folder> [--gpt <GPT .ckpt>] [--sovits <SoVITS .pth>] [--verify] [--int8]

`--weights` is upstream's pretrained folder (chinese-hubert-base/, sv/pretrained_eres2netv2w24s4ep4.ckpt, and by
default s1v3.ckpt and v2Pro/s2Gv2Pro.pth). `--gpt` and `--sovits` take your own trained weights instead (upstream's
GPT_weights_v2Pro/*.ckpt and SoVITS_weights_v2Pro/*.pth), so a voice of your own drops in. Run it with `python -I`
from outside the checkout; it adds the checkout to `sys.path` itself. The weights are loaded with
`weights_only=True` (no pickled code runs).

Graphs (float32; the input and output names are the Rust engine's contract):

- hubert.onnx: wav16k (1, T) -> ssl (1, 768, F). chinese-hubert-base, as `ssl_model.model(...)`.
- vq_encode.onnx: ssl -> codes (1, F/2) int64. `vq_model.extract_latent(ssl)[0]`: the clip's semantic prompt.
- sv.onnx: fbank (1, F, 80) -> sv_emb (1, 20480). ERes2NetV2 `forward3` (the Kaldi filterbank runs in Rust).
- ref_ge.onnx: refer (1, 1025, F), sv_emb -> ge (1, gin, 1). The reference encoder plus the speaker embedding.
- t2s_prefill.onnx: phones (1, N) int64 (clip's then line's), prompt (1, P) int64 -> logits (1, 1025), k, v
  (layers, 1, N + P, hidden). English only: the BERT features are zeros upstream, so only `bert_proj`'s bias
  is added.
- t2s_decode.onnx: token (1, 1) int64, position (1) int64, k, v -> logits, k_out, v_out (one longer).
- vits.onnx: codes (1, 1, T) int64, phones (1, N) int64, ge, noise (1, 192, L), noise_scale () -> audio
  (1, 1, 640 L). L is 2T, or int(2T / speed) + 1 for upstream's speed_factor; the noise is an input so Rust
  can draw PyTorch's, and its length carries the speed.

Data: sovits-onnx.json, symbols.txt (upstream's v2 table), en_dict.txt and en_names.txt (upstream's CMUdict
cache with its own additions, read without unpickling code), en_homographs.txt and en_g2p.bin (from the `g2p_en`
package), en_unigrams.txt and en_bigrams.txt (from `wordsegment`), and LICENSES.txt.

voice.json: the encoded voice from upstream's PyTorch encoders: the semantic prompt of `--ref-wav` and its transcript
(`--ref-text`), and the voice embedding averaged over that clip and each `--aux-wav` (in the WebUI's order), as
`SynthesizerTrn.decode` averages a list of references. With it the Rust engine never runs HuBERT or the speaker
model; `--voice-only` leaves their four graphs out (450 MB less; a new clip then means a new export).

--verify runs every graph against upstream's PyTorch modules on `--ref-wav` and one line (greedy tokens must
match; the decoder gets the same noise) and prints the largest absolute errors. --int8 also writes
t2s_prefill_int8.onnx and t2s_decode_int8.onnx (dynamic int8 MatMul weights).
"""

from __future__ import annotations

import argparse
import io
import json
import os
import pickle
import shutil
import struct
import sys
import time
from importlib.util import find_spec
from pathlib import Path

import numpy as np

OPSET = 17


def add_upstream(upstream: Path) -> None:
    root = upstream.resolve()
    for p in (root, root / "GPT_SoVITS", root / "GPT_SoVITS" / "eres2net"):
        sys.path.insert(0, str(p))
    os.environ.setdefault("version", "v2")


class _PlainUnpickler(pickle.Unpickler):
    """Plain containers and strings only: refuses every global, so no code in the file can run."""

    def find_class(self, module, name):
        raise pickle.UnpicklingError(f"refused {module}.{name}")


def plain_pickle(path: Path):
    with open(path, "rb") as f:
        return _PlainUnpickler(f).load()


def load_sovits_dict(path: Path) -> dict:
    import torch

    data = path.read_bytes()
    if data[:2] != b"PK":
        data = b"PK" + data[2:]
    return torch.load(io.BytesIO(data), map_location="cpu", weights_only=True)


class AttrDict(dict):
    def __getattr__(self, k):
        v = self[k]
        return AttrDict(v) if isinstance(v, dict) else v


# ---------------------------------------------------------------------------------------------------------------
# Graph wrappers


def build_modules(weights: Path, gpt: Path, sovits: Path):
    import torch
    from torch import nn
    from torch.nn import functional as F

    from AR.models.t2s_lightning_module import Text2SemanticLightningModule
    from ERes2NetV2 import ERes2NetV2
    from module import models as models_py
    from module import models_onnx
    from transformers import HubertModel

    dict_s1 = torch.load(gpt, map_location="cpu", weights_only=True)
    t2s_cfg = dict_s1["config"]
    lit = Text2SemanticLightningModule(t2s_cfg, "****", is_train=False)
    lit.load_state_dict(dict_s1["weight"])
    lit.eval()
    t2s = lit.model

    dict_s2 = load_sovits_dict(sovits)
    hps = dict_s2["config"]
    hps["model"]["version"] = "v2Pro"
    hps["model"]["semantic_frame_rate"] = "25hz"
    hps = AttrDict(hps)

    def synth(cls):
        m = cls(hps.data.filter_length // 2 + 1, hps.train.segment_size // hps.data.hop_length,
                n_speakers=hps.data.n_speakers, **hps.model)
        if hasattr(m, "enc_q"):
            del m.enc_q
        m.load_state_dict(dict_s2["weight"], strict=False)
        return m.eval()

    vq_py = synth(models_py.SynthesizerTrn)  # upstream's inference path (the reference)
    vq_onnx = synth(models_onnx.SynthesizerTrn)  # upstream's export-friendly twin, same weights
    vq_onnx.dec.remove_weight_norm()

    hubert = HubertModel.from_pretrained(str(weights / "chinese-hubert-base"), local_files_only=True,
                                         attn_implementation="eager").float().eval()
    sv = ERes2NetV2(baseWidth=24, scale=4, expansion=4)
    sv.load_state_dict(torch.load(weights / "sv" / "pretrained_eres2netv2w24s4ep4.ckpt", map_location="cpu",
                                  weights_only=True))
    sv.eval()

    n_head = t2s.num_head
    hidden = t2s.model_dim

    class Block(nn.Module):
        """One post-norm layer of upstream's T2STransformer (`export_torch_script.T2SBlock`)."""

        def __init__(self, layer):
            super().__init__()
            self.qkv_w, self.qkv_b = layer.self_attn.in_proj_weight, layer.self_attn.in_proj_bias
            self.out = layer.self_attn.out_proj
            self.l1, self.l2 = layer.linear1, layer.linear2
            self.n1, self.n2 = layer.norm1, layer.norm2

        def attend(self, q, k, v, allowed):
            b, ql, _ = q.shape
            kl = k.shape[1]
            q = q.view(b, ql, n_head, -1).transpose(1, 2)
            k = k.view(b, kl, n_head, -1).transpose(1, 2)
            v = v.view(b, kl, n_head, -1).transpose(1, 2)
            s = torch.matmul(q, k.transpose(2, 3)) / float(np.sqrt(hidden // n_head))
            if allowed is not None:
                s = s.masked_fill(~allowed, float("-inf"))
            a = torch.matmul(torch.softmax(s, dim=-1), v)
            return a.transpose(1, 2).reshape(b, ql, hidden)

        def finish(self, x, a):
            x = F.layer_norm(x + self.out(a), [hidden], self.n1.weight, self.n1.bias, self.n1.eps)
            x = F.layer_norm(x + self.l2(F.relu(self.l1(x))), [hidden], self.n2.weight, self.n2.bias, self.n2.eps)
            return x

        def prompt(self, x, allowed):
            q, k, v = F.linear(x, self.qkv_w, self.qkv_b).chunk(3, dim=-1)
            return self.finish(x, self.attend(q, k, v, allowed)), k, v

        def step(self, x, k_cache, v_cache):
            q, k, v = F.linear(x, self.qkv_w, self.qkv_b).chunk(3, dim=-1)
            k_cache = torch.cat([k_cache, k], dim=1)
            v_cache = torch.cat([v_cache, v], dim=1)
            return self.finish(x, self.attend(q, k_cache, v_cache, None)), k_cache, v_cache

    class T2SBase(nn.Module):
        def __init__(self):
            super().__init__()
            self.text_emb = t2s.ar_text_embedding
            self.bert_bias = nn.Parameter(t2s.bert_proj.bias.detach().clone())
            self.audio_emb = t2s.ar_audio_embedding
            self.text_pos, self.audio_pos = t2s.ar_text_position, t2s.ar_audio_position
            self.register_buffer("text_pe", t2s.ar_text_position.pe.detach().clone())
            self.register_buffer("audio_pe", t2s.ar_audio_position.pe.detach().clone())
            self.blocks = nn.ModuleList([Block(l) for l in t2s.h.layers])
            self.predict = t2s.ar_predict_layer

    class Prefill(T2SBase):
        def forward(self, phones, prompt):
            x = self.text_emb(phones) + self.bert_bias
            n = x.shape[1]
            x = x * self.text_pos.x_scale + self.text_pos.alpha * self.text_pe[:, :n]
            y = self.audio_emb(prompt)
            y = y * self.audio_pos.x_scale + self.audio_pos.alpha * self.audio_pe[:, : y.shape[1]]
            xy = torch.cat([x, y], dim=1)
            s = xy.shape[1]
            i = torch.arange(s).unsqueeze(1)
            j = torch.arange(s).unsqueeze(0)
            # The phonemes see each other; the prompt sees the phonemes and itself causally.
            allowed = (j < n) | ((i >= n) & (j <= i))
            ks, vs = [], []
            for b in self.blocks:
                xy, k, v = b.prompt(xy, allowed)
                ks.append(k)
                vs.append(v)
            return self.predict(xy[:, -1]), torch.stack(ks), torch.stack(vs)

    class Decode(T2SBase):
        def forward(self, token, position, k, v):
            y = self.audio_emb(token)
            x = y * self.audio_pos.x_scale + self.audio_pos.alpha * self.audio_pe.index_select(1, position)
            ks, vs = [], []
            for i, b in enumerate(self.blocks):
                x, ki, vi = b.step(x, k[i], v[i])
                ks.append(ki)
                vs.append(vi)
            return self.predict(x[:, -1]), torch.stack(ks), torch.stack(vs)

    class Hubert(nn.Module):
        def __init__(self):
            super().__init__()
            self.m = hubert

        def forward(self, wav16k):
            return self.m(wav16k)["last_hidden_state"].transpose(1, 2)

    class VqEncode(nn.Module):
        def __init__(self):
            super().__init__()
            self.m = vq_onnx

        def forward(self, ssl):
            return self.m.extract_latent(ssl)[0]

    class Sv(nn.Module):
        def __init__(self):
            super().__init__()
            self.m = sv

        def forward(self, fbank):
            return self.m.forward3(fbank)

    class RefGe(nn.Module):
        def __init__(self):
            super().__init__()
            self.m = vq_onnx

        def forward(self, refer, sv_emb):
            m = self.m
            refer_mask = torch.ones_like(refer[:1, :1, :])
            ge = m.ref_enc(refer[:, :704] * refer_mask, refer_mask)
            ge = ge + m.sv_emb(sv_emb).unsqueeze(-1)
            return m.prelu(ge)

    class Vits(nn.Module):
        def __init__(self):
            super().__init__()
            self.m = vq_onnx

        def forward(self, codes, phones, ge, noise, noise_scale):
            m = self.m
            enc = m.enc_p
            quantized = m.quantizer.decode(codes)
            y = torch.repeat_interleave(quantized, 2, dim=2)  # nearest x2, as upstream's interpolate
            ge512 = m.ge_to512(ge.transpose(2, 1)).transpose(2, 1)
            # TextEncoder.forward, with the speed stretch made data: the frames are the noise's length, which
            # the caller sets to 2T (speed 1: a linear resize to the same length is the identity) or
            # int(2T / speed) + 1.
            y_mask = torch.ones_like(y[:1, :1, :])
            y = enc.ssl_proj(y * y_mask) * y_mask
            y = enc.encoder_ssl(y * y_mask, y_mask)
            text_mask = torch.ones_like(phones).to(y.dtype).unsqueeze(0)
            text = enc.text_embedding(phones).transpose(1, 2)
            text = enc.encoder_text(text * text_mask, text_mask)
            y = enc.mrte(y, y_mask, text, text_mask, ge512)
            y = enc.encoder2(y * y_mask, y_mask)
            y = F.interpolate(y, size=noise.shape[2], mode="linear")
            y_mask = torch.ones_like(y[:1, :1, :])
            m_p, logs_p = torch.split(enc.proj(y) * y_mask, enc.out_channels, dim=1)
            z_p = m_p + noise * torch.exp(logs_p) * noise_scale
            z = m.flow(z_p, y_mask, g=ge, reverse=True)
            return m.dec(z * y_mask, g=ge)

    mods = {
        "hubert": Hubert().eval(),
        "vq_encode": VqEncode().eval(),
        "sv": Sv().eval(),
        "ref_ge": RefGe().eval(),
        "t2s_prefill": Prefill().eval(),
        "t2s_decode": Decode().eval(),
        "vits": Vits().eval(),
    }
    return mods, {"t2s": t2s, "t2s_cfg": t2s_cfg, "hps": hps, "vq_py": vq_py, "hubert": hubert, "sv": sv}


def export_graphs(mods, raw, out: Path, ref, names) -> None:
    import torch

    hps = raw["hps"]
    t2s = raw["t2s"]
    layers, hidden = len(t2s.h.layers), t2s.model_dim
    gin = int(hps.model.gin_channels)
    wav16k = torch.from_numpy(ref["wav16k_pad"]).unsqueeze(0)
    with torch.no_grad():
        ssl = mods["hubert"](wav16k)
    fbank = torch.from_numpy(ref["fbank"])
    refer = torch.from_numpy(ref["refer"])
    sv_emb = torch.zeros(1, 20480)
    phones = torch.randint(1, 300, (1, 37))
    prompt = torch.randint(0, 1024, (1, 23))
    k = torch.zeros(layers, 1, 60, hidden)
    t = 31
    specs = {
        "hubert": ((wav16k,), ["wav16k"], ["ssl"], {"wav16k": {1: "T"}, "ssl": {2: "F"}}),
        "vq_encode": ((ssl,), ["ssl"], ["codes"], {"ssl": {2: "F"}, "codes": {1: "C"}}),
        "sv": ((fbank,), ["fbank"], ["sv_emb"], {"fbank": {1: "F"}}),
        "ref_ge": ((refer, sv_emb), ["refer", "sv_emb"], ["ge"], {"refer": {2: "F"}}),
        "t2s_prefill": ((phones, prompt), ["phones", "prompt"], ["logits", "k", "v"],
                        {"phones": {1: "N"}, "prompt": {1: "P"}, "k": {2: "S"}, "v": {2: "S"}}),
        "t2s_decode": ((torch.tensor([[5]]), torch.tensor([70]), k, k.clone()), ["token", "position", "k", "v"],
                       ["logits", "k_out", "v_out"], {"k": {2: "S"}, "v": {2: "S"}, "k_out": {2: "S1"}, "v_out": {2: "S1"}}),
        "vits": ((torch.randint(0, 1024, (1, 1, t)), phones, torch.randn(1, gin, 1), torch.randn(1, int(hps.model.inter_channels), 2 * t),
                  torch.tensor(0.5)), ["codes", "phones", "ge", "noise", "noise_scale"], ["audio"],
                 {"codes": {2: "T"}, "phones": {1: "N"}, "noise": {2: "T2"}, "audio": {2: "S"}}),
    }
    for name in names:
        args, ins, outs, dyn = specs[name]
        t0 = time.time()
        with torch.no_grad():
            torch.onnx.export(mods[name], args, str(out / f"{name}.onnx"), input_names=ins, output_names=outs,
                              dynamic_axes=dyn, opset_version=OPSET, do_constant_folding=True, dynamo=False)
        mb = sum(f.stat().st_size for f in out.glob(f"{name}.onnx*")) / 1e6
        print(f"{name}.onnx: {mb:.0f} MB in {time.time() - t0:.1f} s", flush=True)


def quantize(out: Path) -> None:
    from onnxruntime.quantization import QuantType, quantize_dynamic

    for name in ("t2s_prefill", "t2s_decode"):
        quantize_dynamic(str(out / f"{name}.onnx"), str(out / f"{name}_int8.onnx"), weight_type=QuantType.QInt8,
                         op_types_to_quantize=["MatMul", "Gemm"])
        print(f"{name}_int8.onnx: {(out / f'{name}_int8.onnx').stat().st_size / 1e6:.0f} MB")


# ---------------------------------------------------------------------------------------------------------------
# The front end's data


def write_text_data(upstream: Path, out: Path) -> None:
    from text import symbols2

    (out / "symbols.txt").write_text("\n".join(symbols2.symbols) + "\n", encoding="utf-8")
    tdir = upstream / "GPT_SoVITS" / "text"

    cache = tdir / "engdict_cache.pickle"
    if cache.is_file():
        cmu = plain_pickle(cache)
    else:  # english.read_dict_new
        cmu = {}
        for i, line in enumerate((tdir / "cmudict.rep").read_text(encoding="utf-8", errors="replace").splitlines(), 1):
            if i >= 57:
                w, p = line.strip().split("  ", 1)
                cmu[w.lower()] = [p.split(" ")]
        for line in (tdir / "cmudict-fast.rep").read_text(encoding="utf-8", errors="replace").splitlines():
            parts = line.strip().split(" ")
            cmu.setdefault(parts[0].lower(), [parts[1:]])
    for line in (tdir / "engdict-hot.rep").read_text(encoding="utf-8").splitlines():  # hot_reload_hot
        parts = line.strip().split(" ")
        if parts and parts[0]:
            cmu[parts[0].lower()] = [parts[1:]]
    with open(out / "en_dict.txt", "w", encoding="utf-8", newline="\n") as f:
        for w in sorted(cmu):
            f.write(f"{w}\t{' '.join(cmu[w][0])}\n")
    names = plain_pickle(tdir / "namedict_cache.pickle") if (tdir / "namedict_cache.pickle").is_file() else {}
    with open(out / "en_names.txt", "w", encoding="utf-8", newline="\n") as f:
        for w in sorted(names):
            f.write(f"{w}\t{' '.join(names[w][0])}\n")

    g2p_dir = Path(find_spec("g2p_en").submodule_search_locations[0])
    shutil.copyfile(g2p_dir / "homographs.en", out / "en_homographs.txt")
    npz = np.load(g2p_dir / "checkpoint20.npz", allow_pickle=False)
    order = ["enc_emb", "enc_w_ih", "enc_w_hh", "enc_b_ih", "enc_b_hh", "dec_emb", "dec_w_ih", "dec_w_hh",
             "dec_b_ih", "dec_b_hh", "fc_w", "fc_b"]
    with open(out / "en_g2p.bin", "wb") as f:
        for k in order:
            a = np.ascontiguousarray(npz[k], dtype="<f4")
            f.write(struct.pack("<I", a.size))
            f.write(a.tobytes())
    ws_dir = Path(find_spec("wordsegment").submodule_search_locations[0])
    shutil.copyfile(ws_dir / "unigrams.txt", out / "en_unigrams.txt")
    shutil.copyfile(ws_dir / "bigrams.txt", out / "en_bigrams.txt")
    (out / "LICENSES.txt").write_text(LICENSES, encoding="utf-8")


LICENSES = """The files in this folder, and where they come from.

- *.onnx: converted from GPT-SoVITS (RVC-Boss/GPT-SoVITS, MIT) weights: the text-to-semantic model and the
  SoVITS v2 Pro decoder (the pretrained ones from lj1995/GPT-SoVITS on Hugging Face, MIT, unless you exported your
  own), chinese-hubert-base (TencentGameMate, MIT) and the ERes2NetV2 speaker model (3D-Speaker, Apache-2.0).
  Changed: converted to ONNX, the decoder's noise made an input, the GPT split into a prefill and a cached step.
- symbols.txt, en_dict.txt, en_names.txt: GPT-SoVITS's symbol table and English dictionaries (MIT), built on
  CMUdict (Carnegie Mellon University, BSD-2-Clause).
- en_homographs.txt, en_g2p.bin: g2p_en (Kyubyong Park and Jongseok Kim, Apache-2.0): homographs and the GRU
  for unknown words (checkpoint20, rewritten as raw float32).
- en_unigrams.txt, en_bigrams.txt: wordsegment (Grant Jenks, Apache-2.0), counts from the Google Web Trillion
  Word Corpus via Peter Norvig's "Natural Language Corpus Data".
"""


# ---------------------------------------------------------------------------------------------------------------
# The reference clip, as upstream computes it (also the export's example inputs)


def reference_inputs(ref_wav: Path, hps) -> dict:
    import resampy
    import soundfile as sf
    import torch
    import torchaudio
    import kaldi as Kaldi
    from module.mel_processing import spectrogram_torch

    audio, sr0 = sf.read(str(ref_wav), dtype="float32", always_2d=True)
    audio = torch.from_numpy(audio.T.copy())
    if audio.shape[0] > 1:
        audio = audio.mean(0, keepdim=True)
    wav16k = resampy.resample(audio[0].numpy(), sr0, 16000, filter="kaiser_best").astype(np.float32)
    wav16k_pad = np.concatenate([wav16k, np.zeros(int(hps.data.sampling_rate * 0.3), np.float32)])
    sr1 = int(hps.data.sampling_rate)
    a32 = torchaudio.transforms.Resample(sr0, sr1)(audio) if sr0 != sr1 else audio
    maxx = a32.abs().max()
    if maxx > 1:
        a32 /= min(2, maxx)
    refer = spectrogram_torch(a32, hps.data.filter_length, hps.data.sampling_rate, hps.data.hop_length,
                              hps.data.win_length, center=False)
    a16 = torchaudio.transforms.Resample(sr1, 16000)(a32)
    fbank = Kaldi.fbank(a16, num_mel_bins=80, sample_frequency=16000, dither=0).unsqueeze(0)
    return {"wav16k": wav16k, "wav16k_pad": wav16k_pad, "refer": refer.numpy(), "fbank": fbank.numpy()}


def verify(mods, raw, out: Path, ref: dict, ref_text: str, line: str) -> dict:
    """Every graph against upstream's PyTorch path on the clip and one line; greedy tokens must match."""
    import onnxruntime as ort
    import torch

    from text import cleaned_text_to_sequence
    from text.cleaner import clean_text

    def ids_of(t):
        ph, _, _ = clean_text(t, "en", "v2")
        ids = cleaned_text_to_sequence(ph, "v2")
        if len(ids) < 6:
            ph, _, _ = clean_text("." + t, "en", "v2")
            ids = cleaned_text_to_sequence(ph, "v2")
        return ids

    so = ort.SessionOptions()
    sess = {n: ort.InferenceSession(str(out / f"{n}.onnx"), so, providers=["CPUExecutionProvider"]) for n in mods}
    err = {}
    vq_py, t2s, hps = raw["vq_py"], raw["t2s"], raw["hps"]
    wav = torch.from_numpy(ref["wav16k_pad"]).unsqueeze(0)
    with torch.no_grad():
        ssl_pt = raw["hubert"](wav)["last_hidden_state"].transpose(1, 2)
        codes_pt = vq_py.extract_latent(ssl_pt)[0, 0].numpy()
        refer = torch.from_numpy(ref["refer"])
        sv_pt = raw["sv"].forward3(torch.from_numpy(ref["fbank"]))
        mask = torch.ones_like(refer[:1, :1, :])
        ge_pt = vq_py.prelu(vq_py.ref_enc(refer[:, :704] * mask, mask) + vq_py.sv_emb(sv_pt).unsqueeze(-1))
    ssl = sess["hubert"].run(None, {"wav16k": ref["wav16k_pad"][None]})[0]
    err["hubert"] = float(np.abs(ssl - ssl_pt.numpy()).max())
    codes = sess["vq_encode"].run(None, {"ssl": ssl})[0][0]
    err["prompt_tokens_differing"] = int((codes != codes_pt).sum())
    sv = sess["sv"].run(None, {"fbank": ref["fbank"]})[0]
    err["sv"] = float(np.abs(sv - sv_pt.numpy()).max())
    ge = sess["ref_ge"].run(None, {"refer": ref["refer"], "sv_emb": sv})[0]
    err["ge"] = float(np.abs(ge - ge_pt.numpy()).max())

    ref_ids, ids = ids_of(ref_text), ids_of(line)
    all_ids = torch.LongTensor(ref_ids + ids).unsqueeze(0)
    prompt = torch.from_numpy(codes_pt).unsqueeze(0).long()
    with torch.no_grad():
        pred, idx = t2s.infer_panel(all_ids, torch.tensor([all_ids.shape[1]]), prompt,
                                    torch.zeros(1, 1024, all_ids.shape[1]), top_k=1, top_p=1.0, temperature=1.0,
                                    early_stop_num=50 * raw["t2s_cfg"]["data"]["max_sec"], repetition_penalty=1.35)
    tokens_pt = pred[0, -idx:].numpy()

    # The same greedy loop over the ONNX graphs (the Rust engine's loop).
    eos = t2s.EOS
    logits, k, v = sess["t2s_prefill"].run(None, {"phones": all_ids.numpy(), "prompt": prompt.numpy()})
    y = list(codes_pt)
    p = len(y)
    i = 0
    while True:
        if i > 0:
            logits, k, v = sess["t2s_decode"].run(None, {"token": np.array([[y[-1]]], np.int64),
                                                         "position": np.array([p + i - 1], np.int64), "k": k, "v": v})
        l = logits[0, : (eos if i < 11 else eos + 1)].copy()
        for t in set(y):
            l[t] = l[t] * 1.35 if l[t] < 0 else l[t] / 1.35
        tok = int(np.argmax(l))
        y.append(tok)
        if tok == eos:
            y.pop()
            break
        if i == 1499 or len(y) - p > 50 * raw["t2s_cfg"]["data"]["max_sec"]:
            break
        i += 1
    tokens_onnx = np.array(y[len(y) - i:])
    err["tokens_pt"] = len(tokens_pt)
    err["tokens_onnx"] = len(tokens_onnx)
    n = min(len(tokens_pt), len(tokens_onnx))
    err["tokens_differing"] = int((tokens_pt[:n] != tokens_onnx[:n]).sum()) + abs(len(tokens_pt) - len(tokens_onnx))

    sem = torch.from_numpy(tokens_pt).long().view(1, 1, -1)
    for speed in (1.0, 0.95):
        with torch.no_grad():
            torch.manual_seed(1234)
            audio_pt = vq_py.decode(sem, torch.LongTensor(ids).unsqueeze(0), [refer], speed=speed,
                                    sv_emb=[sv_pt])[0, 0].numpy()
        frames = 2 * sem.shape[2] if speed == 1.0 else int(2 * sem.shape[2] / speed) + 1
        torch.manual_seed(1234)
        noise = torch.randn(1, int(hps.model.inter_channels), frames).numpy()
        audio = sess["vits"].run(None, {"codes": sem.numpy(), "phones": np.array([ids], np.int64),
                                        "ge": ge_pt.numpy(), "noise": noise,
                                        "noise_scale": np.array(0.5, np.float32)})[0][0, 0]
        err[f"audio_speed_{speed}"] = float(np.abs(audio - audio_pt).max())
    err["audio_rms"] = float(np.sqrt((audio_pt ** 2).mean()))
    return err


def write_voice(raw, ref: dict, aux_wavs, ref_text: str, out: Path) -> dict:
    """voice.json from upstream's own encoders: the primary clip's prompt, and ge averaged over every clip."""
    import torch

    vq = raw["vq_py"]

    def ge_of(r):
        refer = torch.from_numpy(r["refer"])
        mask = torch.ones_like(refer[:1, :1, :])
        sv = raw["sv"].forward3(torch.from_numpy(r["fbank"]))
        return vq.prelu(vq.ref_enc(refer[:, :704] * mask, mask) + vq.sv_emb(sv).unsqueeze(-1))

    ssl = raw["hubert"](torch.from_numpy(ref["wav16k_pad"]).unsqueeze(0))["last_hidden_state"].transpose(1, 2)
    prompt = vq.extract_latent(ssl)[0, 0]
    ges = [ge_of(ref)] + [ge_of(reference_inputs(p, raw["hps"])) for p in aux_wavs]
    ge = torch.stack(ges, 0).mean(0)
    voice = {"format": 1, "transcript": ref_text, "clips": len(ges), "prompt": prompt.tolist(),
             "ge": ge.flatten().tolist()}
    (out / "voice.json").write_text(json.dumps(voice), encoding="utf-8")
    print(f"voice.json: {len(ges)} clip(s), {len(voice['prompt'])} prompt tokens")
    return voice


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--upstream", type=Path, required=True)
    ap.add_argument("--weights", type=Path, required=True)
    ap.add_argument("--gpt", type=Path)
    ap.add_argument("--sovits", type=Path)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--ref-wav", type=Path, default=Path("refs/kafka_ref_short.wav"))
    ap.add_argument("--ref-text", type=Path, default=Path("refs/kafka_ref_short.txt"))
    ap.add_argument("--line", default="Hello there, Trailblazer. Shall we take a little walk?")
    ap.add_argument("--verify", action="store_true")
    ap.add_argument("--aux-wav", type=Path, action="append", default=[],
                    help="an auxiliary clip blended into the voice (repeatable, in the WebUI's order)")
    ap.add_argument("--voice-only", action="store_true",
                    help="leave out hubert, vq_encode, sv and ref_ge: the engine uses voice.json")
    ap.add_argument("--int8", action="store_true")
    args = ap.parse_args()
    if args.verify and args.voice_only:
        ap.error("--verify checks every graph: export them all (drop --voice-only)")

    add_upstream(args.upstream)
    import torch

    torch.set_grad_enabled(False)
    gpt = args.gpt or args.weights / "s1v3.ckpt"
    sovits = args.sovits or args.weights / "v2Pro" / "s2Gv2Pro.pth"
    args.out.mkdir(parents=True, exist_ok=True)
    mods, raw = build_modules(args.weights, gpt, sovits)
    hps, t2s = raw["hps"], raw["t2s"]
    ref = reference_inputs(args.ref_wav, hps)
    names = list(mods)
    if args.voice_only:
        names = [n for n in names if n not in ("hubert", "vq_encode", "sv", "ref_ge")]
    export_graphs(mods, raw, args.out, ref, names)
    write_text_data(args.upstream, args.out)
    write_voice(raw, ref, args.aux_wav, args.ref_text.read_text(encoding="utf-8").strip(), args.out)
    cfg = {
        "format": 1,
        "version": "v2Pro",
        "sample_rate": int(hps.data.sampling_rate),
        "filter_length": int(hps.data.filter_length),
        "hop_length": int(hps.data.hop_length),
        "win_length": int(hps.data.win_length),
        "vocab": int(t2s.vocab_size),
        "layers": len(t2s.h.layers),
        "hidden": int(t2s.model_dim),
        "inter_channels": int(hps.model.inter_channels),
        "gin_channels": int(hps.model.gin_channels),
        "max_sec": int(raw["t2s_cfg"]["data"]["max_sec"]),
        "noise_scale": 0.5,
        "int8_suffix": "_int8" if args.int8 else "",
    }
    (args.out / "sovits-onnx.json").write_text(json.dumps(cfg, indent=1) + "\n", encoding="utf-8")
    print(json.dumps(cfg))
    if args.int8:
        quantize(args.out)
    if args.verify:
        ref_text = args.ref_text.read_text(encoding="utf-8").strip()
        ref_text = ref_text if ref_text[-1] in "，。？！,.?!~:：—…" else ref_text + "."
        line = args.line if args.line[-1] in "，。？！,.?!~:：—…" else args.line + "."
        print(json.dumps(verify(mods, raw, args.out, ref, ref_text, line), indent=1))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

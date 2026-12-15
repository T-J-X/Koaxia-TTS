"""GPT-SoVITS v2 Pro the upstream way, in PyTorch: the reference for the ONNX export and the Rust engine (R6).

Runs upstream's own classes (a checkout of the GPT-SoVITS repository, `--upstream`) on the CPU in the order
`inference_webui.get_tts_wav` uses them for English, and writes every intermediate, so the export
(`tools/export_sovits_onnx.py --verify`) and the Rust engine (`app/sovits`) can be checked stage by stage:

    ref.npz        wav16k, ssl, prompt (semantic tokens of the clip), wav32k, refer (spectrogram), fbank, sv_emb, ge
    lines.json     per line: the text, upstream's normalised text and phonemes, phoneme ids, semantic tokens, timings
    line<i>.wav    32 kHz, the take
    *.f32          the same arrays as raw little-endian float32, for the Rust parity test (`app/sovits/tests/parity.rs`,
                   KAFKA_SOVITS_FIXTURES=<out>)

Run it with `python -I` from outside the checkout; it adds the checkout to `sys.path` itself. Only the English front
end is used (WoW chat is English); BERT features are zeros for English upstream too.

Determinism: `--top-k 1` makes the text-to-semantic decoding greedy (with upstream's repetition penalty), so the Rust
engine must give the same tokens; the VITS noise is drawn after `torch.manual_seed(--seed)` right before the decode,
which the Rust engine reproduces (`kafka_lux::noise::torch_randn`).
"""

from __future__ import annotations

import argparse
import io
import json
import os
import resource
import sys
import time
from pathlib import Path

import numpy as np
import soundfile as sf

DEFAULT_LINES = [
    "Hello there, Trailblazer. Shall we take a little walk?",
    "Keep your voice down. The guards at the gate are watching us.",
    "I found three hundred and twelve silver coins in the chest!",
    "Meet me at the inn in Stormwind after the raid, and bring the potions.",
    "Really? You think that will work?",
    # The owner's listening line (their WebUI take: 14.3 s, -19.5 dBFS RMS, one pause of 0.2 s or more).
    "Imagine getting accepted like L G D, celebrating with two liquor chocolates, and strolling into work in a "
    "dress. After nearly getting hit by a Ficker, I'd say retiring is the only sensible thing left to do.",
]


def add_upstream(upstream: Path) -> None:
    root = upstream.resolve()
    for p in (root, root / "GPT_SoVITS", root / "GPT_SoVITS" / "eres2net"):
        sys.path.insert(0, str(p))
    os.environ.setdefault("version", "v2")


def load_sovits_dict(path: Path) -> dict:
    """Upstream writes a version marker over the zip's first two bytes ("PK"); put them back and load the weights
    without running pickled code."""
    import torch

    data = path.read_bytes()
    if data[:2] != b"PK":
        data = b"PK" + data[2:]
    return torch.load(io.BytesIO(data), map_location="cpu", weights_only=True)


class AttrDict(dict):
    def __getattr__(self, k):
        v = self[k]
        return AttrDict(v) if isinstance(v, dict) else v


def load_models(weights: Path, gpt: Path, sovits: Path):
    import torch
    from AR.models.t2s_lightning_module import Text2SemanticLightningModule
    from ERes2NetV2 import ERes2NetV2
    from feature_extractor import cnhubert
    from module.models import SynthesizerTrn

    dict_s1 = torch.load(gpt, map_location="cpu", weights_only=True)
    config = dict_s1["config"]
    t2s = Text2SemanticLightningModule(config, "****", is_train=False)
    t2s.load_state_dict(dict_s1["weight"])
    t2s.eval()

    dict_s2 = load_sovits_dict(sovits)
    hps = dict_s2["config"]
    hps["model"]["version"] = "v2Pro"
    hps["model"]["semantic_frame_rate"] = "25hz"
    hps = AttrDict(hps)
    vq = SynthesizerTrn(
        hps.data.filter_length // 2 + 1,
        hps.train.segment_size // hps.data.hop_length,
        n_speakers=hps.data.n_speakers,
        **hps.model,
    )
    if hasattr(vq, "enc_q"):
        del vq.enc_q
    vq.load_state_dict(dict_s2["weight"], strict=False)
    vq.eval()

    cnhubert.cnhubert_base_path = str(weights / "chinese-hubert-base")
    # chinese-hubert-base is stored in float16 and transformers 5 keeps that dtype: run it in float32 on the CPU,
    # as upstream does with is_half off.
    ssl = cnhubert.get_model().float()
    ssl.eval()

    sv = ERes2NetV2(baseWidth=24, scale=4, expansion=4)
    sv.load_state_dict(torch.load(weights / "sv" / "pretrained_eres2netv2w24s4ep4.ckpt", map_location="cpu", weights_only=True))
    sv.eval()
    return config, t2s, hps, vq, ssl, sv


def phones_of(text: str):
    """`get_phones_and_bert(text, "en", "v2")`: English only, BERT zeros."""
    import re

    from text import cleaned_text_to_sequence
    from text.cleaner import clean_text

    def once(t):
        t = re.sub(r" {2,}", " ", t)
        phones, _word2ph, norm = clean_text(t, "en", "v2")
        return phones, cleaned_text_to_sequence(phones, "v2"), norm

    symbols, ids, norm = once(text)
    if len(ids) < 6:
        symbols, ids, norm = once("." + text)
    return symbols, ids, norm


SPLITS = set("，。？！,.?!~:：—…")


def with_stop(text: str) -> str:
    text = text.strip("\n")
    return text if text[-1] in SPLITS else text + "."


def reference(ref_wav: Path, hps, vq, ssl, sv):
    """The clip's semantic prompt (HuBERT at 16 kHz, then the quantizer), its 32 kHz spectrogram and the speaker
    embedding, as `get_tts_wav` and `get_spepc` compute them."""
    import resampy
    import torch
    import torchaudio
    import kaldi as Kaldi
    from module.mel_processing import spectrogram_torch

    audio, sr0 = sf.read(str(ref_wav), dtype="float32", always_2d=True)
    audio = torch.from_numpy(audio.T.copy())
    if audio.shape[0] > 1:
        audio = audio.mean(0, keepdim=True)
    # load_audio_gpu(..., 16000, match_librosa=True): resampy's kaiser_best filter.
    wav16k = torch.from_numpy(resampy.resample(audio[0].numpy(), sr0, 16000, filter="kaiser_best").astype(np.float32))
    zero = torch.zeros(int(hps.data.sampling_rate * 0.3))
    wav16k_pad = torch.cat([wav16k, zero])
    with torch.no_grad():
        ssl_content = ssl.model(wav16k_pad.unsqueeze(0))["last_hidden_state"].transpose(1, 2)
        codes = vq.extract_latent(ssl_content)
    prompt = codes[0, 0]

    # get_spepc: torchaudio's resampler to 32 kHz, the spectrogram, then 16 kHz for the speaker model.
    sr1 = int(hps.data.sampling_rate)
    a32 = torchaudio.transforms.Resample(sr0, sr1)(audio) if sr0 != sr1 else audio
    maxx = a32.abs().max()
    if maxx > 1:
        a32 /= min(2, maxx)
    refer = spectrogram_torch(a32, hps.data.filter_length, hps.data.sampling_rate, hps.data.hop_length, hps.data.win_length, center=False)
    a16 = torchaudio.transforms.Resample(sr1, 16000)(a32)
    with torch.no_grad():
        fbank = Kaldi.fbank(a16, num_mel_bins=80, sample_frequency=16000, dither=0).unsqueeze(0)
        sv_emb = sv.forward3(fbank)
        ge = vq.ref_enc(refer[:, :704], torch.ones_like(refer[:1, :1, :]))
        ge = vq.prelu(ge + vq.sv_emb(sv_emb).unsqueeze(-1))
    return {
        "wav16k": wav16k.numpy(),
        "ssl": ssl_content.numpy(),
        "prompt": prompt.numpy().astype(np.int64),
        "wav32k": a32[0].numpy(),
        "refer": refer.numpy(),
        "wav16k_sv": a16[0].numpy(),
        "fbank": fbank.numpy(),
        "sv_emb": sv_emb.numpy(),
        "ge": ge.numpy(),
        "_refer_t": refer,
        "_sv_t": sv_emb,
    }


def say(t2s, config, vq, ref, ref_ids, ids, args):
    import torch

    all_ids = torch.LongTensor(ref_ids + ids).unsqueeze(0)
    bert = torch.zeros((1, 1024, all_ids.shape[1]))
    prompt = torch.from_numpy(ref["prompt"]).unsqueeze(0)
    t0 = time.perf_counter()
    with torch.no_grad():
        torch.manual_seed(args.sample_seed)
        pred, idx = t2s.model.infer_panel(
            all_ids,
            torch.tensor([all_ids.shape[-1]]),
            prompt,
            bert,
            top_k=args.top_k,
            top_p=args.top_p,
            temperature=args.temperature,
            early_stop_num=50 * config["data"]["max_sec"],
            repetition_penalty=1.35,
        )
        semantic = pred[:, -idx:].unsqueeze(0)
        t1 = time.perf_counter()
        torch.manual_seed(args.seed)
        audio = vq.decode(semantic, torch.LongTensor(ids).unsqueeze(0), [ref["_refer_t"]], speed=1, sv_emb=[ref["_sv_t"]])[0][0]
        t2 = time.perf_counter()
    audio = audio.numpy()
    peak = np.abs(audio).max()
    if peak > 1:
        audio = audio / peak
    return semantic[0, 0].numpy().astype(np.int64), audio, t1 - t0, t2 - t1


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--upstream", type=Path, required=True, help="a checkout of the GPT-SoVITS repository")
    ap.add_argument("--weights", type=Path, required=True, help="the pretrained folder (s1v3.ckpt, v2Pro/, sv/, chinese-hubert-base/)")
    ap.add_argument("--gpt", type=Path, help="text-to-semantic weights (default: <weights>/s1v3.ckpt)")
    ap.add_argument("--sovits", type=Path, help="SoVITS weights (default: <weights>/v2Pro/s2Gv2Pro.pth)")
    ap.add_argument("--ref-wav", type=Path, required=True)
    ap.add_argument("--ref-text", type=Path, required=True, help="a file holding the clip's exact transcript")
    ap.add_argument("--line", action="append", help="a line to say (repeatable; default: five test lines)")
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--top-k", type=int, default=15)
    ap.add_argument("--top-p", type=float, default=1.0)
    ap.add_argument("--temperature", type=float, default=1.0)
    ap.add_argument("--seed", type=int, default=1234, help="seed of the VITS noise")
    ap.add_argument("--sample-seed", type=int, default=1, help="seed of the token sampling")
    ap.add_argument("--threads", type=int, default=0)
    ap.add_argument("--bench", type=int, default=1, help="say each line this many times; timings are the median")
    args = ap.parse_args()

    add_upstream(args.upstream)
    import torch

    if args.threads:
        torch.set_num_threads(args.threads)
    gpt = args.gpt or args.weights / "s1v3.ckpt"
    sovits = args.sovits or args.weights / "v2Pro" / "s2Gv2Pro.pth"
    t_load = time.perf_counter()
    config, t2s, hps, vq, ssl, sv = load_models(args.weights, gpt, sovits)
    t_load = time.perf_counter() - t_load
    t_ref = time.perf_counter()
    ref = reference(args.ref_wav, hps, vq, ssl, sv)
    t_ref = time.perf_counter() - t_ref

    ref_text = with_stop(args.ref_text.read_text(encoding="utf-8").strip())
    ref_symbols, ref_ids, ref_norm = phones_of(ref_text)
    args.out.mkdir(parents=True, exist_ok=True)
    np.savez(args.out / "ref.npz", **{k: v for k, v in ref.items() if not k.startswith("_")}, ref_ids=np.array(ref_ids))
    for k in ("wav16k", "refer", "fbank", "sv_emb", "ge"):
        np.ascontiguousarray(ref[k], dtype="<f4").tofile(args.out / f"{k}.f32")

    lines = []
    for i, text in enumerate(args.line or DEFAULT_LINES):
        text = with_stop(text)
        symbols, ids, norm = phones_of(text)
        runs = [say(t2s, config, vq, ref, ref_ids, ids, args) for _ in range(max(1, args.bench))]
        semantic, audio = runs[0][0], runs[0][1]
        t_gpt = float(np.median([r[2] for r in runs]))
        t_vits = float(np.median([r[3] for r in runs]))
        sf.write(args.out / f"line{i}.wav", audio, hps.data.sampling_rate, subtype="PCM_16")
        np.ascontiguousarray(audio, dtype="<f4").tofile(args.out / f"line{i}.f32")
        secs = len(audio) / hps.data.sampling_rate
        lines.append({
            "text": text, "norm": norm, "symbols": symbols, "ids": ids, "semantic": semantic.tolist(),
            "seconds": secs, "gpt_s": t_gpt, "vits_s": t_vits, "rtf": (t_gpt + t_vits) / secs,
        })
        print(f"line {i}: {len(ids)} phonemes, {len(semantic)} tokens, {secs:.2f} s of audio; "
              f"GPT {t_gpt:.2f} s + VITS {t_vits:.2f} s, RTF {(t_gpt + t_vits) / secs:.2f}", flush=True)
    peak_mb = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024
    summary = {
        "ref_text": ref_text, "ref_norm": ref_norm, "ref_symbols": ref_symbols, "ref_ids": ref_ids,
        "prompt": ref["prompt"].tolist(), "refer_frames": int(ref["refer"].shape[-1]),
        "fbank_frames": int(ref["fbank"].shape[1]), "prompt_tokens": len(ref["prompt"]), "load_s": t_load, "ref_s": t_ref, "peak_rss_mb": peak_mb,
        "top_k": args.top_k, "top_p": args.top_p, "temperature": args.temperature, "seed": args.seed,
        "threads": torch.get_num_threads(), "lines": lines,
    }
    (args.out / "lines.json").write_text(json.dumps(summary, indent=1), encoding="utf-8")
    print(f"load {t_load:.2f} s, reference {t_ref:.2f} s, peak RSS {peak_mb:.0f} MB")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

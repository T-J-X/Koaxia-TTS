"""Offline English Wav2Vec2 CTC cross-check for public research takes.

One JSON object per directory in argument order. Uses score.py's references,
WAV checks, normalizer class, edit distance, signal metrics and aggregation.
No language model, lexicon, prompts, VAD, beam search or text substitutions.
"""
from __future__ import annotations

import argparse
import hashlib
from itertools import groupby
import json
from pathlib import Path

import score

REPOSITORY = "facebook/wav2vec2-base-960h"
REVISION = "22aad52d435eb6dbaf354bdad9b0da84ce7d6156"
FILES = {
    "config.json": (1596, "d3ec255c063d9f95057b553b19c20135b259875834a4fe9deb218a6be25b4cf3"),
    "preprocessor_config.json": (159, "b225d617c025463b9e157e06afea8b90dc7078fc70b013c533328423e0486b4a"),
    "vocab.json": (291, "19727f8944fe6459fc3f240ae2c198395b740f6a029bd23e06656266b83bcf64"),
    "model.safetensors": (377607901, "8aa76ab2243c81747a1f832954586bc566090c83a0ac167df6f31f0fa917d74a"),
}


def verify(folder):
    for name, (size, expected) in FILES.items():
        path = folder / name
        if not path.is_file() or path.stat().st_size != size:
            raise ValueError(f"missing or wrong size for {name}")
        with path.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
                raise ValueError(f"unexpected digest for {name}")


def collapse(ids, symbols):
    # Blank is <pad> (0). Collapse runs first, so A blank A gives AA.
    return "".join(symbols[i] for i, _ in groupby(ids) if i != 0).replace("|", " ").strip()


class GreedyCTC:
    def __init__(self, folder, threads):
        verify(folder)
        import torch
        from safetensors.torch import load_file
        from transformers import Wav2Vec2Config, Wav2Vec2FeatureExtractor, Wav2Vec2ForCTC

        torch.set_num_threads(threads)
        torch.set_num_interop_threads(1)
        self.torch = torch
        vocab = json.loads((folder / "vocab.json").read_bytes())
        self.symbols = [token for token, _ in sorted(vocab.items(), key=lambda pair: pair[1])]
        self.extract = Wav2Vec2FeatureExtractor(**json.loads((folder / "preprocessor_config.json").read_bytes()))
        config = Wav2Vec2Config.from_dict(json.loads((folder / "config.json").read_bytes()))
        # This checkpoint omits the training-only mask embedding. No masking
        # is used during evaluation. Require an exact match for every tensor.
        config.mask_time_prob = config.mask_feature_prob = 0.0
        self.model = Wav2Vec2ForCTC(config).eval()
        self.model.load_state_dict(load_file(folder / "model.safetensors", device="cpu"), strict=True)

    def __call__(self, audio):
        # One complete, unpadded 16 kHz utterance. No cross-line context.
        x = self.extract(audio, sampling_rate=16000, return_tensors="pt").input_values
        with self.torch.inference_mode():
            logits = self.model(x).logits[0]
            if not self.torch.isfinite(logits).all():
                raise ValueError("nonfinite CTC scores")
            ids = logits.argmax(-1).tolist()
        return collapse(ids, self.symbols)


def measure(model, normalize, line, path, transcript=False, speaker=None):
    # The convolutional front end needs at least one 400-sample receptive field.
    return score.measure(model, normalize, line, path, transcript=transcript, speaker=speaker, min_samples=400)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("model", type=Path)
    p.add_argument("takes", nargs="+", type=Path)
    p.add_argument("--suite", choices=score.SUITES, default="parity")
    p.add_argument("--start", type=int, default=0)
    p.add_argument("--pattern", default="line{}.wav")
    p.add_argument("--threads", type=int, default=1, choices=range(1, 9))
    p.add_argument("--transcript", action="store_true", help="print normalized text for offline inspection")
    p.add_argument("--speaker", type=Path, help="also use the separate pinned CAM++ proxy")
    args = p.parse_args()
    lines = score.SUITES[args.suite].read_text(encoding="utf-8").splitlines()
    groups = [score.checked_paths(folder, args.suite, args.pattern, args.start) for folder in args.takes]
    model = GreedyCTC(args.model, args.threads)
    from transformers.models.whisper.english_normalizer import EnglishTextNormalizer
    normalize = EnglishTextNormalizer({})
    speaker = score.Speaker(args.speaker) if args.speaker else None
    for paths in groups:
        rows = [measure(model, normalize, line, path, args.transcript, speaker)
                for line, path in zip(lines, paths, strict=True)]
        result = score.summary(rows)
        result.update(asr=REPOSITORY, revision=REVISION, decoder="greedy_ctc", suite=args.suite)
        if args.suite == "prosody":
            result["contrasts"] = score.contrasts(lines, rows)
        print(json.dumps(result, allow_nan=False), flush=True)


if __name__ == "__main__":
    main()

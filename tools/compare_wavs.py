"""Objective distance between two takes of a line (for the Rust and Python LuxTTS, or fp32 and int8).

    python tools/compare_wavs.py reference.wav candidate.wav [--json] [--dtw]

Prints the durations, the largest sample difference, the mean absolute log-mel difference in dB (100 mels,
the model's own STFT: 1024 / 256 at 24 kHz; both floored 80 dB under the reference's peak), a mel-cepstral
distortion (dB; 13 DCT coefficients of the log mels without c0, frame by frame) and the correlation of the
two log-mel spectrograms. Identical takes give 0 dB and 1.0. Compare takes of the same seed: frames are not
aligned, so two takes with different noise score far apart however alike they sound. Measured on the Kafka
clip (docs/R4_LUXTTS_ONNX.md): Rust vs Python 0.25 dB and 0.99999; another seed 55 dB and 0.55.
With --dtw it also gives the mel-cepstral distortion along the best time alignment (dynamic time warping,
`dtw_mcd`): the measure for two takes whose timing differs (a sentence made whole and one made clause by
clause, or two seeds). Needs numpy and soundfile only.
"""

from __future__ import annotations

import argparse
import json
import sys

import numpy as np

SR, N_FFT, HOP, N_MELS, N_MFCC = 24000, 1024, 256, 100, 13


def read(path: str) -> np.ndarray:
    import soundfile as sf

    wav, sr = sf.read(path, dtype="float32")
    if wav.ndim > 1:
        wav = wav.mean(axis=1)
    if sr != SR:
        raise SystemExit(f"{path}: {sr} Hz, want {SR}")
    return wav


def mel_fb() -> np.ndarray:
    def hz_to_mel(f):
        return 2595.0 * np.log10(1.0 + f / 700.0)

    def mel_to_hz(m):
        return 700.0 * (10.0 ** (m / 2595.0) - 1.0)

    freqs = np.linspace(0, SR / 2, N_FFT // 2 + 1)
    pts = mel_to_hz(np.linspace(hz_to_mel(0.0), hz_to_mel(SR / 2), N_MELS + 2))
    down = (freqs[:, None] - pts[None, :-2]) / (pts[1:-1] - pts[:-2])
    up = (pts[None, 2:] - freqs[:, None]) / (pts[2:] - pts[1:-1])
    return np.maximum(0.0, np.minimum(down, up))


def mel(wav: np.ndarray) -> np.ndarray:
    pad = np.pad(wav, (N_FFT // 2, N_FFT // 2), mode="reflect")
    window = 0.5 - 0.5 * np.cos(2 * np.pi * np.arange(N_FFT) / N_FFT)
    frames = 1 + (len(pad) - N_FFT) // HOP
    idx = np.arange(N_FFT)[None, :] + HOP * np.arange(frames)[:, None]
    spec = np.abs(np.fft.rfft(pad[idx] * window, axis=1))
    return spec @ mel_fb()  # (frames, mels)


def log_mel_db(m: np.ndarray, floor: float) -> np.ndarray:
    return 20.0 * np.log10(np.maximum(m, floor))


def mfcc(log_mel: np.ndarray) -> np.ndarray:
    n = np.arange(N_MELS)
    dct = np.cos(np.pi / N_MELS * (n[None, :] + 0.5) * np.arange(N_MFCC + 1)[:, None]) * np.sqrt(2.0 / N_MELS)
    return (log_mel / 20.0 * np.log(10.0)) @ dct.T  # natural-log mel, DCT-II


def _cepstra(wav: np.ndarray, floor: float) -> np.ndarray:
    return mfcc(log_mel_db(mel(wav), floor))[:, 1:]


def dtw_mcd(a: np.ndarray, b: np.ndarray) -> float:
    """Mel-cepstral distortion (dB, as compare's) averaged along the dynamic-time-warping path between a and b."""
    floor = max(float(mel(a).max()), 1e-9) * 1e-4
    ca, cb = _cepstra(a, floor), _cepstra(b, floor)
    # |a - b|^2 = |a|^2 + |b|^2 - 2 a.b: an n x m matrix, never n x m x coefficients.
    sq = (ca ** 2).sum(axis=1)[:, None] + (cb ** 2).sum(axis=1)[None, :] - 2.0 * ca @ cb.T
    cost = np.sqrt(np.maximum(sq, 0.0))
    n, m = cost.shape
    acc = np.full((n + 1, m + 1), np.inf)
    steps = np.zeros((n + 1, m + 1))
    acc[0, 0] = 0.0
    for i in range(1, n + 1):
        for j in range(1, m + 1):
            k = min((acc[i - 1, j], 0), (acc[i - 1, j - 1], 1), (acc[i, j - 1], 2))
            prev = (i - 1, j) if k[1] == 0 else (i - 1, j - 1) if k[1] == 1 else (i, j - 1)
            acc[i, j] = cost[i - 1, j - 1] + k[0]
            steps[i, j] = steps[prev] + 1
    return float((10.0 / np.log(10.0)) * np.sqrt(2.0) * acc[n, m] / steps[n, m])


def compare(a: np.ndarray, b: np.ndarray) -> dict:
    n = min(len(a), len(b))
    if n <= N_FFT // 2:
        raise SystemExit(f"a take is too short to compare ({len(a)} and {len(b)} samples)")
    ma, mb = mel(a[:n]), mel(b[:n])
    # Floor both at 80 dB under the reference's peak, so silence (and 16-bit rounding in it) does not count.
    floor = max(float(ma.max()), 1e-9) * 1e-4
    la, lb = log_mel_db(ma, floor), log_mel_db(mb, floor)
    ca, cb = mfcc(la)[:, 1:], mfcc(lb)[:, 1:]
    mcd = (10.0 / np.log(10.0)) * np.sqrt(2.0) * np.mean(np.sqrt(np.sum((ca - cb) ** 2, axis=1)))
    return {
        "a_s": round(len(a) / SR, 3),
        "b_s": round(len(b) / SR, 3),
        "max_abs": float(np.max(np.abs(a[:n] - b[:n]))),
        "log_mel_l1_db": round(float(np.mean(np.abs(la - lb))), 4),
        "mcd_db": round(float(mcd), 4),
        "log_mel_corr": round(float(np.corrcoef(la.ravel(), lb.ravel())[0, 1]), 5),
    }


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("reference")
    ap.add_argument("candidate")
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--dtw", action="store_true", help="also the time-aligned distortion (slower)")
    args = ap.parse_args(argv)
    a, b = read(args.reference), read(args.candidate)
    res = compare(a, b)
    if args.dtw:
        res["dtw_mcd_db"] = round(dtw_mcd(a, b), 4)
    if args.json:
        print(json.dumps(res))
    else:
        for k, v in res.items():
            print(f"{k:>14}: {v}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

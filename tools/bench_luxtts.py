"""Time the kit's Python LuxTTS (server/kafkatts/luxtts.py) on one line, warm, and keep the audio.

    python tools/bench_luxtts.py --checkpoint <LuxTTS folder> [--device cpu|cuda:0] [--runs 5] "<text>" out.wav

Prints one JSON line: median and fastest latency, seconds of audio, real-time factor, load time, peak RSS
(and peak VRAM on CUDA). The Rust engine's counterpart is `lux-say --bench`; tools/compare_wavs.py
compares the two takes (same seed, 1234, on the CPU: the same noise).
"""

from __future__ import annotations

import argparse
import json
import os
import statistics
import sys
import time
from pathlib import Path

os.environ.setdefault("NUMBA_CACHE_DIR", str(Path.home() / ".cache" / "numba"))
ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "server"))


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--checkpoint", type=Path, required=True)
    ap.add_argument("--device", default="cpu")
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--ref-audio", type=Path, default=ROOT / "refs" / "kafka_ref_short.wav")
    ap.add_argument("--ref-text", type=Path, default=ROOT / "refs" / "kafka_ref_short.txt")
    ap.add_argument("text")
    ap.add_argument("out", type=Path)
    args = ap.parse_args(argv)

    import soundfile as sf
    import torch

    from kafkatts.luxtts import LuxTTSBackend

    backend = LuxTTSBackend(str(args.checkpoint), ref_audio=str(args.ref_audio),
                            ref_text=args.ref_text.read_text(encoding="utf-8").strip(), device=args.device,
                            stream=False)  # whole sentences, as the Rust engine it is compared with makes them
    t = time.perf_counter()
    backend.load()
    load_ms = (time.perf_counter() - t) * 1000
    backend.warm_up()
    takes: list = []
    ms = []
    for _ in range(max(1, args.runs)):
        t = time.perf_counter()
        backend.say(args.text, takes.append)
        ms.append((time.perf_counter() - t) * 1000)
    sf.write(str(args.out), takes[-1], 24000, subtype="PCM_16")
    audio_s = len(takes[-1]) / 24000
    res = {
        "engine": "python", "device": backend.name, "threads": torch.get_num_threads(), "runs": len(ms),
        "median_ms": round(statistics.median(ms), 1), "min_ms": round(min(ms), 1), "audio_s": round(audio_s, 3),
        "rtf": round(statistics.median(ms) / 1000 / audio_s, 3), "load_ms": round(load_ms),
    }
    try:
        import resource

        res["peak_rss_mb"] = round(resource.getrusage(resource.RUSAGE_SELF).ru_maxrss / 1024)
    except ImportError:  # Windows
        pass
    if torch.cuda.is_available() and args.device.startswith("cuda"):
        res["peak_vram_mb"] = round(torch.cuda.max_memory_allocated() / 2**20)
    print(json.dumps(res))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

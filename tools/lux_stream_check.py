"""LuxTTS clause streaming (`LuxStream`) against whole sentences, on the real model: speed and quality.

    python tools/lux_stream_check.py --checkpoint <LuxTTS folder> [--device cpu|cuda:0] --out <folder>

For each line it makes, with the kit's short reference clip (refs/kafka_ref_short.wav) and seed 1234:
- whole: the sentence in one piece, as with LuxStream off (first audio = total time);
- streamed: the first clause, then the rest, forced whatever the pacing says. It reports first audio, total
  time, and the gap the listener would hear mid-sentence if the rest is not ready when the first clause ends
  (0 when the machine is fast enough);
- what LuxStream itself picks on this machine (pacing on): "stream" or "whole";
- quality: the time-aligned mel-cepstral distortion (compare_wavs.dtw_mcd) of the streamed take against the
  whole one, beside that of two whole takes with different seeds. Streamed and whole draw different noise, so
  they are different takes in any case: a streamed take is as good as a whole one when its distance to the
  whole take is within the seeds' spread. Lines above it are listed to listen to.

Writes <out>/<n>-whole.wav, <n>-stream.wav and <n>-whole-seed2.wav, summary.json and summary.md.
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
sys.path.insert(0, str(ROOT / "tools"))

import numpy as np  # noqa: E402

LINES = [
    "Before you leave, take this map and show it to the guard at the eastern gate.",
    "The Horde will not forget this, champion; the Alliance will pay for what they did.",
    "Listen carefully: the gate opens at dawn, and it closes again at dusk.",
    "Kafka smiled — the plan was working, and nobody had noticed a thing.",
    "If you find the missing scout, bring her back to Orgrimmar before nightfall.",
    "We need wood, stone, iron, and a great deal of patience.",
    "Yes, of course, I will help you with that right away.",
    "The bridge was destroyed, so we will have to take the long way around the lake.",
    "Stay close to me; these woods are not as quiet as they seem.",
    "Shall we take a little walk together through the gardens?",
]


def take(backend, text: str, seed: int, mode: str) -> dict:
    """One line through backend._say, as the worker calls it. mode: "whole", "stream" (forced) or "policy"."""
    from kafkatts.pacing import Cancelled

    saved = (backend.stream, backend.stream_always, backend.seed)
    backend.stream = mode != "whole"
    backend.stream_always = mode == "stream"
    backend.seed = seed
    sent: list[tuple[float, np.ndarray]] = []
    t0 = time.perf_counter()
    try:
        stats = backend._say(text, lambda w: sent.append((time.perf_counter() - t0, w)), 1.0, 0.0, None, Cancelled)
    finally:
        backend.stream, backend.stream_always, backend.seed = saved
    total = time.perf_counter() - t0
    wav = np.concatenate([w for _, w in sent])
    gap = 0.0
    if len(sent) == 2:
        head_plays = len(sent[0][1]) / 24000
        gap = max(0.0, sent[1][0] - sent[0][0] - head_plays)
    return {"wav": wav, "first_s": sent[0][0], "total_s": total, "gap_s": gap, "clauses": stats["clauses"]}


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--checkpoint", type=Path, required=True)
    ap.add_argument("--device", default="cpu")
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--runs", type=int, default=2, help="timings are the best of this many runs")
    args = ap.parse_args(argv)

    import soundfile as sf

    from compare_wavs import dtw_mcd
    from kafkatts.luxtts import LuxTTSBackend

    refs = ROOT / "refs"
    backend = LuxTTSBackend(str(args.checkpoint), ref_audio=str(refs / "kafka_ref_short.wav"),
                            ref_text=(refs / "kafka_ref_short.txt").read_text(encoding="utf-8-sig").strip(),
                            device=args.device, stream=True)
    backend.load()
    backend.warm_up()
    args.out.mkdir(parents=True, exist_ok=True)
    rows = []
    for n, text in enumerate(LINES, 1):
        whole = min((take(backend, text, 1234, "whole") for _ in range(args.runs)), key=lambda r: r["total_s"])
        stream = min((take(backend, text, 1234, "stream") for _ in range(args.runs)), key=lambda r: r["total_s"])
        policy = take(backend, text, 1234, "policy")
        seed2 = take(backend, text, 4321, "whole")
        for name, r in (("whole", whole), ("stream", stream), ("whole-seed2", seed2)):
            sf.write(str(args.out / f"{n:02d}-{name}.wav"), r["wav"], 24000, subtype="PCM_16")
        row = {
            "n": n, "text": text, "split": stream["clauses"] == 2,
            "whole_ms": round(whole["total_s"] * 1000), "stream_first_ms": round(stream["first_s"] * 1000),
            "stream_total_ms": round(stream["total_s"] * 1000), "stream_gap_ms": round(stream["gap_s"] * 1000),
            "policy": "stream" if policy["clauses"] == 2 else "whole",
            "policy_first_ms": round(policy["first_s"] * 1000), "policy_gap_ms": round(policy["gap_s"] * 1000),
            "audio_s": round(len(whole["wav"]) / 24000, 2),
            "mcd_stream_vs_whole": round(dtw_mcd(whole["wav"], stream["wav"]), 2) if stream["clauses"] == 2 else 0.0,
            "mcd_seed_vs_seed": round(dtw_mcd(whole["wav"], seed2["wav"]), 2),
        }
        rows.append(row)
        print(json.dumps(row), flush=True)

    split = [r for r in rows if r["split"]]
    spread = max(r["mcd_seed_vs_seed"] for r in rows)
    summary = {
        "device": backend.name, "lines": len(rows), "split_lines": len(split),
        "median_first_whole_ms": statistics.median(r["whole_ms"] for r in split) if split else None,
        "median_first_stream_ms": statistics.median(r["stream_first_ms"] for r in split) if split else None,
        "median_total_whole_ms": statistics.median(r["whole_ms"] for r in split) if split else None,
        "median_total_stream_ms": statistics.median(r["stream_total_ms"] for r in split) if split else None,
        "lines_with_a_gap": [r["n"] for r in split if r["stream_gap_ms"] > 0],
        "policy_streams": [r["n"] for r in rows if r["policy"] == "stream"],
        "policy_gaps": [r["n"] for r in rows if r["policy_gap_ms"] > 0],
        "seed_spread_mcd": spread,
        "listen_to": [r["n"] for r in split if r["mcd_stream_vs_whole"] > spread],
        "rows": rows,
    }
    (args.out / "summary.json").write_text(json.dumps(summary, indent=1) + "\n", encoding="utf-8")
    lines = [f"LuxTTS clause streaming on {backend.name}, short clip, seed 1234 (best of {args.runs})", "",
             "Streamed: split at the first clause, forced. LuxStream: what the pacing picks on this machine.", "",
             "| # | whole | streamed: first audio | streamed: total | gap | LuxStream picks | its first audio | its gap "
             "| MCD stream/whole | MCD seed/seed |",
             "| --: | --: | --: | --: | --: | :-- | --: | --: | --: | --: |"]
    for r in rows:
        if r["split"]:
            lines.append(f"| {r['n']} | {r['whole_ms']} ms | {r['stream_first_ms']} ms | {r['stream_total_ms']} ms | "
                         f"{r['stream_gap_ms']} ms | {r['policy']} | {r['policy_first_ms']} ms | {r['policy_gap_ms']} ms | "
                         f"{r['mcd_stream_vs_whole']} | {r['mcd_seed_vs_seed']} |")
        else:
            lines.append(f"| {r['n']} | {r['whole_ms']} ms | (no clause split) | | | {r['policy']} | | | | "
                         f"{r['mcd_seed_vs_seed']} |")
    lines += ["", f"Listen to (stream/whole distance above the largest seed/seed one, {spread}): "
              f"{summary['listen_to'] or 'none'}"]
    (args.out / "summary.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(json.dumps({k: v for k, v in summary.items() if k != "rows"}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

"""`sovits-say --json` reports as a Markdown table, one column of numbers per report.

    python tools/sovits_table.py "Linux, fp32=a.json" "Linux, int8=b.json" ...

First audio is the wait until the first sentence can play; the real-time factor is the time spent over the length of
the audio, pauses included. Peak memory is the whole process's (Linux; `peak_rss_mb` may be added to a Windows report).
"""

from __future__ import annotations

import json
import sys
from pathlib import Path


def row(name: str, cells) -> str:
    return f"| {name} | " + " | ".join(cells) + " |"


def main() -> int:
    if len(sys.argv) < 2 or any("=" not in a for a in sys.argv[1:]):
        print(__doc__)
        return 2
    names, files = zip(*(a.rsplit("=", 1) for a in sys.argv[1:]))
    reports = [json.loads(Path(f).read_text(encoding="utf-8-sig")) for f in files]
    print("Each cell: first audio, whole line, real-time factor.\n")
    print(row("Line", names))
    print("| :-- |" + " :-- |" * len(names))
    for i, line in enumerate(reports[0]["lines"]):
        words = line["text"] if len(line["text"]) <= 60 else line["text"][:57] + "..."
        cells = [f"{x['first_audio_s']:.2f} s, {x['total_s']:.2f} s, {x['rtf']:.2f}" for x in (r["lines"][i] for r in reports)]
        print(row(f"{words} ({len(line['fragments'])})", cells))

    def total(report, key):
        return sum(x[key] for x in report["lines"])

    def seconds(report):
        return sum(f["audio_s"] for x in report["lines"] for f in x["fragments"])

    print(row("**All lines, real-time factor**", [f"**{total(r, 'total_s') / seconds(r):.2f}**" for r in reports]))
    per_token = [sum(x["decode_ms"] for x in r["lines"]) / sum(len(f["tokens"]) for x in r["lines"] for f in x["fragments"])
                 for r in reports]
    print(row("GPT, ms a token", [f"{v:.1f}" for v in per_token]))
    print(row("Decoder, share of the audio's length", [f"{total(r, 'vits_ms') / 1000 / seconds(r):.2f}" for r in reports]))
    print(row("Load", [f"{r['load_ms'] / 1000:.1f} s" for r in reports]))
    print(row("Peak memory", [f"{r['peak_rss_mb']:.0f} MB" if r["peak_rss_mb"] else "not measured" for r in reports]))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

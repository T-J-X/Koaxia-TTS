"""`sovits-say --json` reports as a Markdown table, one column of numbers per report.

    python tools/sovits_table.py "Linux, fp32=a.json" "Linux, int8=b.json" ...

First audio is the wait until the first sentence can play; the real-time factor is the time spent over the length of
the audio, pauses included. Peak memory is the whole process's. A line or a number a report has none of is a dash.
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
    longest = max((r.get("lines") or [] for r in reports), key=len)
    for i, line in enumerate(longest):
        words = line["text"] if len(line["text"]) <= 60 else line["text"][:57] + "..."
        cells = []
        for r in reports:
            x = (r.get("lines") or [])[i:i + 1]
            cells.append(f"{x[0]['first_audio_s']:.2f} s, {x[0]['total_s']:.2f} s, {x[0]['rtf']:.2f}" if x and x[0]["runs"] else "-")
        print(row(f"{words} ({len(line['fragments'])})", cells))

    def number(report, name, form="{:.2f}", part=None, scale=1):
        """A number of the report, or of its `all` part; with `part`, the middle or the slow end of a spread."""
        value = report.get(name, (report.get("all") or {}).get(name))
        value = value[part] if part and value else value
        return "-" if value is None else form.format(value * scale)

    def both(report, name, form):
        return f"{number(report, name, form, 'median')} / {number(report, name, form, 'p95')}"

    print(row("**All lines, real-time factor**", [f"**{number(r, 'cost_per_second_overall')}**" for r in reports]))
    print(row("First sound, middle / 95 of 100", [both(r, "first_audio_s", "{:.2f} s") for r in reports]))
    print(row("First sound of the first line after loading", [number(r, "first_line_after_load_s", "{:.2f} s") for r in reports]))
    print(row("A token of the GPT, middle / 95 of 100", [both(r, "token_ms", "{:.1f} ms") for r in reports]))
    print(row("Start of a line, middle / 95 of 100", [both(r, "start_of_line_ms", "{:.0f} ms") for r in reports]))
    print(row("Decoder, middle / 95 of 100", [both(r, "decoder_ms", "{:.0f} ms") for r in reports]))
    print(row("Decoder, share of the audio's length", [number(r, "decoder_per_second") for r in reports]))
    print(row("Load", [number(r, "load_ms", "{:.1f} s", scale=0.001) for r in reports]))
    print(row("Peak memory", [number(r, "peak_rss_mb", "{:.0f} MB") for r in reports]))
    print(row("Peak memory of the card", [number(r, "peak_card_mb", "{:.0f} MB") for r in reports]))
    print(row("Takes measured", [number(r, "takes", "{:.0f}") for r in reports]))
    print(row("Device", [" ".join(str(r[k]) for k in ("device", "card", "driver") if r.get(k)) or "-" for r in reports]))
    print(row("ONNX Runtime", [str(r.get("runtime_version") or "-") for r in reports]))
    for name, r in zip(names, reports):
        if r.get("error"):
            print(f"\n{name} failed: {r['error']}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

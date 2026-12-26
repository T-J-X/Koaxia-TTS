"""Private, blinded punctuation comparisons from public prosody renders only."""
from __future__ import annotations

import argparse
from collections import Counter, defaultdict
import csv
import json
from pathlib import Path
import random
import re
import secrets

import soundfile as sf

from blind import match
from measure import MODES, sha
from prepare import outside_checkout
from score import SUITES, checked_paths

STUDENT = {
    "word_ids": [], "pitch": ["--pitch-contrast"], "centered": ["--centered"],
    "contrast": ["--centered", "--pitch-contrast"], "energy_fir": ["--energy-fir"],
    "voiced_contour": ["--voiced-contour"],
}
V2 = set(MODES) - {"lux", "piper"}
TARGET = {"?": "question", "!": "exclamation"}
FIELDS = ["trial", "target", "choice_A_B_equally_neither", "issue_A_seconds", "issue_B_seconds", "notes"]
GUIDE = """Play both files for each trial at the same volume before marking your answer.
Which take sounds more like the target in ratings.csv?
Choose A or B for the clearer match, equally if both convey it equally well,
or neither if neither conveys it. Enter one choice for every trial.
For a click, cut, gap or other problem, enter its time in seconds from the
start of the relevant take. Add any details or further timestamps in notes.
Leave the trial and target columns as given. Save the completed CSV privately.
"""


def targets():
    lines = SUITES["prosody"].read_text(encoding="utf-8").splitlines()
    if len(lines) != 12:
        raise ValueError("expected six prosody pairs")
    marks = []
    for plain, marked in zip(lines[::2], lines[1::2], strict=True):
        if not plain.endswith(".") or not marked.endswith(("?", "!")) or plain[:-1] != marked[:-1]:
            raise ValueError("expected identical wording with different punctuation")
        marks.append(marked[-1])
    if Counter(marks) != {"?": 3, "!": 3}:
        raise ValueError("expected three questions and three exclamations")
    return marks


def source(folder):
    folder = outside_checkout(folder)
    names = ["report.json", *(f"line{i}.wav" for i in range(12))]
    if any((folder / name).is_symlink() or not (folder / name).is_file() for name in names):
        raise ValueError("expected local files from one complete render")
    paths = checked_paths(folder, "prosody", "line{}.wav", 0)
    report = folder / "report.json"
    meta = json.loads(report.read_bytes())
    mode = meta["mode"]
    if mode in STUDENT and meta.get("options") == STUDENT[mode] and "wav_sha256" in meta:
        identity = (meta.get("model_sha256"), meta.get("binary_sha256"))
        if not all(isinstance(d, str) and re.fullmatch("[0-9a-f]{64}", d) for d in identity):
            raise ValueError("render with the current student holdout harness")
        return f"student-{mode}", None, sha(report), paths, identity
    if (mode in V2 and "takes" in meta and meta.get("device") == "CPU"
            and type(meta.get("int8")) is bool and type(meta.get("seed")) is int
            and 0 <= meta["seed"] < 2**64 and type(meta.get("first_tokens")) is int
            and 8 <= meta["first_tokens"] <= 48):
        quant = "int8" if meta["int8"] else "fp32"
        suffix = "" if mode in ("sentence", "chunks", "split") else f"-first{meta['first_tokens']}"
        if meta.get("ramp", False):
            suffix += "-ramp"
        return f"v2-{mode}-{quant}{suffix}", meta["seed"], sha(report), paths, None
    raise ValueError("expected a student holdout or warm Rust V2 CPU prosody run")


def read(path):
    with sf.SoundFile(path) as audio:
        if (audio.channels != 1 or audio.samplerate != 24000 or audio.subtype != "PCM_16"
                or not 0 < len(audio) <= 60 * 24000):
            raise ValueError("expected short mono PCM16 at 24 kHz")
        return audio.read(dtype="float32")


def build(dest, folders):
    marks = targets()
    seed = secrets.randbits(128)
    rng = random.Random(seed)
    trials, seen = [], set()
    student_fit = None
    majority = rng.randrange(2)
    for folder in folders:
        system, voice_seed, report, paths, fit = source(folder)
        if fit is not None:
            if student_fit is not None and student_fit != fit:
                raise ValueError("compare one frozen student model and binary at a time")
            student_fit = fit
        identity = (system, None if voice_seed is None else voice_seed & 0xffffffff)
        if identity in seen:
            raise ValueError("repeated system and effective seed")
        seen.add(identity)
        # Three marked A and three marked B per input. Alternate which
        # intent has two A assignments, then shuffle within each intent.
        sides = {"?": list("AAB" if majority else "ABB"), "!": list("ABB" if majority else "AAB")}
        majority ^= 1
        for order in sides.values():
            rng.shuffle(order)
        for pair, mark in enumerate(marks):
            trial = dict(system=system, seed=voice_seed, report_sha256=report,
                         pair=pair, mark=mark, marked=sides[mark].pop())
            trials.append((trial, paths[2*pair:2*pair+2]))
    if not trials:
        raise ValueError("missing input folders")
    rng.shuffle(trials)
    dest = outside_checkout(dest)
    dest.mkdir(mode=0o700, parents=True)
    listen = dest / "listen"
    listen.mkdir(mode=0o700)
    pack = secrets.token_hex(8)
    key = {}
    with (listen / "ratings.csv").open("x", newline="", encoding="utf-8") as f:
        writer = csv.writer(f)
        writer.writerow(FIELDS)
        for number, (trial, paths) in enumerate(trials, 1):
            name = f"t{pack}-{number:03}"
            signals = match(*(read(p) for p in paths))
            if trial["marked"] == "A":
                signals = signals[::-1]
            for side, signal in zip("AB", signals, strict=True):
                path = listen / f"{name}-{side}.wav"
                sf.write(path, signal, 24000, subtype="PCM_16")
                trial[side] = dict(seconds=len(signal)/24000, sha256=sha(path))
            writer.writerow([name, TARGET[trial["mark"]], "", "", "", ""])
            key[name] = trial
    (listen / "instructions.txt").write_text(GUIDE, encoding="utf-8")
    (dest / "key.json").write_text(json.dumps(dict(pack=pack, shuffle_seed=seed, trials=key), indent=2),
                                   encoding="utf-8")


def tally(dest):
    """Score one completed human sheet. Never infer or fill a missing choice."""
    dest = outside_checkout(dest)
    listen = dest / "listen"
    if any(p.is_symlink() for p in (dest / "key.json", listen, listen / "ratings.csv")):
        raise ValueError("expected regular pack files")
    data = json.loads((dest / "key.json").read_bytes())
    key = data["trials"]
    if (not key or len(key) % 6 or not re.fullmatch("[a-f0-9]{16}", data["pack"])
            or set(key) != {f"t{data['pack']}-{i:03}" for i in range(1, len(key)+1)}):
        raise ValueError("incomplete pack")
    counts = defaultdict(Counter)
    remaining = set(key)
    with (listen / "ratings.csv").open(newline="", encoding="utf-8-sig") as f:
        reader = csv.reader(f)
        if next(reader, []) != FIELDS:
            raise ValueError("unexpected ratings header")
        for row in reader:
            if len(row) != len(FIELDS) or row[0] not in remaining:
                raise ValueError("unknown or repeated trial")
            name, target, choice, a, b, _ = row
            remaining.remove(name)
            trial = key[name]
            choice = choice.strip().lower()
            if (target != TARGET[trial["mark"]] or trial["marked"] not in ("A", "B")
                    or choice not in ("a", "b", "equally", "neither")):
                raise ValueError("missing choice, invalid choice or changed target")
            for side, stamp in zip("AB", (a, b), strict=True):
                path = listen / f"{name}-{side}.wav"
                if path.is_symlink() or sha(path) != trial[side]["sha256"]:
                    raise ValueError("changed listening file")
                if stamp.strip() and not 0 <= float(stamp) < trial[side]["seconds"]:
                    raise ValueError("issue time outside the take")
            votes = counts[trial["system"], trial["mark"]]
            if choice in ("equally", "neither"):
                votes[choice] += 1
            else:
                votes["correct" if choice.upper() == trial["marked"] else "incorrect"] += 1
    if remaining:
        raise ValueError("incomplete ratings")
    return [dict(system=system, mark=mark, trials=c.total(), correct=c["correct"], incorrect=c["incorrect"],
                 unclear=c["equally"] + c["neither"], equally=c["equally"], neither=c["neither"])
            for (system, mark), c in sorted(counts.items())]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    make = commands.add_parser("build")
    make.add_argument("dest", type=Path)
    make.add_argument("folders", type=Path, nargs="+")
    commands.add_parser("tally").add_argument("dest", type=Path)
    args = parser.parse_args()
    if args.command == "build":
        build(args.dest, args.folders)
    else:
        print(json.dumps(tally(args.dest), indent=2))

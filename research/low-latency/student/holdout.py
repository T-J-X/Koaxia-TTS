"""Render two extra public suites from one frozen model, with no fitting or tuning."""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys
import wave

from benchmark_student import CLOCK, RATE, take, worker
from experiment import digest, fresh, outside_checkout
from teacher import Teacher
from train import text_key, training_inputs

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from measure import SUITES, text_sha

ARMS = {"word_ids": (), "pitch": ("--pitch-contrast",), "centered": ("--centered",),
        "contrast": ("--centered", "--pitch-contrast")}


def check_fit(model, unigrams, lines):
    fit = json.loads(model.with_name("fit.json").read_bytes())
    if (fit["legacy_word_names"] or fit["sha256"] != digest(model)
            or not 12 <= fit["sentences"] <= 2000):
        raise ValueError("expected the corrected export and pinned vocabulary")
    _, prompts = training_inputs(unigrams, fit["sentences"])
    if text_sha(prompts) != fit["prompts_sha256"] or set(map(text_key, prompts)).intersection(map(text_key, lines)):
        raise ValueError("training prompts differ or overlap evaluation")


def save(dest, suite, takes, rate, source, options=()):
    folder = fresh(dest / suite / source)
    hashes = []
    if len(takes) != len(SUITES[suite]):
        raise ValueError("incomplete suite")
    for i, samples in enumerate(takes):
        path = folder / f"line{i}.wav"
        with wave.open(str(path), "wb") as w:
            w.setparams((1, 2, rate, 0, "NONE", ""))
            w.writeframes(samples)
        hashes.append(digest(path))
    report = dict(suite=suite, lines_sha256=text_sha(SUITES[suite]), mode=source, options=list(options),
                  wav_sha256=hashes)
    (folder / "report.json").write_text(json.dumps(report, indent=2), encoding="utf-8")


def render(binary, model, unigrams, dest):
    model = outside_checkout(model)
    suites = ("challenge", "prosody")
    check_fit(model, unigrams, [line for s in suites for line in SUITES[s]])
    dest = fresh(dest)
    teacher = Teacher()
    setup = dict(binary_sha256=digest(binary), model_sha256=digest(model))
    for suite in suites:
        lines = SUITES[suite]
        save(dest, suite, [teacher.say(line)[1].astype("<i2").tobytes() for line in lines], 16000, "teacher")
        sizes = None
        for name, flags in ARMS.items():
            with worker(binary, model, "stream", *flags) as proc:
                takes = [take(proc, (line + "\n").encode("ascii"), CLOCK())[0] for line in lines]
            lengths = list(map(len, takes))
            if sizes is not None and lengths != sizes:
                raise ValueError("prosody flags changed the sample counts")
            sizes = lengths
            save(dest, suite, takes, RATE, name, flags)
    (dest / "setup.json").write_text(json.dumps(setup, indent=2), encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("binary", "model", "unigrams", "dest"):
        parser.add_argument(arg, type=Path)
    render(**vars(parser.parse_args()))

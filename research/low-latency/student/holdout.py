"""Render public suites from one frozen model, with no fitting or tuning."""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import sys
import wave

from benchmark_student import CLOCK, RATE, RENDERERS, take, worker
from experiment import LINES, digest, fresh, outside_checkout
from teacher import Teacher
from train import text_key, training_inputs

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from measure import SUITES, text_sha

ARMS = {"word_ids": (), "pitch": ("--pitch-contrast",), "centered": ("--centered",),
        "contrast": ("--centered", "--pitch-contrast")}


def render_arms(extra):
    arms = ARMS.copy()
    for name in extra or ():
        if name in arms or name not in RENDERERS:
            raise ValueError("Unknown or repeated renderer")
        arms[name] = (RENDERERS[name],)
    return arms


def parity_teacher(model):
    """Reuse the exact teacher audio from training evaluation, including its noise sequence."""
    folder = model.parent
    meta = json.loads((folder / "audio.json").read_bytes())
    if (meta["model_sha256"] is not None or meta["lines_sha256"] != digest(LINES)
            or len(meta["wav_sha256"]) != len(SUITES["parity"])):
        raise ValueError("Expected the saved six-line teacher manifest")
    takes = []
    for i, expected in enumerate(meta["wav_sha256"], 1):
        path = (folder / f"teacher{i}.wav").resolve(strict=True)
        if path.parent != folder or digest(path) != expected:
            raise ValueError("Teacher audio differs from the saved manifest")
        with wave.open(str(path), "rb") as w:
            count = w.getnframes()
            if ((w.getnchannels(), w.getsampwidth(), w.getframerate()) != (1, 2, 16000)
                    or not 0 < count <= 60 * 16000):
                raise ValueError("Unexpected teacher audio format or length")
            pcm = w.readframes(count)
            if len(pcm) != count * 2:
                raise ValueError("Truncated teacher audio")
            takes.append(pcm)
    return takes


def check_fit(model, unigrams, lines):
    fit = json.loads(model.with_name("fit.json").read_bytes())
    if (fit["legacy_word_names"] or fit["sha256"] != digest(model)
            or not 12 <= fit["sentences"] <= 2000):
        raise ValueError("expected the corrected export and pinned vocabulary")
    _, prompts = training_inputs(unigrams, fit["sentences"])
    if text_sha(prompts) != fit["prompts_sha256"] or set(map(text_key, prompts)).intersection(map(text_key, lines)):
        raise ValueError("training prompts differ or overlap evaluation")


def save(dest, suite, takes, rate, source, options=(), *, identity=None):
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
    if identity is not None:
        report.update(identity)
    (folder / "report.json").write_text(json.dumps(report, indent=2), encoding="utf-8")


def render(binary, model, unigrams, dest, include_parity=False, extra=None):
    model = outside_checkout(model)
    suites = ("challenge", "prosody", "parity") if include_parity else ("challenge", "prosody")
    arms = render_arms(extra)
    check_fit(model, unigrams, [line for s in suites for line in SUITES[s]])
    saved = parity_teacher(model) if include_parity else None
    dest = fresh(dest)
    teacher = Teacher()
    identity = dict(binary_sha256=digest(binary), model_sha256=digest(model))
    setup = identity.copy()
    if include_parity or extra:
        setup.update(suites=suites, arms=arms)
    for suite in suites:
        lines = SUITES[suite]
        native = saved if suite == "parity" else [teacher.say(line)[1].astype("<i2").tobytes() for line in lines]
        save(dest, suite, native, 16000, "teacher")
        sizes = None
        for name, flags in arms.items():
            with worker(binary, model, "stream", *flags) as proc:
                takes = [take(proc, (line + "\n").encode("ascii"), CLOCK())[0] for line in lines]
            lengths = list(map(len, takes))
            if sizes is not None and lengths != sizes:
                raise ValueError("renderer changed the sample counts")
            sizes = lengths
            save(dest, suite, takes, RATE, name, flags, identity=identity)
    if digest(binary) != identity["binary_sha256"] or digest(model) != identity["model_sha256"]:
        raise ValueError("binary or student changed while rendering")
    (dest / "setup.json").write_text(json.dumps(setup, indent=2), encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("binary", "model", "unigrams", "dest"):
        parser.add_argument(arg, type=Path)
    parser.add_argument("--include-parity", action="store_true",
                        help="append the standard six lines using saved teacher controls")
    for name, flag in RENDERERS.items():
        parser.add_argument(flag, dest="extra", action="append_const", const=name,
                            help=f"add {name} as a separate arm with no other changes")
    render(**vars(parser.parse_args()))

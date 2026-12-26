"""Fixed-window blinded comparisons, using synthetic signals and no models."""
import hashlib
import json
import os
import random

import numpy as np
import pytest
import soundfile as sf

from blind import build, settings
from measure import LINES, sha, text_sha


def fingerprint(name):
    return hashlib.sha256(name.encode()).hexdigest()


def pair(root, seed=1234, rounds=1, mode="staged", quant="int8"):
    folders = []
    for arm in ("left", "right"):
        folder = root / f"{arm}-{seed}" / f"{mode}-0-0"
        folder.mkdir(parents=True)
        folders.append(folder)
        semantic = "t2s_int8.onnx" if quant == "int8" else "t2s.onnx"
        inputs = (semantic, "vits.onnx", "voice.json", "sovits-onnx.json", "speaker", "language", "acoustic", "binary")
        hashes = {k: fingerprint(k) for k in inputs}
        hashes["wave"] = fingerprint(arm)
        shared = dict(threads=3, seed=seed, lines_sha256=text_sha(LINES), suite="parity")
        setup = dict(shared, modes=[mode], hashes=hashes, first=8, quant=quant, cold=False,
                     rounds=rounds, blocks=1, affinity=[0, 2, 4], lines=len(LINES))
        (folder.parent / "setup.json").write_text(json.dumps(setup))
        takes = []
        for i in range(len(LINES)):
            path = folder / f"line{i}.wav"
            sf.write(path, np.full(960, 0.2 if arm == "left" else -0.2), 24000)
            takes.append(dict(line=i, tokens=16, sentences=1, tokens_sha256=fingerprint(f"{seed}-{i}"),
                              samples=960, chunks=[480, 480], initial=dict(codes=12), wav_sha256=sha(path),
                              arrivals=[[10 if arm == "left" else 20, 480], [40, 480]]))
        report = dict(shared, mode=mode, device="CPU", first_tokens=8, int8=quant == "int8", ort="1.32.0",
                      takes=[dict(t, round=r) for r in range(rounds+1) for t in takes])
        (folder / "report.json").write_text(json.dumps(report))
    return folders


def change(path, edit):
    data = json.loads(path.read_bytes())
    edit(data)
    path.write_text(json.dumps(data))


@pytest.mark.parametrize("mode,quant", [("staged", "int8"), ("pipeline", "fp32")])
def test_layout_fixed_settings_allow_different_rounds_and_protect_key(tmp_path, mode, quant):
    pairs = [pair(tmp_path, seed, 20 if seed == 1234 else 1, mode, quant) for seed in range(1234, 1237)]
    dest = tmp_path / "private"
    build(dest, pairs, random.Random(12), layout=True)
    key = json.loads((dest / "key.json").read_text())
    if os.name == "posix":
        assert (dest / "key.json").stat().st_mode & 0o077 == 0
    assert key["candidate"][:3] == ["layout", mode, quant]
    assert key["candidate"][-2:] == [fingerprint("left"), fingerprint("right")]
    assert len(key["key"]) == 18
    files = {f.name for f in (dest / "listen").iterdir()}
    assert files == {"ratings.csv"} | {f"{n:02}-{side}.wav" for n in range(1, 19) for side in "AB"}
    ratings = (dest / "listen/ratings.csv").read_text()
    assert "baseline" not in ratings and fingerprint("left") not in ratings
    for seed in range(1234, 1237):
        assert sum(t["seed"] == seed and t["baseline"] == "A" for t in key["key"]) == 3
    for trial in key["key"]:
        signal, rate = sf.read(dest / "listen" / f"{trial['trial']:02}-{trial['baseline']}.wav")
        assert rate == 24000 and len(signal) == 960 and signal[0] > 0


@pytest.mark.parametrize("section,key,value", [
    ("report", "mode", "adaptive"), ("report", "device", "GPU"), ("report", "threads", 2),
    ("report", "int8", False), ("report", "first_tokens", 9), ("report", "seed", 1235),
    ("report", "ort", "1.31.0"), ("report", "lines_sha256", fingerprint("other")),
    ("setup", "affinity", [0, 1, 2]), ("setup", "cold", True), ("setup", "rounds", 2),
    ("setup", "quant", "fp32"), ("setup", "seed", 42), ("setup", "first", 9),
    ("hashes", "binary", fingerprint("other")), ("hashes", "acoustic", fingerprint("other")),
    ("hashes", "wave", "invalid"), ("hashes", "wave", fingerprint("left")),
    ("hashes", "wave", fingerprint("speaker")), ("hashes", "speaker", None),
    ("take", "tokens", 18), ("take", "sentences", 2), ("take", "tokens_sha256", fingerprint("other")),
    ("take", "initial", {"codes": 13}), ("take", "samples", 959), ("take", "chunks", [500, 460]),
    ("take", "arrivals", [[20, 400], [40, 560]]), ("take", "line", 1),
])
def test_layout_rejects_unpaired_runs(tmp_path, section, key, value):
    folders = pair(tmp_path)
    reports = [json.loads((p / "report.json").read_bytes()) for p in folders]
    if section in ("report", "take"):
        target = reports[1] if section == "report" else reports[1]["takes"][0]
        target[key] = value
    else:
        change(folders[1].parent / "setup.json",
               lambda data: (data["hashes"] if section == "hashes" else data).update({key: value}))
    with pytest.raises(ValueError):
        settings(reports, "parity", False, folders)


@pytest.mark.parametrize("fault", ["swapped", "runtime", "inputs", "wave", "late_take", "wrong_length"])
def test_validate_all_seeds_and_takes_before_writing(tmp_path, fault):
    pairs = [pair(tmp_path, seed, rounds=2) for seed in range(1234, 1237)]
    folders = pairs[-1]
    if fault == "swapped":
        folders.reverse()
    elif fault == "runtime":
        for folder in folders:
            change(folder / "report.json", lambda r: r.update(ort="different"))
    elif fault == "inputs":
        for folder in folders:
            change(folder.parent / "setup.json", lambda s: s["hashes"].update(language=fingerprint("changed")))
    elif fault == "wave":
        change(folders[1].parent / "setup.json", lambda s: s["hashes"].update(wave=fingerprint("third")))
    elif fault == "late_take":
        change(folders[1] / "report.json", lambda r: r["takes"][-1].update(chunks=[300, 660]))
    else:
        path = folders[0] / "line0.wav"
        sf.write(path, np.ones(480), 24000)
        change(folders[0] / "report.json", lambda r: r["takes"][len(LINES)].update(wav_sha256=sha(path)))
    dest = tmp_path / "failed"
    with pytest.raises(ValueError):
        build(dest, pairs, random.Random(0), layout=True)
    assert not dest.exists()


def test_layout_is_explicit_and_excludes_replay(tmp_path):
    folders = pair(tmp_path)
    with pytest.raises(ValueError, match="sentence"):
        build(tmp_path / "default", [folders], random.Random(0))
    with pytest.raises(ValueError, match="either replay or layout"):
        build(tmp_path / "both", [folders], random.Random(0), replay=True, layout=True)
    (folders[1].parent / "setup.json").unlink()
    with pytest.raises(ValueError, match="missing"):
        build(tmp_path / "missing", [folders], random.Random(0), layout=True)

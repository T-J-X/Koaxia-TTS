"""Only generated test signals and fixture responses. No speech or listeners."""
from collections import Counter
import csv
import json

import numpy as np
import pytest
import soundfile as sf

import intent
from measure import text_sha


def fixture(folder, mode="word_ids", seed=1234):
    folder.mkdir()
    hashes = []
    for i in range(12):
        path = folder / f"line{i}.wav"
        signal = np.random.default_rng(i).normal(0, 0.1, 1440 + i)
        sf.write(path, signal, 24000, subtype="PCM_16")
        hashes.append(intent.sha(path))
    lines = intent.SUITES["prosody"].read_text(encoding="utf-8").splitlines()
    meta = dict(suite="prosody", lines_sha256=text_sha(lines), mode=mode)
    if mode in intent.STUDENT:
        meta.update(options=intent.STUDENT[mode], wav_sha256=hashes,
                    model_sha256="a"*64, binary_sha256="b"*64)
    else:
        meta.update(device="CPU", int8=False, first_tokens=8, seed=seed,
                    takes=[dict(round=1, line=i, wav_sha256=h) for i, h in enumerate(hashes)])
    (folder / "report.json").write_text(json.dumps(meta), encoding="utf-8")
    return folder


def write_sheet(pack, rows):
    with (pack / "listen/ratings.csv").open("w", newline="", encoding="utf-8") as out:
        csv.writer(out).writerows([intent.FIELDS, *rows])


def test_balanced_and_blinded_per_input(tmp_path):
    pack = tmp_path / "pack"
    intent.build(pack, [fixture(tmp_path / "a"), fixture(tmp_path / "b", "pipeline")])
    key = json.loads((pack / "key.json").read_bytes())["trials"]
    listen = pack / "listen"
    assert len(key) == 12 and len(list(listen.glob("*.wav"))) == 24
    assert not (listen / "key.json").exists()
    with (listen / "ratings.csv").open(newline="", encoding="utf-8") as f:
        header, *rows = csv.reader(f)
    assert header == intent.FIELDS
    assert rows == [[name, intent.TARGET[t["mark"]], "", "", "", ""] for name, t in key.items()]
    for system in ("student-word_ids", "v2-pipeline-fp32-first8"):
        trials = [t for t in key.values() if t["system"] == system]
        assert Counter(t["marked"] for t in trials) == {"A": 3, "B": 3}
        assert sorted(t["pair"] for t in trials) == list(range(6))
        for mark in "?!":
            assert {t["marked"] for t in trials if t["mark"] == mark} == {"A", "B"}
    for name, t in key.items():
        for side in "AB":
            path = listen / f"{name}-{side}.wav"
            assert sf.info(path).frames == 1440 + 2*t["pair"] + int(side == t["marked"])
            assert intent.sha(path) == t[side]["sha256"]
    with pytest.raises(ValueError, match="missing choice"):
        intent.tally(pack)


def test_tally_validates_the_complete_sheet_and_files(tmp_path):
    pack = tmp_path / "pack"
    intent.build(pack, [fixture(tmp_path / "a", "voiced_contour")])
    key = json.loads((pack / "key.json").read_bytes())["trials"]
    rows = []
    for name, t in key.items():
        side = t["marked"]
        other = "B" if side == "A" else "A"
        answer = [side, other, "equally" if t["mark"] == "?" else "neither"][t["pair"] % 3]
        rows.append([name, intent.TARGET[t["mark"]], answer, "0.01", "", ""])
    write_sheet(pack, rows[::-1])
    groups = intent.tally(pack)
    assert len(groups) == 2
    for group in groups:
        assert group["trials"] == 3
        assert group["correct"] == group["incorrect"] == group["unclear"] == 1
        assert group["equally"] == int(group["mark"] == "?")
        assert group["neither"] == int(group["mark"] == "!")
    for bad in (rows[:-1], rows + rows[:1]):
        write_sheet(pack, bad)
        with pytest.raises(ValueError):
            intent.tally(pack)
    for col, value in ((0, "unknown"), (1, "other"), (2, "maybe"), (3, "nan"), (4, "8")):
        changed = rows[0].copy()
        changed[col] = value
        write_sheet(pack, [changed, *rows[1:]])
        with pytest.raises(ValueError):
            intent.tally(pack)
    write_sheet(pack, rows)
    (pack / "listen" / f"{rows[0][0]}-A.wav").write_bytes(b"changed")
    with pytest.raises(ValueError, match="changed listening"):
        intent.tally(pack)


def test_refuse_repeated_effective_seed_or_wrong_hash(tmp_path):
    a = fixture(tmp_path / "a", "staged")
    b = fixture(tmp_path / "b", "staged", 1234 + 2**32)
    with pytest.raises(ValueError, match="repeated system"):
        intent.build(tmp_path / "pack", [a, b])
    (a / "line0.wav").write_bytes(b"modified")
    with pytest.raises(ValueError, match="renderer report"):
        intent.build(tmp_path / "pack", [a])


def test_student_model_and_binary_must_match(tmp_path):
    a = fixture(tmp_path / "a")
    b = fixture(tmp_path / "b", "voiced_contour")
    report = b / "report.json"
    original = json.loads(report.read_bytes())
    for field in ("model_sha256", "binary_sha256"):
        report.write_text(json.dumps({**original, field: "c"*64}), encoding="utf-8")
        with pytest.raises(ValueError, match="frozen student"):
            intent.build(tmp_path / "pack", [a, b])

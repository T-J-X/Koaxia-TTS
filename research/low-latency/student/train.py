"""Train and evaluate a small CPU speech student. All generated data stays outside checkouts."""

import argparse
import hashlib
import json
import random
import re
import string
from pathlib import Path

import numpy as np
from scipy.io import wavfile
from scipy.ndimage import gaussian_filter1d

from experiment import LINES, audio_manifest, fresh
from teacher import Teacher


WORDS_SHA = "fd27e15b83ee7a55d8e17731a397eb4d389cbe2afd1c26afcba8ee2634c0a6d5"
PHONES = "pau aa ae ah ao aw ax ay b ch d dh eh er ey f g hh ih iy jh k l m n ng ow oy p r s sh t th uh uw v w y z zh".split()
VOWELS = set("aa ae ah ao aw ax ay eh er ey ih iy ow oy uh uw".split())
ANCHORS, CEPSTRA, WIDTH = 6, 32, 128
MAGIC = b"SSTUD002"
SEED = 1234


def phrases(words, count):
    """Fixed synthetic grammar mixed with random common words for phonetic coverage."""
    rng = random.Random(SEED)
    subjects = "mage smith guard ranger hunter cook knight traveler wizard captain scout chief queen miner merchant".split()
    adj = "new first tall red bright short lazy cold thin strong busy old gold soft eager tiny sharp thick brave magic".split()
    nouns = "book wand boots jewel potion torch bow drum bell key bag sword shield chest coin watch map letter axe".split()
    verbs = "use find hold save see check move bring catch choose grab buy lose throw sell keep win change carry".split()
    places = "dock tower hall camp river peak shore cave path village shop forest road bridge church mountain ship".split()
    templates = [
        "Can you {v} the {a} {n} near the {p}?",
        "I saw a {a} {s} and a {b} {x} at the {p}.",
        "Please {v} your {a} {n}, then {w} my {b} {x}.",
        "We might need a {s} with a {a} {n} for this.",
        "When will the {s} {v} the last {n}?",
        "Look out, there is another {s} behind that {p}!",
        "Do they really want to {v} a {b} {x} now?",
        "She should {v} all the things they left by the {p}.",
        "If a {s} can {v} this {n}, so can I.",
        "He would love to {v} these {a} things too!",
        "The {s} knows how to {v} it without any help.",
        "You have to {v} a {n} before we leave the {p}.",
    ]
    choose = rng.choice
    common = words[:8000]
    for i in range(count):
        if i % 3 == 0:
            yield " ".join(choose(common) for _ in range(9)) + choose(".!?")
        else:
            yield choose(templates).format(s=choose(subjects), v=choose(verbs), w=choose(verbs), a=choose(adj),
                                           b=choose(adj), n=choose(nouns), x=choose(nouns), p=choose(places))


def training_inputs(unigrams, count):
    data = unigrams.read_bytes()
    if hashlib.sha256(data).hexdigest() != WORDS_SHA:
        raise ValueError("Unrecognized unigram table")
    words = [row.split("\t")[0] for row in data.decode().splitlines()]
    words = [word for word in words if re.fullmatch("[a-z]{1,32}", word)]
    return words, list(phrases(words, count))


def text_key(text):
    """Normalize sentence case, whitespace and punctuation for the overlap check."""
    return tuple(re.findall("[a-z0-9]+", text.lower()))


def missed_edges(labels):
    """Count word transitions and distinct phone rows lost when using spelling."""
    boundaries, affected = 0, set()
    for i, (a, b) in enumerate(zip(labels, labels[1:])):
        if a.word_id != b.word_id and a.spelling == b.spelling and a.phone != "pau" and b.phone != "pau":
            boundaries += 1
            affected.update((i, i + 1))
    return boundaries, len(affected)


def examples(labels, pcm, pitch, *, legacy_word_names=False):
    # The network gets a local phone triplet and its place in the phrase.
    # It receives no teacher audio or alignments during inference.
    phones, ends, word_ids, stress, names = zip(*labels)
    ids = np.array([PHONES.index(p) for p in phones])
    centers = np.flatnonzero(ids)
    if not len(centers) or ids[0] != 0 or ids[-1] != 0 or not np.isfinite(pitch).all() or not (pitch > 0).any():
        raise ValueError("Unexpected phone alignment")
    one_hot = np.eye(len(PHONES))[ids]
    left, right = centers - 1, centers + 1
    stressed = np.array([p in VOWELS and s for p, s in zip(phones, stress)])
    words = np.asarray(names if legacy_word_names else word_ids)
    position = np.arange(len(ids))
    start_pause = np.maximum.accumulate(np.where(ids == 0, position, 0))[centers]
    end_pause = np.minimum.accumulate(np.where(ids == 0, position, len(ids))[::-1])[::-1][centers]
    pos = centers - start_pause
    left_edge = np.maximum(0, 1 - pos / 8)
    right_edge = np.maximum(0, 1 - (end_pause - centers) / 8)
    progress = pos / (end_pause - start_pause)
    x = np.column_stack([one_hot[left], 2 * one_hot[centers], one_hot[right],
                         stressed[left], stressed[centers], stressed[right],
                         words[left] != words[centers], words[right] != words[centers],
                         left_edge, right_edge, progress])
    start = np.array(ends)[left]
    duration = np.array(ends)[centers] - start
    if not np.isfinite(duration).all() or np.any(duration <= 0):
        raise ValueError("Invalid teacher phone timing")
    times = start[:, None] + duration[:, None] * (np.arange(ANCHORS) + .5) / ANCHORS
    times = times.reshape(-1)
    grid = np.arange(len(pitch)) * .005
    voiced = pitch > 0
    f0 = np.interp(times, grid[voiced], pitch[voiced])
    periodicity = np.interp(times, grid, voiced.astype(float))
    # A short-time power envelope sampled every 125 Hz. Smooth over harmonics
    # before taking logs. The low real cepstrum gives a compact filter target.
    window = np.hanning(320)
    offset = np.rint(times * 16000).astype(int)
    frames = np.pad(pcm / 32768, 160)[offset[:, None] + np.arange(320)]
    power = np.abs(np.fft.rfft(frames * window, 512)) ** 2 / np.sum(window ** 2)
    power = gaussian_filter1d(power, 3, axis=1)[:, ::4]
    cep = np.fft.irfft(.5 * np.log(power + 1e-10))[:, :CEPSTRA]
    targets = np.column_stack([np.log(f0), periodicity, cep])
    y = np.column_stack([np.log(duration), targets.reshape(len(centers), -1)])
    return x.astype("f"), y.astype("f")


def collect(teacher, prompts, *, legacy_word_names, wave_out=None):
    """Collect each utterance once and audit the labels used for this exact fit."""
    sequences, batch = set(), []
    samples = affected = transitions = changed = 0
    for i, text in enumerate(prompts, 1):
        labels, pcm, pitch = teacher.say(text)
        samples += len(pcm)
        boundaries, rows = missed_edges(labels)
        affected += rows
        transitions += boundaries
        changed += int(boundaries > 0)
        sequences.add(tuple(label.phone for label in labels if label.phone != "pau"))
        batch.append(examples(labels, pcm, pitch, legacy_word_names=legacy_word_names))
        if wave_out is not None:
            wavfile.write(wave_out / f"teacher{i}.wav", 16000, pcm)
    audit = dict(missed_spelling_boundaries=transitions, affected_phone_rows=affected, affected_prompts=changed)
    x, y = map(np.concatenate, zip(*batch))
    return x, y, samples / 16000, sequences, audit


def train(x, y, epochs):
    from sklearn.neural_network import MLPRegressor

    # Give timing and voicing enough weight alongside 192 spectral targets.
    mean = y.mean(0)
    scale = y.std(0).clip(.0001)
    scale[0] /= 3
    scale[1:].reshape(ANCHORS, -1)[:, :2] /= 2
    net = MLPRegressor(hidden_layer_sizes=(WIDTH, WIDTH), batch_size=256, learning_rate_init=.003,
                       n_iter_no_change=epochs, random_state=np.random.RandomState(SEED))
    target = (y - mean) / scale
    for _ in range(epochs):
        net.partial_fit(x, target)
    # Fold the inverse normalisation into the last projection for inference.
    net.coefs_[-1] *= scale
    net.intercepts_[-1] = net.intercepts_[-1] * scale + mean
    return net


def report(target, prediction):
    dur = np.abs(np.exp(target[:, 0]) - np.exp(prediction[:, 0]))
    a = target[:, 1:].reshape(-1, 2 + CEPSTRA)
    b = prediction[:, 1:].reshape(-1, 2 + CEPSTRA)
    voiced = a[:, 1] >= .5
    pitch = np.abs((a[voiced, 0] - b[voiced, 0]) * 12 / np.log(2))
    db = 20 / np.log(10) * np.fft.rfft(a[:, 2:] - b[:, 2:], 128).real
    db = 2 * db - 20 / np.log(10) * (a[:, 2] - b[:, 2])[:, None]
    return dict(duration_mae_ms=float(1000 * dur.mean()), voiced_pitch_mae_semitones=float(pitch.mean()),
                voicing_accuracy=float((voiced == (b[:, 1] >= .5)).mean()),
                spectral_rmse_db=float(np.sqrt(np.mean(db ** 2))))


def dictionary(teacher, words):
    vocab = set(words[:150000]) | set(string.ascii_lowercase)
    # One-byte ids. Bit 7 marks stress, zero is reserved for pauses.
    contractions = {}
    subjects = "i you he she we they it"
    for suffix, sound, stems in [("'d", "d", subjects), ("'ll", "l", subjects), ("'ve", "v", "i you we they"),
                                 ("'re", "r", "you we they"), ("'m", "m", "i"), ("'s", "z", "he she"),
                                 ("'s", "s", "it")]:
        for stem in stems.split():
            contractions[stem + suffix] = teacher.pronounce(stem) + [sound]
    for word in sorted(vocab | contractions.keys()):
        raw = contractions.get(word) or teacher.pronounce(word)
        if not raw or len(raw) > 64:
            continue
        ids = bytes(PHONES.index(p.rstrip("012")) | (128 if p.endswith("1") else 0) for p in raw)
        yield word.encode("ascii") + b"\0" + ids + b"\xff"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("unigrams", type=Path, help="wordsegment 1.3.1 unigrams.txt")
    parser.add_argument("out", type=Path)
    parser.add_argument("--count", type=int, default=720)
    parser.add_argument("--epochs", type=int, default=60)
    parser.add_argument("--legacy-word-names", action="store_true",
                        help="reproduce the original fit that inferred word boundaries from spelling")
    args = parser.parse_args()
    if not 12 <= args.count <= 2000 or not 1 <= args.epochs <= 100:
        parser.error("use 12–2000 utterances and 1–100 epochs")
    words, prompts = training_inputs(args.unigrams, args.count)
    dest = fresh(args.out)
    teacher = Teacher()
    held_out = LINES.read_text(encoding="utf-8").splitlines()
    normalized = set(map(text_key, prompts))
    text_overlap = normalized.intersection(map(text_key, held_out))
    if text_overlap:
        raise ValueError("Training and evaluation text overlap")
    x, y, seconds, sequences, train_audit = collect(teacher, prompts, legacy_word_names=args.legacy_word_names)
    print(f"Training on {len(x)} phones from {seconds:.2f} s", flush=True)
    model = train(x, y, args.epochs)
    out = dest / "student.bin"
    vocab = set()
    with out.open("xb") as stream:
        stream.write(MAGIC)
        for weights, bias in zip(model.coefs_, model.intercepts_):
            for tensor in (weights, bias):
                if not np.isfinite(tensor).all() or np.max(np.abs(tensor)) > 128:
                    raise ValueError("Invalid learned coefficients")
            stream.write(weights.astype("<f4").tobytes())
            stream.write(bias.astype("<f4").tobytes())
        network_bytes = stream.tell() - len(MAGIC)
        for row in dictionary(teacher, words):
            vocab.add(row.split(b"\0", 1)[0].decode("ascii"))
            stream.write(row)
    # Synthetic training rows, no held-out utterance data. The ignored Rust
    # parity test checks all 205 outputs for each of 64 contexts.
    probe = np.column_stack([x[:64], model.predict(x[:64])])
    (dest / "probe.f32").write_bytes(probe.astype("<f4").tobytes())

    test_x, test_y, _, test_sequences, test_audit = collect(
        teacher, held_out, legacy_word_names=args.legacy_word_names, wave_out=dest)
    phone_overlap = sequences.intersection(test_sequences)
    if phone_overlap:
        raise ValueError("Training and evaluation phone sequences overlap")
    audio_manifest(dest)
    baseline = np.broadcast_to(y.mean(0), test_y.shape)
    ids = x[:, len(PHONES):2 * len(PHONES)].argmax(1)
    test_ids = test_x[:, len(PHONES):2 * len(PHONES)].argmax(1)
    by_phone = baseline.copy()
    for phone in np.unique(ids):
        by_phone[test_ids == phone] = y[ids == phone].mean(0)
    tokens = re.findall("[a-z]+(?:'[a-z]+)?", " ".join(held_out).lower())
    info = out.read_bytes()
    metrics = dict(sentences=args.count, seconds=seconds, phones=len(x), epochs=args.epochs,
                   legacy_word_names=args.legacy_word_names, unique_prompts=len(set(prompts)),
                   unique_normalized=len(normalized), normalized_overlap=len(text_overlap),
                   full_phone_overlap=len(phone_overlap), training_audit=train_audit, evaluation_audit=test_audit,
                   prompts_sha256=hashlib.sha256("\n".join(prompts).encode("ascii")).hexdigest(),
                   network_bytes=network_bytes, file_bytes=len(info), entries=len(vocab), holdout_phones=len(test_x),
                   holdout_words=len(tokens), missing_words=sum(t not in vocab for t in tokens),
                   student=report(test_y, model.predict(test_x)),
                   mean_baseline=report(test_y, baseline), phone_baseline=report(test_y, by_phone),
                   network_sha256=hashlib.sha256(info[len(MAGIC):len(MAGIC) + network_bytes]).hexdigest(),
                   sha256=hashlib.sha256(info).hexdigest())
    print(json.dumps(metrics, indent=2))
    (dest / "fit.json").write_text(json.dumps(metrics, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()

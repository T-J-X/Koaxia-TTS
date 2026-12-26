# A small synthetic speech student

This is a separate acoustic model and vocoder for a CPU timing experiment. Its voice comes from generated
English speech. There is no speaker encoder, Kafka conditioning, voice cloning or integration with the app.
The three modes differ in when the worker releases its PCM. The baseline withholds the whole line
until synthesis finishes. The streaming path delivers each 20 ms frame as it becomes available. A third
mode sends the first frame immediately, then groups up to four frames per write. All three paths use
the same trained network, oscillator, noise sequence, filter and framing code.

**The complete inference path is Rust.** Text processing, acoustic prediction, pitch control,
filtering and PCM delivery use only the standard library. Python handles synthetic data preparation,
training, export, tests, timing and listening packs. Only build-side preparation and the separate
teacher control call the installed Flite libraries. This experiment adds no C or C# source and
requires no interpreter, Flite library or model service for Rust inference.

## What runs

These details are from the implementation [code].

1. The Rust child reads an ASCII line. It looks up each word in a compact, sorted pronunciation table built
   from the first 150,000 eligible unigrams, letters and a few common contractions. Digits are spoken
   separately. Unknown words are spelled letter by letter. The table has one reading per word and does
   not resolve homographs. The front end sees a complete line and plans phrase positions before synthesis.
2. A feed-forward network predicts a phone at a time. Inputs are three phone ids, vowel stress flags, word
   edges, distance to the phrase edges and progress within it. Two 128-unit ReLU layers feed 205 linear
   outputs covering log duration and six sets of log pitch, voicing and 32 real cepstral coefficients.
   The learned acoustic model has **59,853 FP32 parameters** [code], independent of the pronunciation table.
3. The vocoder expands the log envelope into 65 frequency bins and a symmetric 191-tap filter at 24 kHz.
   A continuous phase accumulator drives fractional pulses, mixed with deterministic noise according to
   predicted voicing. Pitch, voicing and filter coefficients interpolate between anchors. The oscillator
   and FIR history persist across frames. Punctuation also applies a small hand-written pitch contour
   over up to five final phones. A fixed gain leaves headroom without waiting for a line peak.
4. The process accepts another line after each reply. Its only output is mono PCM16 at 24 kHz in the
   [existing frame format](../../../app/core/src/server/frames.rs), with a zero-length end marker.
   The input protocol is experimental. A stalled reader blocks writes once the pipe fills. A broken
   pipe stops rendering on the next write. The grouped writer can produce up to four more frames
   before detecting it. There is no supervisor, control socket or independent cancellation channel.
   A bad request ends the process with an error. Limits [code] are 1,024 input bytes including
   the newline, 512 plan entries before the final sentinel and 8 MiB for the model file.

## Training and data

The build uses the installed [Debian Flite 2.2-7 libraries](https://packages.debian.org/trixie/libflite1)
on Linux amd64. The [upstream terms](https://github.com/festvox/flite/blob/master/COPYING)
permit use and modification subject to notice and attribution conditions. The synthetic teacher uses the
included US English SLT voice. The [CMU ARCTIC paper](https://www.isca-archive.org/ssw_2004/kominek04b_ssw.pdf)
describes the source corpus and use terms. The build only reads generated samples, labels, pitch tracks
and dictionary pronunciations. It downloads no recordings. The vocabulary comes from the
[WordSegment 1.3.1 unigram file](https://pypi.org/project/wordsegment/1.3.1/), also used by the SoVITS export.
The package is Apache-2.0 and describes the underlying corpus separately. No trained files, audio, dictionary
or third-party libraries ship here. Review all applicable notices and data terms before any distribution.

Only training, the live label test and the optional timing control use the teacher. The builder verifies SHA-256
for the vocabulary and all four Flite libraries before using their C ABI. It generates 720 prompts
from a fixed grammar and random common words, seeded at 1234 [code]. It checks for overlap with
the [six test lines](../../../app/sovits/tests/data/lines.txt) by whole lowercased alphanumeric
token sequence and by whole phone sequence after dropping pauses. Repeated training prompts
retain their original frequency so that the control and corrected fit see the same targets.
Training uses phone alignments for targets and a 20 ms analysis window. The model predicts pitch even
at unvoiced anchors using interpolated targets, with voicing as a separate output. Training stops after
60 passes, on one CPU thread. The Rust executable has no external crate or Python dependency.

The original fit compared adjacent word spellings to find boundaries. That misses the break in
`ebook ebook` and can merge adjacent letters after text expansion. The builder now assigns a
small integer to each word item within an utterance. No pointers escape into the labels. Use
`--legacy-word-names` to reproduce the original experiment. Both fits record the number of missed
edges, distinct affected phone rows and affected prompts in `fit.json`.

## Reproduce on Linux

Use a disposable Python 3.12 environment with NumPy 2.3.5, SciPy 1.17.0, scikit-learn 1.8.0
and WordSegment 1.3.1. The Flite libraries must match the pinned amd64 build. Run from this directory.
Set `OUT` to a scratch directory outside any checkout. Each output directory must be new.
The first command block reproduces the original spelling-based fit and transport comparisons.
The corrected fit and prosody comparison follow below.

```sh
export OPENBLAS_NUM_THREADS=1 OMP_NUM_THREADS=1 MKL_NUM_THREADS=1
export CARGO_TARGET_DIR="${OUT:?Choose an external scratch folder}/target"
WORDS=$(python -c 'import pathlib, wordsegment; print(pathlib.Path(wordsegment.__file__).with_name("unigrams.txt"))')
STUDENT_TEST_FLITE=1 python -m unittest test_student test_training
cargo fmt -p speech-student -- --check
cargo clippy --locked -p speech-student --all-targets -- -D warnings
cargo test --locked -p speech-student
python train.py "$WORDS" "$OUT/fit" --legacy-word-names
STUDENT_EXPORT="$OUT/fit" cargo test --locked --release -p speech-student -- --ignored --nocapture
cargo build --locked --release -p speech-student
python benchmark_student.py --include-teacher "$CARGO_TARGET_DIR/release/speech-student" "$OUT/fit/student.bin" "$OUT/runs"
python benchmark_student.py --compare-burst "$CARGO_TARGET_DIR/release/speech-student" "$OUT/fit/student.bin" "$OUT/burst"
```

The ignored test needs the actual export. It compares 64 synthetic contexts times 205 predictions
against the training implementation with an absolute tolerance of 0.0001. The fast tests use generated
constant coefficients. A fresh process reads this custom binary model only from the path passed to it.
The benchmark retains the takes, `takes.json` and `summary.json` in scratch. The production kit does
not need any of these files.

## What the clocks cover

These are the measurement rules [code].

- Cold starts include process creation, reading the model, building the dictionary index and precomputing
  the filter basis. The OS file cache stays intact. Each of the six lines gets 20 new processes per mode.
- Warm sessions alternate buffered, streaming, buffered, streaming. Each loads once, discards one pass
  through all six lines and runs 20 measured passes. One thread synthesizes each utterance.
  With `--compare-burst` the same schedule alternates streaming and grouped writes.
- With `--include-teacher` a separate Flite session follows each pair of warm Rust sessions. It warms
  the six lines once and performs the same number of repeats. This clocks native whole-utterance
  synthesis, the duration read and cleanup at 16 kHz. It excludes copying, conversion and the pipe.
  The teacher's CPU time uses the calling thread's clock. There is no estimate of standalone teacher
  RSS or its first frame because the harness invokes Flite directly from the Python process.
- The parent starts its clock before writing the text, including Rust text processing and both pipe
  directions. It times the first complete PCM frame, the first complete frame at or above −45 dBFS RMS,
  and the end marker. RTF is elapsed wall time divided by the duration of the returned PCM. Lower is better.
- Estimated playout onset is the first active frame's audio offset plus the earliest starvation-free
  start allowed by the observed arrival times. It excludes the bridge, audio hardware and game.
  The extra buffer is the difference between that start and first delivery.
- Linux `VmHWM` measures peak resident memory of the Rust child. The warm CPU ratio uses its main thread's
  `/proc/PID/schedstat` delta per second of audio. Python training, ASR and the measuring parent are excluded.
  Medians and nearest-rank p95 are pooled over individual requests, with per-line and per-block summaries.
  Any unequal PCM bytes, missing end marker, silent take or timeout fails the run.

Here p50 averages the central two observations for even counts. The [workspace comparison](../measure.py)
uses nearest rank for both percentiles. Our cold RTF includes process startup, model load and pipe
transfer. The workspace adds load to its cold first and end clocks, excludes process startup and
uses inference wall time alone for RTF. Compare runs within each harness.

The [offline scoring script](../score.py) pins the recognizer in the
[research workspace](../). With `ASR` pointing to that local model, these commands compare full text
synthesis and the synthetic teacher, in that order. Keep the recognizer separate from timing runs.

```sh
python ../score.py "$ASR" "$OUT/runs" --start 1 --threads 1
python ../score.py "$ASR" "$OUT/fit" --pattern 'teacher{}.wav' --start 1 --threads 1
```

## What the original model learned

On Linux x86-64 using one training thread, the fixed corpus produced 26,240 non-pause phones and
2,462.47 seconds of synthetic speech [measured]. Training and a separate fit with the same seed
produced the same acoustic weights. The network uses 239,412 bytes. The full export with 150,016
dictionary entries uses 2,558,457 bytes [measured]. The largest absolute Rust prediction error relative
to Python was 0.00000382 over 13,120 outputs [measured].

| Fingerprint [measured] | SHA-256 |
|---|---|
| FP32 layers | `cce1bfd77d70152162cdb3b95b27337d5cd5b80da6a03a5379cb8efae0551f01` |
| Model with dictionary | `7968f142c84dc1d0001a516c012318b6dbd780d6cde5f3a4b654faa679fad815` |
| Buffered vs streaming binary | `203a78afc7729cac0a801e1b77f91b686e7c1a2f5ca655342928cc2da9b2fc12` |
| Streaming vs grouped binary | `739327a24a0377a34045dd0923b7a287dd8ab5bf41b5d4fbffca3eec7b7d686e` |
| Raw six-line file | `274c279134cef86c39601a8d2ea49dc2ebe8923a9a91cbc6ac7dcb781ee9ca87` |

The acoustic check uses the teacher's phone sequence, stress, word boundaries and phrase positions
for the six test lines, with 313 non-pause phones [measured]. The baseline predicts the mean training
target for the center phone, ignoring its context. Pitch error is over voiced target anchors only.
Spectral error compares reconstructed log magnitudes across all anchors, before the vocoder.

| Predictor [measured] | Duration MAE, ms | Pitch MAE, semitones | Voicing accuracy | Spectral RMSE, dB |
|---|---:|---:|---:|---:|
| Mean per phone | 23.19 | 0.933 | 93.34% | 6.51 |
| Trained network | 21.27 | 0.834 | 96.81% | 4.55 |

The separate end-to-end checks below start from text. All 89 raw word tokens had dictionary entries
[measured]. The test therefore provides no estimate of intelligibility for spelled unknown words.
The six lines were excluded from training but used for exploratory checks of an earlier prototype.
Eight other sentences were used to develop the phrase features and headroom. Treat these as small
engineering checks, with no claim about unseen dialogue or human preference.

## CPU timing

Run on 2026-12-26 in a Linux 6.18.64 x86-64 cloud guest on AMD EPYC 9V74, with a four-CPU quota
and 16 GiB memory limit [measured]. The Rust 1.101.0 release build from `b41be62` used the
workspace's size profile and one synthesis thread. The measuring process used Python 3.12.14.
All 720 measured Rust replies matched the same reference PCM bytes for their line [measured].
Both modes produced 26.3455 seconds of speech per six-line pass [measured].

| Mode [measured] | Takes | First PCM, ms | Active PCM, ms | End, ms | RTF | Peak MiB |
|---|---:|---:|---:|---:|---:|---:|
| Cold buffered | 120 | 23.925 / 55.286 | 23.925 / 55.286 | 25.140 / 61.232 | 0.00748 / 0.01283 | 5.64 |
| Cold stream | 120 | 13.689 / 22.987 | 13.689 / 22.987 | 26.555 / 64.152 | 0.00822 / 0.01494 | 5.20 |
| Warm buffered | 240 | 8.267 / 31.367 | 8.290 / 31.367 | 9.302 / 35.673 | 0.00277 / 0.00459 | 5.76 |
| Warm stream | 240 | 0.231 / 1.331 | 0.299 / 1.559 | 12.792 / 48.071 | 0.00390 / 0.00445 | 5.14 |

Time and RTF pairs are p50 / p95. In the two warm blocks the buffered first-frame medians were
9.195 and 7.770 ms. The streaming medians were 0.238 and 0.222 ms [measured]. Streaming delivered
the first frame earlier in both blocks and used more CPU. Per second of audio the buffered child spent
2.98 and 2.47 ms on CPU versus 3.88 and 3.53 ms for streaming [measured]. The median time
to finish each utterance rose by 3.49 ms [measured].

On the longest line, warm first-frame p50 / p95 fell from 28.864 / 40.129 to 0.316 / 1.792 ms
[measured]. On the first three lines, the first active frames began 60, 40 and 20 ms into the audio
respectively. On the last three they began at zero [measured]. This distinction matters when estimating
what the listener would wait. The pooled warm medians straddle those two groups.

| Earliest active frame in playout [estimate] | Buffered p50 / p95, ms | Streaming p50 / p95, ms |
|---|---:|---:|
| Cold | 47.887 / 84.922 | 31.310 / 77.853 |
| Warm | 28.511 / 68.069 | 11.819 / 60.260 |

None of these traces required extra buffering after the initial frame [estimate]. This is an offline
bound. Windows playback, GPU use, speaker similarity and contention with a game remain untested.

The separate native Flite control completed 240 warm requests at 51.137 / 179.499 ms per line,
RTF 0.01390 / 0.01764, and 14.26 ms of CPU per second of audio [measured]. The teacher emits
different speech at 16 kHz and has different timing boundaries. The paired Rust runs isolate the
effect of streaming on identical audio.

## Grouping writes after the first frame

The follow-up tested `stream` against `burst` in a fresh run on the same CPU. Compare within this
table because the streaming baseline varied between runs. The second build used the same release
settings directly with `rustc` on the three-mode source. The Rust version and speech model stayed
fixed. The benchmark alternated the two modes as before, with identical clocks and packet validation.
All 720 replies matched their line's original PCM [measured]. A direct rebuild from the source
at `6618e93` reproduced the grouped executable byte for byte with the relative source path below.
A separate Cargo release replay reproduced the six measured WAVs in all three modes [measured].

```sh
mkdir -p "$OUT/rebuild/burst"
git archive 6618e93:research/low-latency/student/src | tar -x -C "$OUT/rebuild/burst"
(cd "$OUT/rebuild" && rustc --edition=2024 -C opt-level=s -C codegen-units=1 -C lto \
  -C panic=abort -C strip=symbols burst/main.rs -o voice)
python benchmark_student.py --compare-burst "$OUT/rebuild/voice" "$OUT/fit/student.bin" "$OUT/grouped"
```

| Mode [measured] | Takes | First PCM, ms | Active PCM, ms | End, ms | RTF | Peak MiB |
|---|---:|---:|---:|---:|---:|---:|
| Cold stream | 120 | 10.504 / 38.550 | 10.583 / 38.550 | 22.531 / 75.237 | 0.00675 / 0.02145 | 5.21 |
| Cold grouped | 120 | 10.574 / 44.871 | 10.649 / 44.871 | 20.727 / 71.479 | 0.00624 / 0.02568 | 5.19 |
| Warm stream | 240 | 0.284 / 3.710 | 0.345 / 4.141 | 16.547 / 61.857 | 0.00498 / 0.00694 | 5.15 |
| Warm grouped | 240 | 0.226 / 2.060 | 0.438 / 2.182 | 10.208 / 37.931 | 0.00315 / 0.00489 | 5.15 |

Grouping reduced warm median RTF by 37.7% and 37.1% in the two blocks [measured]. CPU time per
second of speech fell from 4.90 to 3.47 ms and from 4.71 to 3.27 ms. Both differences exceeded
the within-mode variation of about 0.2 ms [measured]. Each group holds at most 3,856 bytes [code].
The first frame still goes out immediately, but the next ones can wait for a group to fill. Warm
median active-frame arrival rose from 0.345 to 0.438 ms and cold p95 first-frame arrival rose
from 38.550 to 44.871 ms [measured]. The warm earliest playout p50 / p95 was 19.418 / 60.300 ms
for streaming and 14.011 / 60.265 ms for grouping [estimate]. The clearest gain is less CPU
work and a shorter warm completion time. A slower engine would need its own test for playback starvation.

## Original offline recognition

The same pinned small.en recognizer on one CPU thread scored each of the six takes once, after
timing. The student inputs were the exact benchmark PCM. The teacher inputs came from the same
native voice used for the synthetic training targets. The scorer normalizes English before counting
words and removes spaces for the character comparison. This differs from the raw dictionary count.

| Output [measured] | Duration, s | Word errors | Character errors | Near-clip samples | Median pitch span, semitones |
|---|---:|---:|---:|---:|---:|
| Native teacher | 29.2400 | 4/87 (4.60%) | 2/368 (0.54%) | 0 | 2.74 |
| Student | 26.3455 | 8/87 (9.20%) | 10/368 (2.72%) | 0 | 2.69 |

The recognizer made more errors on the student. Seven of the eight word edits occurred on the last
line and one on the fourth [measured]. Neither signal reached 0.999 of full scale. The student's
median line RMS was −22.56 dBFS versus −15.88 for the teacher [measured]. The pitch measure is
the median over lines of the estimated 10th to 90th percentile voiced pitch range. Similar ranges
cannot establish natural rhythm, expression or voice identity. The short test and single recognizer
also leave substantial uncertainty about intelligibility.

## Corrected labels and experimental prosody

The following ablation fixes the transport at immediate frames and keeps the training prompts,
seed, dictionary, network shape and training duration fixed. It changes one factor between
adjacent rows [code].

| Take folder | Acoustic fit | Render options |
|---|---|---|
| `legacy` | Word spellings | Targets at interval ends |
| `word_ids` | Word identities | Targets at interval ends |
| `centered` | Word identities | `--centered` |
| `contrast` | Word identities | `--centered --pitch-contrast` |

The training targets lie at interval midpoints. The original vocoder reaches them at interval ends.
The experimental `--centered` option interpolates from one midpoint to the next, even when the
phone width changes. It holds the last target through its remaining half interval before each pause.
The sample budget, release and pause lengths remain fixed.

The separate `--pitch-contrast` option tracks a causal moving mean of predicted log pitch. It ignores
anchors with voicing below 0.5 and resets after a pause. For elapsed seconds `t` and predicted voicing
`v`, the mean updates with weight `v × t / (0.35 + t)`. Before the punctuation curve, it adds 60%
of the deviation from the previous mean, capped at ±2 semitones and weighted by `v` [code].
This is a hand-written control of a learned contour. Both renderer flags are off by default.

```sh
python train.py "$WORDS" "$OUT/fixed"
STUDENT_EXPORT="$OUT/fixed" cargo test --locked --release -p speech-student -- --include-ignored --nocapture
python benchmark_student.py --compare-prosody "$OUT/fit/student.bin" \
  "$CARGO_TARGET_DIR/release/speech-student" "$OUT/fixed/student.bin" "$OUT/prosody"
python ../score.py "$ASR" "$OUT/prosody/legacy" "$OUT/prosody/word_ids" \
  "$OUT/prosody/centered" "$OUT/prosody/contrast" --start 1 --threads 1
```

Each of the two warm blocks visits the four rows in order, with one discarded pass then 20 measured
passes per row. Cold runs use a new process per line and row, also 20 times [code]. The benchmark
requires matching input reports, matching dictionary bytes and deterministic audio within each row.
The final three rows must have identical sample counts on each line. Waveforms can differ across
rows. Run the offline scorer separately from all timing.

### Label audit and model agreement

The 2026-12-26 run reused the original spelling-based export and trained one corrected model.
Of 720 training prompts, 708 were distinct before and after normalization. Neither the full
normalized text nor the complete non-pause phone sequence of any test line appeared in training.
Spelling missed 12 boundaries in 11 prompts, affecting 24 of 26,240 training phone rows (0.0915%).
There were zero such changes in the 313 test phone rows [measured].

The dictionary bytes and all six teacher WAVs matched the original experiment exactly. With the
original export, the revised Rust executable also reproduced all six previously measured student
WAVs byte for byte. For the corrected export, the maximum absolute Rust versus Python prediction
error was 0.00000477 over 13,120 outputs [measured].
All 12 release tests passed with each export. The 13 build-side tests included the live repeated-word
fixture, timing checks and private pack validation [measured].

| Fingerprint [measured] | SHA-256 |
|---|---|
| Ordered training prompts joined by LF | `755d4dbdbb32836848fb43d63a8b4b583e01878234e05c67cd5ee5e8a30282f0` |
| Corrected FP32 layers | `46541bdebbbe07762baa1765cbf68aacedba7b812530f6fe1b16240577472cc7` |
| Corrected model with dictionary | `481381102adf211b8b01435b2b0eae4f5189b3c3d1420706dd122757901490fa` |
| Four-way release executable | `abdcb0c199ec05876e09302d12c2dc2dd84da4e0dfcb938a7ae5220e6871c877` |

| Teacher phone inputs [measured] | Duration MAE, ms | Pitch MAE, semitones | Voicing accuracy | Spectral RMSE, dB |
|---|---:|---:|---:|---:|
| Original spellings | 21.27 | 0.834 | 96.81% | 4.55 |
| Corrected word identities | 21.08 | 0.811 | 96.59% | 4.59 |

The correction restores a real word boundary. The small acoustic differences run in both directions.
One training seed cannot establish that they generalize.

### Four-way timing

The same single-threaded Rust binary completed 1,440 measured requests on the Linux CPU. Each row
below has 120 cold or 240 warm observations. All repeats within an arm were byte-identical, and each
adjacent comparison changed all six waveforms [measured]. Time and RTF pairs are p50 / p95.

| Mode [measured] | First PCM, ms | Active PCM, ms | End, ms | RTF | Peak MiB |
|---|---:|---:|---:|---:|---:|
| Cold legacy | 10.342 / 17.230 | 10.342 / 17.259 | 21.772 / 55.477 | 0.00659 / 0.01153 | 5.18 |
| Cold word IDs | 10.105 / 18.591 | 10.194 / 18.591 | 21.134 / 58.939 | 0.00648 / 0.01103 | 5.17 |
| Cold centered | 10.320 / 23.333 | 10.320 / 23.333 | 21.435 / 61.075 | 0.00688 / 0.01061 | 5.18 |
| Cold contrast | 10.309 / 25.088 | 10.326 / 25.088 | 21.068 / 59.112 | 0.00681 / 0.01003 | 5.21 |
| Warm legacy | 0.223 / 0.339 | 0.276 / 0.506 | 11.786 / 45.755 | 0.00365 / 0.00416 | 5.14 |
| Warm word IDs | 0.221 / 0.344 | 0.274 / 0.587 | 11.734 / 45.710 | 0.00366 / 0.00421 | 5.14 |
| Warm centered | 0.220 / 0.334 | 0.255 / 0.464 | 11.861 / 45.683 | 0.00369 / 0.00418 | 5.14 |
| Warm contrast | 0.225 / 0.341 | 0.268 / 0.484 | 12.043 / 45.750 | 0.00369 / 0.00420 | 5.17 |

The warm first-frame medians differ by at most 0.005 ms, less than the 0.017 ms spread between
the two word-ID blocks [measured]. No speed gain is established. The centered renderer moved the
first frame above the RMS threshold from 80 to 60 ms into line 1 and from 20 to 0 ms into line 3
[measured]. This changed the pooled warm earliest playout median from 12.188 to 0.265 ms [estimate].
With only six texts, shifting one line across a frame threshold can move the median that much.
Device latency and the perceived start of speech remain unknown.

### Recognition and pitch

The same pinned offline recognizer scored all 24 distinct takes after the timing run [measured].
Pitch is the median line span in semitones. CPU is the child's milliseconds per second of speech
in the first and second warm blocks.

| Reading [measured] | Total seconds | Word errors | Character errors | Pitch | CPU ms/s |
|---|---:|---:|---:|---:|---:|
| Legacy | 26.3455 | 8/87 (9.20%) | 10/368 (2.72%) | 2.69 | 3.34 / 3.31 |
| Word IDs | 26.0808 | 6/87 (6.90%) | 6/368 (1.63%) | 2.78 | 3.38 / 3.20 |
| Centered | 26.0808 | 8/87 (9.20%) | 11/368 (2.99%) | 2.78 | 3.44 / 3.58 |
| Contrast | 26.0808 | 7/87 (8.05%) | 11/368 (2.99%) | 3.29 | 3.67 / 3.39 |

The corrected labels with the original rendering schedule gave the fewest recognition errors here.
All six of those edits came from the longest line. Centering added two errors on that line. Pitch
contrast widened the range on every line relative to centered rendering, preserved each line's sample
count and reduced the edit count by one. No sample reached 0.999 of full scale [measured].
The pitch increase shows that the control works. A listener still needs to judge whether that
change fits the text. Keep both rendering controls experimental.

### Unseen commands and punctuation

`holdout.py` verifies the frozen corrected model against its training report, recreates
the training text from the pinned vocabulary and rejects any whole normalized text match.
The two extra suites were evaluated after fitting. They were checked for text overlap only.
The six original lines also have the training-time phone check. The extra render includes
the pitch control alone, so it can be compared independently of target centering.

```sh
python holdout.py "$CARGO_TARGET_DIR/release/speech-student" \
  "$OUT/fixed/student.bin" "$WORDS" "$OUT/extra"
for suite in challenge prosody
do
  python ../score.py "$ASR" --suite "$suite" --threads 1 \
    "$OUT/extra/$suite"/{teacher,word_ids,pitch,centered,contrast}
done
```

[Measured] Two renders of the same 120 takes agreed byte for byte. The scorer checks the
stored WAV digests. `challenge` covers 12 commands, repetitions, numbers and longer phrases.
`prosody` has three statements paired with questions and three paired with exclamations.
Each pair uses identical words. The recognizer returned zero edits on all five sets of
punctuation pairs, each with 52 words and 196 non-space characters. This does not check
whether a listener can tell the utterance types apart.

| Reading | Command word edits / 113 | Command character edits / 407 | Pitch span, commands / pairs (st) | Change in end movement, ? / ! (st) |
|---|---:|---:|---:|---:|
| Native teacher | 4 | 6 | 2.68 / 3.71 | −0.09 / 0.00 |
| Word IDs | 1 | 2 | 3.00 / 2.77 | +4.16 / +3.29 |
| Pitch only | 1 | 2 | 3.35 / 3.37 | +4.28 / +3.44 |
| Centered | 1 | 2 | 3.05 / 2.91 | +4.35 / +3.27 |
| Both controls | 5 | 16 | 3.16 / 3.42 | +4.47 / +3.44 |

Pitch spans are medians. End movement compares median pitch in the final fifth of voiced
frames to the middle fifth. The last column reports the median change from the corresponding
statement. The student's punctuation curve raised that relative ending on all six pairs
without changing their duration [measured]. Listen for excessive similarity between questions
and exclamations. The teacher and student have different text front ends. The student spells
out digits, so normalized recognition alone can miss an unintended reading of a number.

### Does twice the synthetic training help?

The second corrected fit kept the same initialization, input features, 59,853-parameter
network, pronunciation table, optimizer and 60 epochs. It doubled the generated prompts
and therefore roughly doubled the number of weight updates. Neither model was refit on
recognition errors. Use a new scratch directory for the larger fit.

```sh
python train.py "$WORDS" "$OUT/more" --count 1440 --epochs 60
STUDENT_EXPORT="$OUT/more" cargo test --locked --release -p speech-student -- --include-ignored
python benchmark_student.py "$CARGO_TARGET_DIR/release/speech-student" \
  "$OUT/more/student.bin" "$OUT/more-takes" --repeats 1
python holdout.py "$CARGO_TARGET_DIR/release/speech-student" \
  "$OUT/more/student.bin" "$WORDS" "$OUT/more-extra"
python ../score.py "$ASR" --start 1 --threads 1 "$OUT/more-takes"
for suite in challenge prosody
do
  python ../score.py "$ASR" --suite "$suite" --threads 1 "$OUT/more-extra/$suite"/{word_ids,pitch}
done
python listen_student.py "$OUT/prosody/word_ids" "$OUT/more-takes" "$OUT/scale-pair"
```

[Measured] This was a quality check. The larger fit used 1,390 distinct texts,
52,319 phones and 4,911.86 seconds of generated audio. It passed all 12 Rust tests,
including the 64-context export comparison. The network still occupies 239,412 bytes.
The new model file including the pronunciation table is 2,558,457 bytes with SHA-256
`cad8c5ef283913fdbe7a35d906648dd2e1995d4a1204b30bde3e74d0d0530bb1`.

| Original rendering with corrected labels | 720 prompts | 1,440 prompts |
|---|---:|---:|
| Duration MAE (ms) | 21.08 | 20.87 |
| Voiced pitch MAE (semitones) | 0.811 | 0.877 |
| Voicing accuracy | 96.59% | 96.91% |
| Spectral RMSE (dB) | 4.59 | 4.43 |
| Six lines, word / character edits | 6 / 6 | 12 / 15 |
| Extra commands, word / character edits | 1 / 2 | 3 / 6 |
| Punctuation pairs, word / character edits | 0 / 0 | 0 / 0 |

Three acoustic measures improved on the six-line test while the recognizer made more
errors. All 12 word edits in that run fell on lines 4 and 6. The 720-prompt fit remains
the control. [Measured] Both fits passed the original six-line overlap checks, and both
produced the same teacher controls for the extra suites. **Not heard.** The extra private
listening pack compares these two fits with the same renderer and pronunciation table.

### Sensitivity to the recognizer

The [second recognizer](../CTC.md) greedily decodes English letters without a language
model. These are **separate** edit counts on the same audio [measured]. The first column
has 87 reference words and 368 non-space characters. The second has 113 words and 407
characters. A dash means that setting was outside the corresponding comparison.

| Reading | Six lines, word / character edits | Commands, word / character edits |
|---|---:|---:|
| Native teacher | 20 / 23 | 21 / 33 |
| Legacy | 38 / 59 | — |
| Word IDs | 33 / 59 | 36 / 91 |
| Pitch only | — | 36 / 88 |
| Centered | 28 / 37 | 42 / 90 |
| Both controls | 35 / 50 | 41 / 84 |
| Word IDs, 1,440 prompts | 33 / 51 | 38 / 68 |
| Pitch only, 1,440 prompts | — | 34 / 72 |

The native teacher had the fewest CTC errors on both suites. The earlier apparent
advantage of the student on commands did not survive the change of recognizer.
Centering reduced the CTC word count on the six lines and increased it on commands.
Keep the student as a latency and delivery experiment. There is no evidence here
that the current source-filter output can replace the public V2 Pro voice.

The six punctuation pairs have 52 reference words and 196 characters.
The first recognizer made no word errors on these outputs. The CTC
recognizer did [measured].

| Reading | Punctuation pairs, CTC word / character edits |
|---|---:|
| Native teacher | 3 / 5 |
| Word IDs | 19 / 36 |
| Pitch only | 21 / 48 |
| Centered | 16 / 32 |
| Both controls | 16 / 31 |
| Word IDs, 1,440 prompts | 28 / 70 |
| Pitch only, 1,440 prompts | 26 / 49 |

```sh
python ../ctc_score.py "$CTC" --start 1 --pattern 'teacher{}.wav' "$OUT/fixed"
python ../ctc_score.py "$CTC" --start 1 "$OUT/prosody"/{legacy,word_ids,centered,contrast} "$OUT/more-takes"
python ../ctc_score.py "$CTC" --suite challenge \
  "$OUT/extra/challenge"/{teacher,word_ids,pitch,centered,contrast} \
  "$OUT/more-extra/challenge"/{word_ids,pitch}
```

### Independent renderer experiments

These are opt-in research paths. Use the frozen corrected 720-prompt export, the same word IDs
and the same delivery schedule throughout. The control has no renderer flags. Compare one change
at a time. The holdout builder retains its existing arms. With `--include-parity` it also renders
the six standard lines, including pitch alone, and verifies the original teacher WAVs against the
training folder's `audio.json`. Check that `binary_sha256` and `model_sha256` in each
student report match the corresponding timing summary. The six reference WAVs
should also match byte for byte after adjusting numbering.
The suite folders start numbering at zero. The separate timing
and listening folders start at one.

**Energy-matched FIR.** Training smooths the speech power spectrum before retaining 32 cepstral
coefficients. The original renderer then tapers its impulse response with a Hann window. On the
192-point synthesis grid this amounts to another three-bin smoothing of the effective spectrum,
with weights ¼, ½ and ¼ [code]. The `--energy-fir` option makes one fixed correction. It changes
the lag window from `w` to `w(2 − w)`, reducing the missing fraction at each lag from `1 − w`
to `(1 − w)²` before rescaling. The already tapered taps only need multiplication by `2 − w`.

The symmetric filter stores half its center coefficient. Its squared impulse energy is therefore
`4h[0]² + 2Σ h[j]²` over positive lags in the sum. At every anchor the correction rescales the taps
by the square root of the original over the modified energy. This preserves the expected output
power for white noise at that anchor. Voiced pulses and interpolated filters can still change
peak level or RMS. The correction adds 96 fixed multipliers (384 bytes) and no new filter delay
[code]. Listen for ringing around stops and fricatives. A sharper spectral peak alone cannot
establish a recognition or listening gain.

```sh
PLAYER="$CARGO_TARGET_DIR/release/speech-student"
FIXED="$OUT/fixed/student.bin"
python benchmark_student.py "$PLAYER" "$FIXED" "$OUT/energy-timing" --compare-renderer energy_fir
python holdout.py "$PLAYER" "$FIXED" "$WORDS" "$OUT/energy" --include-parity --energy-fir
for suite in parity challenge prosody
do
  python ../ctc_score.py "$CTC" --suite "$suite" --threads 1 "$OUT/energy/$suite"/{teacher,word_ids,energy_fir}
  python ../score.py "$ASR" --suite "$suite" --threads 1 "$OUT/energy/$suite"/{teacher,word_ids,energy_fir}
done
python listen_student.py "$OUT/energy-timing/word_ids" "$OUT/energy-timing/energy_fir" "$OUT/energy-pair"
```

The timed comparison checks repeat determinism within each arm and equal sample counts across
arms. Score only after timing. Report both recognizers separately for every suite, including
regressions. Inspect peak levels, near-clips, word and character edits and blinded preferences.
The suites already informed the hypotheses. Do not tune the correction on their scores.

**Voiced punctuation contour.** The original curve advances per phone, so a silent ending can
consume the final part of a pitch movement. The `--voiced-contour` option replaces that curve on
the last five phones before each pause. It uses the original trailing anchors and unmodified FIR.
Each anchor's weight is its sample count times its squared predicted voicing. The position `u`
is the midpoint of that weight divided by the total, counting all preceding weight in the ending.
This approximates voiced time. The excitation interpolates between anchors, so a fade
into an unvoiced target still contributes some periodic energy.
If total weight is zero, the renderer keeps the original curve.

With `s = u²(3 − 2u)`, add the following semitones to the predicted pitch before applying the
existing pitch bounds [code]. The punctuation affects pitch alone.

| Mark | Offset |
|---|---|
| Question | `4s` |
| Exclamation | `32u²(1 − u)² − 1.5s` |
| Comma | `s` |
| Other phrase ending | `−1.5s` |

The renderer predicts each phone once. Only this option may queue up to four future predictions
for the current ending, 3,280 bytes of FP32 values [code]. The current phone adds 820 bytes.
Check short-line first-frame time because these predictions can precede the first write. Inspect
the paired end movements and recognition edits. Use the [blinded intent test](../INTENT.md)
to compare a statement with the question or exclamation on the **same** words.
The six-line listening pack addresses delivery preference separately.
There is no claim that a given contour sounds natural.

```sh
python benchmark_student.py "$PLAYER" "$FIXED" "$OUT/ending-timing" --compare-renderer voiced_contour
python holdout.py "$PLAYER" "$FIXED" "$WORDS" "$OUT/ending" --include-parity --voiced-contour
for suite in parity challenge prosody
do
  python ../ctc_score.py "$CTC" --suite "$suite" --threads 1 "$OUT/ending/$suite"/{teacher,word_ids,voiced_contour}
  python ../score.py "$ASR" --suite "$suite" --threads 1 "$OUT/ending/$suite"/{teacher,word_ids,voiced_contour}
done
python listen_student.py "$OUT/ending-timing/word_ids" "$OUT/ending-timing/voiced_contour" "$OUT/ending-pair"
```

Passing both new switches to `holdout.py` adds two independent arms. The Rust child rejects
combinations involving either new option. The existing centered-plus-pitch arm remains available.

## Listening check

**Not heard.** Compare the native synthetic teacher and the student on the same six prompts. The
student's three delivery modes are byte-identical, so they need only one listening copy. These are
deterministic takes. Repeating a take does not supply a new voice sample.

With the workspace scoring dependencies installed, run the following to prepare private pairs.
Each input must include the `audio.json` checksums from a current build or benchmark. Give listeners
only the `listen` subfolder. Use `--seed` with the value from the private `key.json` to recreate the
order. Keep the key, ratings, inputs and matched clips outside every checkout.

```sh
python -m unittest test_listen_student
python listen_student.py "$OUT/fit" "$OUT/runs" "$OUT/native-pair"
python listen_student.py "$OUT/prosody/legacy" "$OUT/prosody/word_ids" "$OUT/label-pair"
python listen_student.py "$OUT/prosody/word_ids" "$OUT/prosody/centered" "$OUT/timing-pair"
python listen_student.py "$OUT/prosody/centered" "$OUT/prosody/contrast" "$OUT/pitch-pair"
```

For this run the regenerated teacher files, verified byte-identical to the originals, were paired
with the replayed legacy takes. All four packs had balanced keys, neutral filenames and blank
rating sheets. The 48 matched WAVs had the expected sample rates, lengths and assigned sides. Their
samples agreed with the matched signals to within one PCM16 quantization step [measured].

1. Resample the teacher to 24 kHz using a polyphase filter and retain the student's native 24 kHz.
   Use [the shared level matcher](../blind.py) to align active RMS within each pair and limit both
   gains together to keep peaks below −1 dBFS. Export mono PCM16 for both sides.
2. Use neutral A/B labels. Randomly assign the control to A in three pairs and B in the other three.
   Shuffle pair order. Keep the key outside the listener's folder and withhold the text.
3. Before revealing the key, transcribe each take, rate naturalness and rhythm from 1 to 5, mark any
   clicks or gaps by time, then choose A, B or a tie. Check the opening consonants on line 1, the
   question on line 5 and pacing over the long final line. Record misses and ties alongside preferences.
   This comparison cannot establish similarity to the owner's voice.

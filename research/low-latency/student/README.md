# A small synthetic speech student

This is a separate acoustic model and vocoder for a CPU timing experiment. Its voice comes from generated
English speech. There is no speaker encoder, Kafka conditioning, voice cloning or integration with the app.
The two modes differ in when the worker releases its PCM. The baseline withholds the whole line
until synthesis finishes. The candidate delivers each 20 ms frame as it becomes available. Both paths run
the same trained network, oscillator, noise sequence, filter and framing code.

## What runs

These details are from the implementation [code].

1. The Rust child reads an ASCII line. It looks up each word in a compact, sorted pronunciation table built
   from the first 150,000 eligible unigrams, letters and a few common contractions. Digits are spoken
   separately. Unknown words are spelled letter by letter. The table has one reading per word and does
   not resolve homographs. The front end sees a complete line and plans phrase positions before synthesis.
2. A feed-forward network predicts a phone at a time. Inputs are three phone ids, vowel stress flags, word
   edges, distance to the phrase edges and progress within it. ReLU layers of 128 units each predict
   log duration and six evenly spaced sets of log pitch, voicing and 32 real cepstral coefficients.
   The learned acoustic model has **59,853 FP32 parameters** [code], independent of the pronunciation table.
3. The vocoder expands the log envelope into 65 frequency bins and a symmetric 191-tap filter at 24 kHz.
   A continuous phase accumulator drives fractional pulses, mixed with deterministic noise according to
   predicted voicing. Pitch, voicing and filter coefficients interpolate between anchors. The oscillator
   and FIR history persist across frames. Punctuation also applies a small hand-written pitch contour
   over up to five final phones. A fixed gain leaves headroom without waiting for a line peak.
4. The process accepts another line after each reply. Its only output is mono PCM16 at 24 kHz in the
   [existing frame format](../../../app/core/src/server/frames.rs), with a zero-length end marker.
   The input protocol is experimental. A stopped reader blocks the next write and a broken pipe stops
   rendering on the next frame in streaming mode. There is no supervisor, control socket or independent
   cancellation channel in this experiment. A bad request ends the process with an error. Limits
   [code] are 1,024 input bytes including the newline, 512 plan entries before the final sentinel
   and 8 MiB for the model file.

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

Only training and the optional timing control use the teacher. The training script verifies SHA-256 for the vocabulary and all
four Flite libraries before using their C ABI. It generates 720 prompts from a fixed grammar and random
common words, seeded at 1234. It rejects exact duplicates of any of the [six test lines](../../../app/sovits/tests/data/lines.txt).
Training uses phone alignments for targets and a 20 ms analysis window. The model predicts pitch even
at unvoiced anchors using interpolated targets, with voicing as a separate output. Training stops after
60 passes, on one CPU thread. The Rust executable has no external crate or Python dependency.

## Reproduce on Linux

Use a disposable Python 3.12 environment with NumPy 2.3.5, SciPy 1.17.0, scikit-learn 1.8.0
and WordSegment 1.3.1. The Flite libraries must match the pinned amd64 build. Run from this directory.
Set `OUT` to a scratch directory outside any checkout. Each output directory must be new.

```sh
export OPENBLAS_NUM_THREADS=1 OMP_NUM_THREADS=1 MKL_NUM_THREADS=1
export CARGO_TARGET_DIR="${OUT:?Choose an external scratch folder}/target"
WORDS=$(python -c 'import pathlib, wordsegment; print(pathlib.Path(wordsegment.__file__).with_name("unigrams.txt"))')
python -m unittest test_student
cargo fmt -p speech-student -- --check
cargo clippy --locked -p speech-student --all-targets -- -D warnings
cargo test --locked -p speech-student
python train.py "$WORDS" "$OUT/fit"
STUDENT_EXPORT="$OUT/fit" cargo test --locked --release -p speech-student -- --ignored --nocapture
cargo build --locked --release -p speech-student
python measure.py --include-teacher "$CARGO_TARGET_DIR/release/speech-student" "$OUT/fit/student.bin" "$OUT/runs"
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

The optional offline recognizer and its pinned files are documented at the
[research workspace](../). With `ASR` pointing to that local model, these commands compare full text
synthesis and the synthetic teacher, in that order. Keep the recognizer separate from timing runs.

```sh
python ../score.py "$ASR" "$OUT/runs" --start 1 --threads 1
python ../score.py "$ASR" "$OUT/fit" --pattern 'teacher{}.wav' --start 1 --threads 1
```


## What the model learned

On Linux x86-64 using one training thread, the fixed corpus produced 26,240 non-pause phones and
2,462.47 seconds of synthetic speech [measured]. Training and a separate fit with the same seed
produced the same acoustic weights. The network uses 239,412 bytes. The full export with 150,016
dictionary entries uses 2,558,457 bytes [measured]. The largest absolute Rust prediction error relative
to Python was 0.00000382 over 13,120 outputs [measured].

| Fingerprint [measured] | SHA-256 |
|---|---|
| FP32 layers | `cce1bfd77d70152162cdb3b95b27337d5cd5b80da6a03a5379cb8efae0551f01` |
| Model with dictionary | `7968f142c84dc1d0001a516c012318b6dbd780d6cde5f3a4b654faa679fad815` |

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
and 16 GiB memory limit [measured]. The Rust 1.101.0 release build used the workspace's size profile
and one synthesis thread. The measuring process used Python 3.12.14. All 720 measured Rust replies
matched the same reference PCM bytes for their line [measured]. Both modes produced 26.3455 seconds
of speech per six-line pass [measured].

| Mode [measured] | Takes | First PCM, ms | Active PCM, ms | End, ms | RTF | Peak MiB |
|---|---:|---:|---:|---:|---:|---:|
| Cold buffered | 120 | 23.925 / 55.286 | 23.925 / 55.286 | 25.140 / 61.232 | 0.00748 / 0.01283 | 5.64 |
| Cold stream | 120 | 13.689 / 22.987 | 13.689 / 22.987 | 26.555 / 64.152 | 0.00822 / 0.01494 | 5.20 |
| Warm buffered | 240 | 8.267 / 31.367 | 8.290 / 31.367 | 9.302 / 35.673 | 0.00277 / 0.00459 | 5.76 |
| Warm stream | 240 | 0.231 / 1.331 | 0.299 / 1.559 | 12.792 / 48.071 | 0.00390 / 0.00445 | 5.14 |

Time and RTF pairs are p50 / p95. In the two warm blocks the buffered first-frame medians were
9.195 and 7.770 ms. The streaming medians were 0.238 and 0.222 ms [measured]. Streaming delivered
the first frame earlier in both blocks and used more CPU. Per second of audio the buffered child spent
2.98 and 2.47 ms on CPU versus 3.88 and 3.53 ms for streaming [measured]. The first-frame win
came with a longer median time to finish each utterance.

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
different speech at 16 kHz and has different timing boundaries. Only the two Rust modes establish
the effect of streaming with identical audio.

## Listening check

**Not heard.** Compare the native synthetic teacher and the student on the same six prompts. The
student's two delivery modes are byte-identical, so they need only one listening copy. These are
deterministic takes. Repeating a take does not supply a new voice sample.

1. Resample the teacher to 24 kHz using a polyphase filter and retain the student's native 24 kHz.
   Use [the shared level matcher](../blind.py) to align active RMS within each pair and limit both
   gains together to keep peaks below −1 dBFS. Export mono PCM16 for both sides.
2. Use neutral A/B labels. Randomly assign the teacher to A in three pairs and B in the other three.
   Shuffle pair order. Keep the key outside the listener's folder and withhold the text.
3. Before revealing the key, transcribe each take, rate naturalness and rhythm from 1 to 5, mark any
   clicks or gaps by time, then choose A, B or a tie. Check the opening consonants on line 1, the
   question on line 5 and pacing over the long final line. Record misses and ties alongside preferences.
   This comparison cannot establish similarity to the owner's voice.

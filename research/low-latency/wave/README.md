# Optional FP32 CPU waveform layout

The V2 Pro generator turns a latent frame into 640 samples at 32 kHz.
A 1-D convolution becomes a 2-D convolution over a single row. A length-`k`
kernel becomes `[1,k]`, with no height padding and unit height stride and dilation.
The same transformation applies to transposed convolutions. The weights keep
their original bytes, all residual connections stay in place, and the two inputs
and one output keep their original rank. The graph uses standard ONNX operators.

On this processor the runtime can then group channels into vector-sized blocks.
A profile showed `ReorderInput` and `ReorderOutput` in the lifted run. The
runtime chooses its own optimizations, so which layout wins depends on the CPU
and runtime build. This option changes only the standalone research input.

## Reproduce

First run the verified public export and the regular four-way split from the
parent experiment. Set `KAFKA_SOVITS_MODEL`, `KAFKA_SOVITS_FIXTURES` and
`SPEECH_GRAPHS` to those outputs. Run these from `research/low-latency` on Linux
with the export dependencies and two available CPU IDs. Set `S` to the
scratch directory used in the [parent experiment](../README.md#reproduce-on-linux).
The build requires a fresh destination outside every checkout.

```sh
python wave/build.py "$S/blocked"
taskset -c 0,1 python wave/benchmark.py "$S/blocked" --threads 1 2 --rounds 20
```

To run the Rust hybrid with this graph, use `SPEECH_GRAPHS="$S/blocked"`
for that invocation only. Keep the original split for the control. The benchmark
expects the original split in the environment. It reports JSON lines with
graph hashes, runtime, affinity, error, memory and nearest-rank p50 and p95
in milliseconds. Each fresh worker loads just one waveform graph. Both workers
get the same precomputed latent tensors. The clock covers the generator call
only, excluding the transfers to and from the harness.

## Waveform generator only [measured]

Linux cloud, AMD EPYC 9V74, CPU provider, ONNX Runtime 1.32.0, FP32,
26 December 2026. Both processes shared affinity to CPUs 0 and 1. Linux
reported these virtual CPUs share L1 and L2. Compare threading on separate
physical cores before drawing conclusions about scaling.
After the fixture checks, each round alternated original and lifted calls,
first on the short window and then on the longer window. Each row represents
20 pairs. The reduction is the median of paired wall-time reductions.
These measurements exclude text, semantic tokens, acoustic inference,
overlap, resampling and playback.

| Threads | Frames | Original wall p50 / p95 ms | Lifted wall p50 / p95 ms | Original / lifted CPU p50 ms | Reduction | Lifted faster |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 19 | 213.0 / 232.3 | 181.0 / 200.0 | 213.0 / 179.3 | 15.9% | 19/20 |
| 1 | 64 | 693.1 / 981.7 | 609.4 / 740.6 | 693.1 / 609.4 | 14.4% | 18/20 |
| 2 | 19 | 197.4 / 204.8 | 187.8 / 202.1 | 348.6 / 325.1 | 5.0% | 17/20 |
| 2 | 64 | 554.4 / 577.1 | 527.3 / 595.2 | 1060.5 / 1005.2 | 5.2% | 16/20 |

With one thread, the 64-frame medians for the first and second ten pairs
were 682.5 and 715.8 ms originally, and 577.3 and 645.2 ms lifted. The
shared host varied. With two threads the longer window's p95 increased.
Test the one-thread layout first where CPU contention matters.

| Threads | Original / lifted peak MiB | Load ms | First full 190-frame call ms |
| ---: | ---: | ---: | ---: |
| 1 | 176.2 / 211.6 | 314.7 / 415.8 | 2015.2 / 1984.9 |
| 2 | 174.1 / 212.1 | 128.8 / 222.6 | 1905.2 / 1316.3 |

Each entry above lists original / lifted. The peak covers each isolated
worker including Python, runtime and the full fixture. Load and first full
call were observed once per process. The extra 35–38 MiB and longer observed
load matter for a frequently restarted worker. Recheck complete first-audio
and playback timing in the Rust hybrid before any deployment decision.

Both thread settings gave a maximum absolute difference of 3.91e-6 or less
against the original waveform generator and 2.45e-5 or less against the
121,600-sample PyTorch fixture. On the full line the RMS of the difference
between layouts was 8.57e-7 of the original RMS.

Generator graph SHA-256 digests for this run were
`09d56fd6a631995c70dd2026cc025215d575e711cbe8863e2ab4fb1a43e74fb7`
(original) and
`e890b8a3128d24c56751a8b0f2c4911e5adf4b4a275adfc2b04641e9b1d965c7`
(lifted).

## Optional internal crop

The streaming worker supplies left and right counts of latent frames that
it will discard. The third input, `trim_frames`, has type int64 and shape
`[2]`. The caller checks that both counts are nonnegative and sum to less
than the number of input frames. The result has exactly
`640 * (frames - left - right)` samples. Whole sentences use `[0, 0]`.

The builder propagates the required context backwards. A same-length
convolution adds its padding to the radius. Parallel paths take the maximum.
For a transposed convolution of stride `s`, padding `p` and width `s + 2p`,
an output at `m` uses input `i` only if
`0 <= m - i*s + p < s + 2p`. Therefore an interval aligned to the stride
needs `ceil((radius + p) / s)` inputs on each side. A change to those kernel
or padding assumptions fails the build.

The five residual stages need 15, 55, 46, 32 and 3 positions respectively
at their own resolution. At each of the first four boundaries, multiply each
discard count by the cumulative stride, subtract the stage's required margin
and clamp at zero. Subtract the previous stage's scaled crop to obtain the
additional cut. This keeps all windows on the original sample grid. The final
convolution consumes its remaining context before the last slice. These
dynamic slices target CPU only.

```sh
python wave/build.py "$S/trimmed" --trim
SPEECH_GRAPHS="$S/blocked" taskset -c 4 python wave/benchmark.py "$S/trimmed" --trim --threads 1 --rounds 20
```

Use the original split in the environment during both builds. The command
above then isolates the incremental effect of trimming by using the lifted
graph as its control. The full and short-tail checks include the case where
just one frame survives. At the same input size, a different trim must
produce the correct new count. No graph stores context between invocations.

### Isolating the crop [measured]

These timings retain the earlier 8-left / 3-right window geometry for
reproducibility. Both arms used the same finite input block. That isolates
the cost of discarding unused output. The following [join check](#context-on-each-side-of-a-waveform-join)
found that this input context was too short for parity with a whole sentence.
Measure the 11-left / 11-right schedule separately.

Same CPU model, software and day as above. Each worker used one thread
pinned to CPU 4. The shared cloud host also ran speech recognition on CPUs
0 and 2 during part of the test. This is a separate set of 20 alternating
pairs per window. Compare cells within a row only. The control already uses
the single-row layout. Its output is sliced outside the timing interval.

| Input / left / right frames | Control p50 / p95 ms | Trimmed p50 / p95 ms | Median paired reduction | Trimmed faster |
| ---: | ---: | ---: | ---: | ---: |
| 19 / 0 / 3 | 171.4 / 191.9 | 154.6 / 181.0 | 8.1% | 19/20 |
| 28 / 8 / 3 | 257.5 / 281.2 | 190.6 / 201.6 | 25.9% | 20/20 |
| 64 / 8 / 3 | 586.0 / 641.5 | 509.9 / 666.1 | 12.2% | 18/20 |
| 12 / 8 / 0 | 108.2 / 184.1 | 59.2 / 75.8 | 45.1% | 20/20 |

Trimming helped most on the short tail. The longest window had a worse p95.
Peak worker memory was 210.1 / 209.8 MiB. One observed load took 282 / 428 ms
and the first full call took 2043 / 1927 ms. These single observations are
too few to establish a startup difference.

The window checks gave zero maximum sample error on the first three rows
and 1.98e-8 on the tail against the retained control samples. The full
190-frame call was identical to the control. The build's ten additional
crop probes had maximum error 2.93e-7 or less. The trimmed graph SHA-256 was
`3443ecd22406ac5b42dda54acf07dd6b233c6827c6818d1a114da6c4f0c49dca`.

Run `python -m pytest -q wave/test_crop.py` with the export dependencies.
The tests use a small graph generated in memory. They check short tails,
repeated sizes, a mismatched transposed convolution and that removing one
position of required context at each stage changes the retained signal.

## Context on each side of a waveform join

Cropping avoids computing discarded output. It cannot supply a missing latent
input. On the full V2 Pro graph the first residual stage needs a 15-position
margin for all subsequent layers. Its widest branch adds another 60 positions
(three width-11 pairs with dilations 1, 3 and 5 on the first convolution of
each pair). Undoing the stride-10, pad-3 transposed convolution gives
`ceil((15 + 60 + 3) / 10) = 8`. The initial width-7 convolution adds **three
more**. Retain 11 latent frames on each side unless the actual utterance
starts or ends sooner. At 20 ms per frame, this spans 220 ms on each side.

Run from `research/low-latency` with `SPEECH_GRAPHS` set to the original
split. The optional argument checks the internally cropped graph too.

```sh
python wave/context.py --trim "$S/trimmed"
python -m pytest -q wave/test_crop.py
```

The probe computes the radius from the graph, then renders the public
95-token fixture with its original seed and noise once through the acoustic
model. It takes all input windows from that same latent tensor. It compares
the concatenated 32 kHz samples to a whole render of the same waveform graph
at seven fixed joins. Jump error measures the difference between the two
sample-to-sample changes across a join. The 0.005 sample tolerance checks
numerical parity only. The test excludes changes from semantic prediction,
acoustic attention, scheduling, resampling, transport and playback.

A separate synthetic test puts impulses only at the two most distant input
positions that can affect a kept interval. Removing one frame of context
at either end must change the result. The test also checks that removing
the initial convolution changes the calculated radius from 11 to 8.

### Windowed output against the whole signal [measured]

Linux CPU, ONNX Runtime 1.32.0, FP32, one thread, 26 December 2026. Both graphs
used the same 190 public latent frames. The emitted pieces ended at frames
16, 33, 57, 82, 114, 145, 172 and 190. The baseline for each row was the
whole signal from that graph. Relative RMS divides the error RMS by the RMS
of that whole signal.

| Graph | Left / right | Max sample error | Relative RMS | Max jump error | Jumps ≥ 0.005 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Original | 8 / 3 | 0.37859 | 0.07582 | 0.04842 | 4/7 |
| Lifted and cropped | 8 / 3 | 0.37859 | 0.07582 | 0.04842 | 4/7 |
| Original | 11 / 11 | 4.73e-6 | 8.47e-7 | 2.01e-7 | 0/7 |
| Lifted and cropped | 11 / 11 | 1.79e-6 | 5.42e-7 | 8.20e-8 | 0/7 |

The short context alone caused large waveform differences on this fixture.
Full context stayed within sample tolerance on both graphs. A live acoustic
model may still predict different latents when it sees only part of a line.

The separate Rust `real_window_vocoding` test used the 95-token public
fixture at speed 0.95 with the hybrid's actual latent joins and seed 1234.
The maximum sample error against the reassembled feature sequence was
1.82e-6 on the original graph and 2.02e-6 on the cropped graph [measured].
Neither result required peak attenuation.

[Code] The streaming converter in `app/lux/src/dsp.rs` settles 32 kHz input
in steps of four and emits three 24 kHz samples per step. For `f` complete
latent frames before a non-final boundary, it publishes
`3 * floor((640*f - 9) / 4) = 480*f - 9` samples. The corresponding waveform
join therefore falls nine samples into the next output piece. This explains
the index offset independently of the size of any waveform discontinuity.

## Checks

- [Measured] The public split and lifted graph passed the four decoder probes
  from `prepare.py`, maximum absolute difference 8.99e-6 against the original
  V2 Pro decoder. The reference export used ONNX opset 17.
- [Code] The benchmark uses the public greedy fixture at speed 1. It holds
  the same 95 semantic tokens and speaker projection fixed. One frame lasts
  20 ms. Seeds 1234, 1240 and 1241 generate different noise for a 19-frame
  prefix, a 64-frame window starting at frame 42, and a 19-frame window
  starting at frame 103 respectively. It also tests all 190 frames for
  seed 1234 against the PyTorch reference. Every pair must be finite,
  have equal size and differ by less than 0.005 at every sample.
- [Measured] In a separate exploratory test, static per-output-channel int8
  weight quantization of all 90 residual convolutions with uint8 activations
  gave a maximum absolute error of 0.112 in the first window. Calibration
  used segments of the reference prompt, separate from the test tokens.
  That configuration failed the sample check and is excluded.

**Not heard.** Pair a full-precision `sentence` control with a full-precision
`split` run using the lifted graph on all six lines at three seeds. To hear the
crop on actual windows, compare two fixed-window `pipeline` runs with the
same tokens and seed, one using each lifted graph. Match levels and randomize
order as in the [blind protocol](../README.md#listening-and-recognition).
The current pack builder requires a `sentence` control, so the two pipeline
runs need a separately blinded comparison.
The public fixture checks numerical drift only. There are no measurements
here of the owner's voice, a GPU, Windows or a game.

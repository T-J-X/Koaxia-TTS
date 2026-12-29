# V5 decoder replay

This Linux experiment compares decoders using the same public reference, six lines,
phoneme IDs, and sampled semantic tokens. It can show whether waiting for the decoder
alone would exhaust the server's 4.8 s budget. It excludes text processing, token
generation, transfer to the game and playback. Python, PyTorch and upstream native
dependencies are for offline measurements only. None ships, starts with the worker
or serves requests. The player runtime and model inference stay in Rust. This
experiment changes no kit, installer, runtime default or release.

## Velvet CPU screen, 29 December 2026

**[measured] Keep V2 Pro for CPU use.** Turbo missed 4.8 seconds on every
line even with all semantic tokens ready. The complete V2 Pro request
still missed five times. Measure the full request before changing a worker.

Linux cloud AMD EPYC 9V74, 16 GiB memory limit, quota of four CPUs, two
threads pinned to logical CPUs 0 and 2. FP32, growing GPT cache, speed 0.90,
0.3 s pause, periods, unchanged sampling. The public format 3 voice reproduced
byte for byte. All 20 input hashes matched. Each seed (1234–1236) used the
same six public lines in order, first the Rust control, then the V2 Pro
decoder, then the unmodified Turbo decoder. Each row covers 114.82 s of audio
including pauses. This screen has only six distinct texts. The order was
fixed and the host was shared. No release or hardware speed guarantee follows.

| Warm path | First PCM p50 / p95 (s) | Under 4.8 s | Earliest continuous p50 / p95 (s) | Finish p50 / p95 (s) | Wall s / audio s | Peak process MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Rust V2 Pro, text through PCM | 3.530 / 9.472 | 13/18 | 3.530 / 9.472 | 4.606 / 16.399 | 0.962 | 1,002 |
| V2 Pro decoder, ORT 1.32.0 | 1.495 / 4.293 | 18/18 | 1.495 / 4.293 | 2.213 / 8.195 | 0.461 | 644 |
| Turbo decoder, PyTorch 2.16.0+cpu | 23.166 / 56.575 | 0/18 | 31.473 / 92.379 | 31.603 / 101.262 | 6.557 | 3,044 |

Nearest ranks over 18 warm line observations give the maximum at p95.
There were no deadline ties. Aggregate RTF is total elapsed divided by
total audio. The Rust binary takes a warm-up sweep, replay takes a warm-up
of line 0. Rust includes token generation. The two decoders replay saved
tokens in separate processes. Their CPU seconds per second of audio were
0.920 and 12.958, respectively. Handoff to the player and playback are
excluded. These windows differ, so subtracting two rows cannot measure
transport cost.

The Rust timing fields sum across complete requests. Of 110.422 s elapsed,
GPT prefill used 11.87%, token steps 41.99%, the latent and waveform graphs
together 46.08%, and phoneme conversion 0.02%. Other work accounts for
0.04%. These are shares of elapsed time, including every sentence in the
request. They do not isolate the delay up to the first block.

For every block subtract the duration already delivered from its elapsed
arrival time. The largest difference is a hindsight lower bound on a start
without interruption. Starting immediately instead needed over 10 ms of
extra buffer in 4 Rust requests (maximum 1.528 s), zero V2 decoder replays
and 9 Turbo replays (maximum 39.723 s).

| Seed | Rust load / first after load (s) | V2 decoder load / first (s) | Turbo load / first (s) | V2 vs Rust peak PCM16 counts |
| --- | ---: | ---: | ---: | ---: |
| 1234 | 2.309 / 1.905 | 0.840 / 0.878 | 7.952 / 15.158 | 1 |
| 1235 | 2.026 / 2.525 | 0.698 / 1.335 | 9.432 / 18.762 | 2 |
| 1236 | 2.517 / 2.145 | 0.837 / 0.972 | 8.487 / 15.732 | 1 |

Load and first-after-load are separate intervals. The first line is always
line 0. Replay load excludes common imports and input verification. Three
processes do not establish a cold-start tail.

**Quality is open.** The reference speaker cosine rose from a median 0.805
to 0.873 with Turbo, higher in 17/18 pairs. On 261 repeated normalized words,
Whisper small.en found 8 vs 10 word edits and Wav2Vec2 found 23 vs 21.
Neither arm had samples at or above 0.999 absolute amplitude. The two
recognizers disagree. There is no demonstrated intelligibility winner.
The 18 randomized, level-matched pairs were reconstructed and checked.
**Not heard.** With the key hidden, rate missing words, voice likeness,
expression, cadence and distracting artifacts before choosing a preference.
Include the last listening line, then unblind by seed. The public reference
cannot establish the sound of a personal voice.

### Cost of the worker link [measured]

Two independent runs of the existing worker test used the same CPU pair,
1,110 checked loopback requests per run and a scripted voice. First sound
p50 / p95 was 0.401 / 2.008 ms, then 0.426 / 2.654 ms. Each run reused the
socket for 1,109 requests. The **first run failed** the existing limits.
For five seconds of audio paced in groups of 24 tokens, first sound p95
reached 19.899 ms and block p99 reached 30.519 ms. The unchanged rerun
passed at 7.244 and 17.736 ms for that case. Keep both results. The
in-process ring measures an optimistic alternative without the real process
boundary. No model, player, Windows peer check or GPU ran in these tests.
Investigate the outliers before changing the transport.

### Turbo waveform stage on the same CPU [measured]

With the **entire mel already available**, the fixed Rust and ONNX path
handed off a first block sooner. It took longer to finish. This tests the
last stage only. Turbo still needs the preceding flow calculation.

| Rust, ORT 1.32.0 | Blocks | First and continuous p50 / p95 (ms) | Finish p50 / p95 (ms) | Aggregate RTF |
| --- | ---: | ---: | ---: | ---: |
| One dynamic call | 1 | 3,776 / 4,304 | 3,776 / 4,304 | 0.698 |
| Masked 128-frame calls | 6 | 930 / 1,033 | 5,433 / 6,049 | 0.980 |

One warm-up pair preceded 20 measured pairs with alternating order. Each
used the same 552-frame mel from public line 3, seed 1234, giving 5.52 s
of speech without a pause. These nearest ranks reflect runtime variation
on one input. Timers include preparing input windows, running the graph,
checking the output and copying samples into the consumer's buffer. They
exclude loading, scoring, text, GPT, flow, transport and playback.
Neither arm would have stalled on the observed arrivals under ideal playback.

Both outputs were within 0.000049 peak absolute error of upstream PyTorch.
At 1, 12, 116, 127, 128, 129, 232 and 233 frames, the largest error between
the two ONNX paths was below 0.000001. A consumer that stopped after
one block received exactly one callback. Fixed shapes passed the static check.
No GPU ran. See [the Rust example](../hybrid/examples/v5_vocoder.rs)
and [the export procedure](#check-a-fixed-waveform-graph-in-rust).

### Waiting for the next Turbo window

**[measured]** The first acoustic window alone missed 4.8 s on every
line. This replay used the same CPU and six public lines, seed 1234,
after discarding one run of line 0. The upstream decoder reproduced all
six reference float and PCM16 hashes. Its first flow result arrived
13.206 to 25.601 s after the start of each line, before waveform work.
Of 248.279 s for 38.66 s of audio including pauses, the 12 flow calls
took 216.308 s. The 48 estimator evaluations inside those calls took
215.029 s. Encoding took 2.811 s and waveform synthesis 29.121 s.

The first 475 positions condition the model. This leaves 525 positions
for new speech. The next call keeps the first 443 reference frames and
uses 32 predicted frames from the previous window. Even a small tail
needs four more evaluations. Using zero-based line numbers, line 3's
27 new frames cost 10.460 s in flow alone. On line 5 the two tails of
303 and 133 frames took 18.819 and 12.679 s. An instantaneous vocoder
could supply at most 5.25 s from the first window within each fragment.
Keeping 12 right-context frames for the next call reduces that upper
bound to 5.13 s. The actual queue also drains during synthesis.

To repeat the attribution, time `decode_encp`, `cfm.inference`,
`cfm.estimator.forward` and the vocoder in the offline Turbo replay.
Use monotonic clocks on the same thread and record offsets from the
start of each take. Nest estimator time under flow. Save tensors and
hash the unscaled outputs after the timer stops. Compare every block
against the same tokens, reference, noise and four-step upstream run.
Keep the flow and waveform clocks separate from the worker link.

#### A fixed shape for a future device check

**[measured]** A separate Rust and ONNX probe replayed the same seed on
CPU. The opset 20 estimator used explicit attention. The first fixed
export still had 1,109 shape warnings. Replacing symbolic channel splits
in adaptive normalization with constant widths of 1,024 cleared them.
The fixed graph masks unused inputs, both positional convolutions,
attention keys and residuals. At 476, 502, 649 and 999 valid positions,
changing the unused inputs from zero to +11 or −11 left valid output
bytes unchanged. Excluded rows were zero. The two extreme lengths were
synthetic crops. A full 1,000-position input needed no padding.

Each layout passed all 48 velocity comparisons and 27 waveform joins.
Peak sample error stayed below 0.00271. Across the six warm lines the
dynamic decoder took 280.560 s and the fixed decoder took 378.043 s
for 38.66 s including pauses. Both missed all six first-audio deadlines.
Each layout had only one sweep. Keep the fixed shape for a separate
placement test. The static check cannot establish DirectML support,
memory use or speed. The diagnostic driver and graphs stay outside the
app. The runnable example below checks only the waveform stage.

### Growing waveform windows on CPU

**[measured]** The unpadded graph can emit earlier and use less CPU than
the fixed 128-frame calls. With the complete mel ready, the growing
schedule finished sooner than the masked control in 24/24 warm pairs.
It also used less CPU in all six process pairs. One whole call still
cost the least CPU. **Uninterrupted playback remains unproven.**

Same AMD host, ONNX Runtime 1.32.0 and 552-frame input as the first
waveform test. The trial covered all six orders of the three schedules.
Each process loaded one graph, checked one cold take and measured four
warm takes. The 24 observations per schedule cover one clip in six
processes. Times below are nearest ranks in milliseconds.

| Schedule | Warm first p50 / p95 | Earliest continuous p50 / p95 | Finish p50 / p95 | RTF | CPU s / audio s | Peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Whole | 3,724 / 3,898 | 3,724 / 3,898 | 3,724 / 3,898 | 0.675 | 1.388 | 292 |
| Masked | 890 / 992 | 890 / 1,025 | 5,422 / 5,769 | 0.978 | 1.975 | 164 |
| Growing | 782 / 930 | 782 / 1,032 | 4,417 / 4,820 | 0.808 | 1.626 | 163 |

CPU and peak memory include initialization, checks and the cold take.
Runtime and graph load p50 / p95 were 276 / 548, 251 / 406 and 221 / 357 ms
respectively. First PCM after load was 3,925 / 4,555, 902 / 1,202 and
791 / 888 ms. Each cold p95 here is the slowest of six observations.

Starting immediately would have interrupted one take in each streaming arm.
The masked path needed 53 ms of extra buffer. The growing path needed
390 ms to avoid three pauses, with the largest cumulative deficit at
the fourth delivery. An earlier screen without individual arrival logging
saw no interruption in either arm.
Keep both results. A first-block gain alone cannot establish a safe start.

Start with two 104-frame cores. Add 16 frames per subsequent core up to
152 and use 12 real frames of context per side when available. At the
actual end, include the remaining right context. The five delivered blocks
here contained 104, 104, 120, 136 and 88 frames. The graph processed
648 frames including overlap, versus 768 for the masked control.
Every full take stayed within 0.000049 of upstream. Across 16 short
prefixes the largest difference from the matching whole call was below
0.000017. Both streaming paths stopped after one cancelled callback.

#### How much of the saving comes from padding?

**[measured]** A separate probe added `trim`. It keeps the masked delivery
boundaries but calls the unpadded graph on real frames. The last call on
the 552-frame example reads 32 frames instead of 128. The probe and
the example use the same window selection and waveform functions.

Test the other eight fragments of seed 1234, from 156 to 828 frames.
Each process warmed on the original 552 frames, then ran all eight mels
in a rotating order. All six orders of the three schedules give 48 warm
observations per schedule. All stayed below 0.000085 peak sample error.
The CPU and memory columns include graph load, warm-up and checks.

| Schedule | CPU s / audio s | Warm RTF | First p95 ms | Continuous p95 ms | Interrupted / 48 | Max extra buffer ms | Peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Masked | 2.038 | 1.010 | 1,268 | 1,268 | 3 | 245 | 163 |
| Trim | 1.741 | 0.859 | 1,054 | 1,054 | 1 | 11 | 162 |
| Growing | 1.676 | 0.825 | 883 | 926 | 2 | 324 | 184 |

Trim used 14.55% less CPU than the masked schedule. Growing used 17.74%
less. Both saved CPU in six of six process pairs against masked. Growing
beat trim on CPU in only four pairs. Growing had two interrupted takes
on the 494-frame fragment. The worst needed 324 ms of extra startup
buffer to avoid two pauses, the larger one 303 ms. Keep trim as a
control for both time to first audio and buffering. These repeated
stage timings on one seed cannot qualify either schedule for playback.

[Repeat this comparison](#repeat-the-waveform-schedule-comparison) on
CPU only. Varying lengths can force a DirectML rebuild. For an optional,
manually enabled Beta test, first qualify the encoder and four flow
steps through the rolling boundary, then measure continuous start under
load with the actual device. Keep V2 Pro available and verify the rights
to the model, speaker and reference separately. **Not heard.**

## CPU measurements, December 26, 2026

**[measured]** Neither official V5 decoder met 4.8 seconds on any of the six
lines, even with the semantic tokens already available. The fastest Turbo onset
took 14.61 s and the fastest Dev onset 184.13 s. All six v2 Pro decoder calls
for the first sentence finished within that limit. The complete v2 Pro pipeline
still has to generate those tokens.

**Short-int8 passed the first-block check but would stall on every line.**
This Turbo experiment uses a shorter reference for its first block and quantizes
the transformer layers. Playback could start with 600 ms of audio and then stop
for 4.70–20.95 s. Keep v2 Pro as the CPU candidate. The V5 lookup table and
attention mask change merit further testing where more compute is available.

This was a Linux cloud CPU, AMD EPYC 9V74, 16 GiB memory limit, quota of four CPUs.
The replay used two threads pinned to logical CPUs 0 and 2 with separate L1 and L2
caches. v2 Pro ran on ONNX Runtime 1.32.0 and V5 on PyTorch 2.16.0+cpu.
Each decoder ran in a fresh process and reused its reference features. A warm-up
of line 0 preceded one timed pass over the six public lines in order.
Seed 1234 produced nine sentences with 35–186 tokens each and 36.76 s
of PCM including pauses. Both V5 checkpoints reproduced all 133 reference tokens.

### Decoder wall time and memory [measured]

Times are seconds. Each pair of timing quantiles is p50 / p95 over **six different
lines**, using linear interpolation. Load starts after common imports and file
verification. It includes loading the decoder and preparing the V5 reference from
cached public features. Cold first is time to first PCM on line 0 just after load.
Finish includes all sentences, with no text processing, GPT or playback. RTF is
total decoder time divided by 36.76 s. Extra is the median additional buffer
needed to keep playing after first PCM. Memory is resident after load / peak RSS
in MiB for the entire measurement process, including its libraries.

| Decoder | Load | Cold first | First PCM | Finish | RTF | Extra | MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| v2 Pro | 0.99 | 0.65 | 1.46 / 3.06 | 1.82 / 4.84 | 0.384 | 0.00 | 464 / 586 |
| Turbo | 10.39 | 11.60 | 20.42 / 36.93 | 29.75 / 67.97 | 5.812 | 6.75 | 2095 / 3031 |
| Dev | 6.24 | 199.38 | 295.09 / 595.96 | 372.99 / 1046.92 | 82.027 | 86.67 | 2097 / 2796 |
| Table | 11.60 | 14.24 | 22.04 / 41.15 | 26.39 / 70.35 | 5.677 | 4.79 | 1542 / 2403 |
| Compact | 6.81 | 13.27 | 17.78 / 34.10 | 21.93 / 60.80 | 4.834 | 4.43 | 1545 / 2365 |
| Int8 | 8.00 | 7.83 | 9.83 / 19.16 | 13.66 / 33.34 | 2.744 | 2.17 | 1371 / 2190 |
| Prefix | 6.59 | 12.38 | 12.04 / 12.61 | 42.21 / 93.81 | 8.322 | 28.28 | 1547 / 2594 |
| Short | 7.06 | 5.40 | 4.30 / 5.07 | 29.87 / 80.84 | 6.515 | 24.50 | 1547 / 2533 |
| Short-int8 | 10.19 | 2.37 | 2.04 / 2.18 | 15.03 / 37.39 | 3.122 | 11.61 | 1370 / 2124 |

Table and the other experimental rows use Turbo. One timed pass is a screening
run. Hardware drift and variation between utterances remain. Repeated alternating
runs are required for a whole-line speed claim.
Graphics memory, game frame rate, Windows and DirectML were not measured.

### Isolated Turbo changes [measured]

* A four-step sweep of all 23 time projections took 176.31 / 543.51 ms against
  1.31 / 3.69 ms with the table. Those are p50 / p95 over 20 alternating pairs.
  Outputs were bit-identical. So were all six FP32 waveforms and saved takes.
  The decoder parameter count went from 381,508,296 to 240,097,992, excluding
  the unchanged vocoder. The difference is 539.44 MiB of FP32 values **[estimate]**.
  RSS after load was 553 MiB lower in this run. The median first PCM took longer.
* For the first attention layer at 551 frames, 20 alternating masked and unmasked
  pairs took 72.82 / 82.77 ms and 67.77 / 76.43 ms. Maximum absolute difference
  on the synthetic input was zero. Compact also matched Turbo on all six FP32
  waveforms and saved takes. It still missed 4.8 s on all six lines.
* The x86 dynamic int8 backend converted 132 linear layers and changed all six
  waveforms. Its earliest whole sentence took 6.67 s. It consumed 5.41 CPU
  seconds per second of speech across the two threads, down from 9.57 for Compact.

### Would the first packet cover the wait?

All nine sentences qualified for a prefix. Each early variant released exactly
28,800 samples (600 ms at 48 kHz) before asking for the remaining semantic tokens.
The next block arrived too late to play continuously. The first gap is the
median silence that would follow the opening 600 ms if playback started at once.
The continuous start is the earliest time at which playback could have started
without any gap, calculated from the observed block arrivals for each line.
First-packet counts use measured arrivals. Gaps and continuous starts
are estimates assuming an ideal receiver. No device rendered these takes.

| Decoder | First within 4.8 s | First gap (s) | Continuous start p50 / p95 (s) | Continuous within 4.8 s |
| --- | ---: | ---: | ---: | ---: |
| Prefix | 0/6 | 19.84 | 40.62 / 86.65 | 0/6 |
| Short | 5/6 | 19.98 | 28.36 / 74.13 | 0/6 |
| Short-int8 | 6/6 | 9.03 | 13.61 / 30.37 | 0/6 |

Short-int8 consumed 6.17 CPU seconds per second of speech against 5.41 for Int8.
The prefix policy runs the encoder twice and adds separate flow and vocoder
calls. Its six waveforms differed from both Short and Int8. On this CPU, queuing
the opening block while the rest is made cannot cover the deficit.

### Public take checks [measured]

The frozen small.en recognizer produced these edit counts after English
normalization. Character totals exclude spaces. Speaker scores are median
cosines to the same public clip. Pitch is the median 10th–90th percentile
span in semitones across the six lines. None of the 54 takes had samples
at or above 0.999 in absolute value.

| Decoder | Word edits | Character edits | CAM++ | ERes2NetV2 | Pitch |
| --- | ---: | ---: | ---: | ---: | ---: |
| v2 Pro | 5/87 | 4/368 | 0.780 | 0.812 | 9.73 |
| Turbo, Table, Compact | 4/87 | 2/368 | 0.843 | 0.872 | 10.09 |
| Dev | 4/87 | 2/368 | 0.836 | 0.864 | 9.82 |
| Int8 | 4/87 | 2/368 | 0.851 | 0.862 | 10.37 |
| Prefix | 4/87 | 2/368 | 0.839 | 0.857 | 9.19 |
| Short | 4/87 | 2/368 | 0.846 | 0.877 | 10.18 |
| Short-int8 | 4/87 | 2/368 | 0.833 | 0.863 | 10.68 |

The one-word difference between v2 Pro and V5 on a single seed is inconclusive.
The higher V5 speaker scores make a listening comparison worth doing. Neither
speaker similarity nor pitch variation establishes naturalness or preference.

The six v2 Pro replay takes matched the original Rust takes to a maximum
absolute difference of 0.00006104 at 32 kHz. Resampling both to 24 kHz gave
at most 0.3012 dB mel-cepstral distortion and at least 0.99998 log-mel
correlation. Turbo, Table and Compact matched exactly on every line.

Each early policy has 18 fade endpoints over nine sentences. Two endpoints for
Prefix and one each for Short and Short-int8 exceeded their respective 95th
percentile of sample changes away from fades. The largest ratios to the local
median were 4.11 (line 0 at 0.60 s), 5.90 (line 3 at 0.64 s) and 4.30 (line 0
at 0.60 s), respectively. Those points deserve listening. A few changes this
large can occur away from joins as well.

## Which V5

The [upstream V5 release notes](https://github.com/RVC-Boss/GPT-SoVITS#v5-release-notes)
link to [three public files](https://huggingface.co/lj1995/GPT-SoVITS/tree/main/gsv-v5-pretrained).
The [model configuration](https://github.com/RVC-Boss/GPT-SoVITS/blob/6d51ffceafbf240145619af4c92408a6e54b7924/config.py#L10-L31)
selects the same `s1v3.ckpt` GPT as v2 Pro. The sound half is incompatible with v2 Pro weights.

| Public decoder [code] | Flow steps per window | Network evaluations | Output |
| --- | ---: | ---: | ---: |
| v2 Pro | None | One direct decoder call per sentence | 32 kHz |
| V5 Turbo | 4 | 4 | 48 kHz |
| V5 Dev | 32 | 64 with guidance 1.30 | 48 kHz |

These are [the upstream defaults](https://github.com/RVC-Boss/GPT-SoVITS/blob/6d51ffceafbf240145619af4c92408a6e54b7924/GPT_SoVITS/module/models_v5.py#L50-L83).
The 22-layer flow model runs over both reference and target.
Its ordinary window has at most 1,000 frames and at most 640 target frames at 100 Hz.
With the kit's short reference, 475 frames precede every pass.

[The source license](https://github.com/RVC-Boss/GPT-SoVITS/blob/6d51ffceafbf240145619af4c92408a6e54b7924/LICENSE)
and [model card](https://huggingface.co/lj1995/GPT-SoVITS/blob/8f8857563c040d542de108a2c18b0425abd6c9c5/README.md) say MIT.
The [F5-TTS code license](https://github.com/SWivid/F5-TTS/blob/229a5b709a5f296382b339785a6b0b1b7362ee91/LICENSE)
mentioned in [R6](../../../docs/R6_SOVITS_ONNX.md#licences-of-v5) is also MIT.
[F5-TTS's own pretrained models](https://github.com/SWivid/F5-TTS#license) carry separate terms.
Synthesis uses only GPT-SoVITS checkpoints. This experiment ships no third-party code, weights or takes.
Any distribution still needs a provenance and notices review.

### Relationship to the earlier run

[R6, December 24–25](../../../docs/R6_SOVITS_ONNX.md#speed-and-memory-on-a-processor)
reported 0.57–0.64 seconds per second of speech for v2 Pro, 2.3–4.6 for Turbo and
26–60 for Dev (16 takes, shared Xeon, four virtual CPUs) **[as reported]**.
Its V5 totals included the Rust GPT time from v2 Pro. This replay times just the
decoder with the same pinned public weights and the same kit reference. It measures
the actual arrival of PCM blocks. Differences between the two hosts, libraries
and timing boundaries prevent a speed comparison across those runs.

## Experiments

* **Table.** The [V5 flow loop](https://github.com/RVC-Boss/GPT-SoVITS/blob/6d51ffceafbf240145619af4c92408a6e54b7924/GPT_SoVITS/module/models.py#L1121-L1193)
  supplies the same four or 32 exact times in every window. The adaptive layer
  normalization projections in all 22 blocks and the final normalization layer
  receive only the time embedding.
  Evaluate each once per time in FP32, replace the dense matrices with rows indexed by
  the step, and reject unknown times. This preserves the attention computation,
  guidance, number of passes, random draws and full reference. Compare `turbo` with
  `table`. The optional `dev-table` variant was tested on a small synthetic
  network only. Memory during load includes materializing the model before
  converting these layers. The original download size stays the same.
* **Compact.** Start from `table`. Inspect the [static attention mask](https://github.com/RVC-Boss/GPT-SoVITS/blob/6d51ffceafbf240145619af4c92408a6e54b7924/GPT_SoVITS/f5_tts/model/backbones/dit.py#L134-L155)
  once per window. When every position is valid, pass no mask through the subsequent
  convolution and attention calls. The pinned [attention processor](https://github.com/RVC-Boss/GPT-SoVITS/blob/6d51ffceafbf240145619af4c92408a6e54b7924/GPT_SoVITS/f5_tts/model/modules.py#L285-L309)
  would otherwise expand the mask across 16 heads on every layer and step. Test
  parity because the underlying attention kernel can differ.
* **Int8.** Start from `compact` and dynamically quantize only the linear layers
  of the 22 transformer blocks, leaving the conditioning tables, text encoder and
  vocoder in FP32. This can change the take. The conversion uses PyTorch's dynamic
  quantization API in the pinned CPU build. That API raises a deprecation warning.
* **Prefix.** With Turbo's tables, expose the first 24 semantic tokens to the encoder
  at speed 0.95. Use 640 ms of core features and 120 ms of future context, holding
  back at least another 240 ms of encoder output. Emit 600 ms of audio. When the
  remaining tokens arrive, re-encode the sentence, use the last 320 ms of the accepted
  prefix to condition the suffix, vocode with 240 ms of left context, and blend over
  the withheld 40 ms. There is one early boundary per eligible sentence.
* **Short.** Change only the first flow call in `prefix`. Give it the last 128
  reference frames in place of 475. Keep the speaker embedding from the whole clip.
  The suffix gets the full reference budget again. Changing tensor lengths can also
  change the noise draws.
* **Short-int8.** Combine `short` with the same table, mask optimization and dynamic
  int8 layers as `int8`. This experimental policy keeps Turbo's four flow steps,
  returns 600 ms first, then restores the 475-frame conditioning budget including
  32 frames of accepted history. All early variants can change timbre and joins.

These are experiments inspired by [the optional semantic stream](https://github.com/RVC-Boss/GPT-SoVITS/blob/6d51ffceafbf240145619af4c92408a6e54b7924/GPT_SoVITS/TTS_infer_pack/streaming.py#L210-L315).
Upstream [documents the accelerated mode](https://github.com/RVC-Boss/GPT-SoVITS/blob/6d51ffceafbf240145619af4c92408a6e54b7924/docs/en/semantic_streaming.md)
for v2 Pro Plus and both V5 variants. It needs a supported GPT accelerator, receives
the full text and estimates playback from emitted samples. v2 Pro is outside this
mode's supported set. V5 can attend to future tokens, so holding back some features
still leaves an audible difference possible. The ordinary upstream path
[falls back to fragments for V5](https://github.com/RVC-Boss/GPT-SoVITS/blob/6d51ffceafbf240145619af4c92408a6e54b7924/GPT_SoVITS/TTS_infer_pack/TTS.py#L1214-L1217).
Here all tokens are available to the driver upfront. The first decoder call gets a
prefix, with no wait for the GPT. `playout_deficit_s` is the additional start buffer
needed for uninterrupted playback in this replay. It is the largest positive difference
between wall time since first PCM and the duration already emitted. Small time to
first PCM with a large deficit would still leave the player waiting. `compare.py`
adds this deficit to first PCM on each line to estimate the earliest continuous
start. It counts lines within 4.8 s by each criterion and reports the gap before
the second block for every line with more than one.

## Transfer to v2 Pro

* Reuse work whose inputs are fixed. For v2 Pro those inputs are the speaker
  embedding for the voice and the text features for the sentence. The parent
  experiment splits these computations from the changing acoustic window.
  v2 Pro has no repeated flow steps, so the timestep table itself does not transfer.
* Reuse an accepted tail and spend available playback time on longer later windows.
  The [upstream scheduler](https://github.com/RVC-Boss/GPT-SoVITS/blob/6d51ffceafbf240145619af4c92408a6e54b7924/GPT_SoVITS/TTS_infer_pack/streaming.py#L97-L139)
  estimates slack from elapsed time. A bounded worker can also use measured queue occupancy.
* A full attention mask can be redundant for a single unpadded sequence. Keep the
  causal mask and any padding mask where future or unused positions really exist,
  including the v2 Pro fixed GPT cache. The V5 int8 test changed decoder samples
  while holding tokens fixed. Quantizing the GPT can also change the tokens.
* [Graph capture and FlashAttention](https://github.com/RVC-Boss/GPT-SoVITS/blob/6d51ffceafbf240145619af4c92408a6e54b7924/tools/acceleration.py)
  target the shared autoregressive model. Fixed buffers and cache positions suit v2 Pro,
  subject to parity. The CUDA implementations need a real card benchmark and provide
  no CPU or DirectML result here. The optional
  [DiT residual cache](https://github.com/RVC-Boss/GPT-SoVITS/blob/6d51ffceafbf240145619af4c92408a6e54b7924/GPT_SoVITS/module/cache_dit.py)
  skips changing computations. It is off throughout this comparison.

## A smaller local engine under Koaxia's control

Start with the Rust worker. It can keep a verified voice warm, limit the
number of simultaneous requests and cancel stale work. The ONNX Runtime
builder accepts a thread count per session and the CPU, CUDA or DirectML
provider. Today V2 loads GPT and both decoder stages on one device.
A separate placement for each stage needs new routing, explicit transfer
timers and proof of where each operation ran. No NPU path was tested.
On a shared-memory SoC, measure memory bandwidth, sustained clocks and
energy alongside response time. An execution provider alone sets no
power or frame-time guarantee.

**[Calculated from the pinned public graphs]** A growing FP32 GPT plus
both FP32 decoder files occupies 469.3 MiB on disk. Substituting the
int8 GPT gives 251.9 MiB. The fixed start, step and two decoder files
occupy 769.8 MiB in FP32 and 387.2 MiB in FP16. These sizes exclude the
front end and say nothing about actual residency. Each fixed key/value
set has 24 layers, 2 arrays per layer and 512 values per slot per array.
At 1,024 slots that is 96 MiB in FP32 or 48 MiB in FP16. Double those
figures at 2,048 slots. The fixed CPU path binds one set. A card alternates
two sets and can keep more than one room. Never relax the attention mask
or replace the approved voice to save space.

For an independent acoustic model, start with the existing [Rust student](../student/README.md)
and [bounded handoff](../stream/README.md) in an offline test. The student
predicts duration, pitch, voicing and a spectral envelope with 59,853
parameters. Its source-filter vocoder can release 20 ms frames. It has no
cloning path. A future design could instead predict short acoustic blocks
from phones, stress and a consented speaker code, then feed a stateful
causal vocoder. Test the first phone, joins, pauses and cancellation before
increasing model size. Keep a voice pack's model, speaker data, consent
scope and license independently versioned. [Koaxia's source terms](../../../LICENSE.md)
cover its own code and documentation. They confer no rights in upstream
weights, the teacher, its data, or a person's voice.

## Replay the current split decoder

This route uses only the approved, 20-file legacy format 3 inventory and the
public reference. Keep the Beta qualification profile separate. A different
voice hash is a hard stop. Make no changes to the model folder. Use a fresh,
private scratch directory outside the checkout for each campaign.

Use the pinned public inputs described below. Set `SOURCE` to the verified
upstream input tree, `MODEL` to the strict public format 3 export and `ASSETS` to
the folder matching [upstream.tsv](upstream.tsv). Set `SAY` to the release
`sovits-say` binary, `ORT_DYLIB_PATH` to the checked CPU library and `S` to
scratch. Use the matching native export interpreter as `EXPORT_PY` for fixture
creation. The measured export used Python 3.12 and PyTorch 2.8.0+cpu. The
separate replay environment used PyTorch 2.16.0+cpu and ONNX Runtime 1.32.0.
Set `ASR` and `CTC` to the local, pinned [small.en](../README.md) and
[Wav2Vec2](../CTC.md) folders. Keep the public and any personal model trees apart.

Run from the repo root. Replace `0,2` with a pair of distinct physical cores
available to the process. Use the same pair throughout. The fixture builder
checks all upstream V2 inputs, reproduces the public voice bytes and emits
a separate speaker graph. Keep its receipt independently from the fixture.
Only the recorded 0.90 and 0.95 recipes with a 0.3 s pause are accepted.
The older one-graph export supports just 0.95 here.

```bash
set -eo pipefail
umask 077
V=research/low-latency/v5
export HF_HUB_OFFLINE=1 TRANSFORMERS_OFFLINE=1 OPENBLAS_NUM_THREADS=1 OMP_NUM_THREADS=2 MKL_NUM_THREADS=2
export NUMBA_CACHE_DIR="$S/numba"
cpu=(taskset -c 0,2)
python -B -m pytest -q -p no:cacheprovider "$V/test_v5.py"
"${cpu[@]}" "$EXPORT_PY" -IB "$V/format3.py" --source "$SOURCE" --onnx "$MODEL" \
  --out "$S/fixture" > "$S/receipt.json"
pin=$(jq -er .fixture_sha256 "$S/receipt.json")
common=(--assets "$ASSETS" --onnx "$MODEL" --fixtures "$S/fixture" --fixture-sha256 "$pin" --threads 2)
for seed in 1234 1235 1236
do
  R="$S/seed-$seed"
  mkdir "$R"
  "${cpu[@]}" "$SAY" --model "$MODEL" --provider cpu --threads 2 --cache growing --seed "$seed" \
    --speed 0.90 --interval 0.3 --bench 1 --lines app/sovits/tests/data/lines.txt --json "$R/base.json" --out "$R/base"
  for arm in pro turbo
  do
    "${cpu[@]}" python -IB "$V/replay.py" "$arm" "${common[@]}" --report "$R/base.json" --out "$R/$arm"
    if [[ $arm == pro ]]
    then
      "${cpu[@]}" python -IB "$V/compare.py" "$MODEL" "$S/fixture" "$R/pro" --rust "$R/base" --receipt "$S/receipt.json"
    fi
  done
  "${cpu[@]}" python -IB "$V/compare.py" "$MODEL" "$S/fixture" "$R/pro" "$R/turbo" \
    --rust "$R/base" --receipt "$S/receipt.json" > "$R/compare.jsonl"
  "${cpu[@]}" python -B "$V/../score.py" "$ASR" "$R/pro" "$R/turbo" --suite parity --threads 2 > "$R/asr.jsonl"
  "${cpu[@]}" python -B "$V/../ctc_score.py" "$CTC" "$R/pro" "$R/turbo" --suite parity --threads 2 > "$R/ctc.jsonl"
done
python -B "$V/../blind.py" "$S/listen-turbo" --replay \
  --pair "$S/seed-1234/pro" "$S/seed-1234/turbo" --pair "$S/seed-1235/pro" "$S/seed-1235/turbo" \
  --pair "$S/seed-1236/pro" "$S/seed-1236/turbo"
```

Each replay uses the same per-sentence IDs, tokens and seed as the Rust baseline.
Turbo must reproduce the public prompt's 133 semantic tokens and receives the
40 transcript phones. It computes its own reference features and mel. V2's
speaker conditioning and decoder weights cannot substitute for those inputs.
Version 3 checks the split latent and sound graphs without a padded grid or
peak normalization. A whole-sentence run with a cut, early handoff or altered
settings is invalid. `compare.py` validates the saved WAVs, compares the same
measured line order and CPU assignment and recomputes the earliest possible
continuous start from every arrival. It preserves the historical interpolated
statistics and gives nearest ranks for a warmed initial pass. Use only those
six initial slots per seed for the screen.

### Check a fixed waveform graph in Rust

Use seed 1234, zero-based line 3. The extra export runs **after** timing and
checks the complete PyTorch take again before writing the two test graphs.
The graphs, mel and float oracle are private test inputs. Keep their directory
outside every checkout and kit. A failed export has no valid receipt in its
parent report. Trust only receipts from a verified local run.

```bash
D="$S/vocoder-check"
"${cpu[@]}" python -IB "$V/replay.py" turbo "${common[@]}" --report "$S/seed-1234/base.json" \
  --out "$D" --lines 3 --no-warm-up --export-vocoder
cmp "$D/line3.wav" "$S/seed-1234/turbo/line3.wav"
digest=$(jq -er .vocoder_receipt_sha256 "$D/timings.json")
cargo test --locked --release --manifest-path "$V/../Cargo.toml" -p speech-hybrid --example v5_vocoder
"${cpu[@]}" cargo run --locked --release --manifest-path "$V/../Cargo.toml" -p speech-hybrid \
  --example v5_vocoder -- "$D/vocoder" "$digest"
```

The fixed graph masks unused mel frames, upsampling outputs, residual blocks
and final samples. Its 128 input frames each map to 480 samples at 48 kHz.
Tracing the five strides and residual convolutions with
`export_sovits_onnx.sound_context` gives 12 frames of necessary context per
side. The Rust example keeps the first 116 frames, then 104 per interior
call. Only the real sentence end can release the remaining right context.
There is no crossfade. Both graphs are checked against the same unquantized
upstream waveform, with a maximum absolute sample tolerance of 0.005.
Shorter prefixes get their own dynamic oracle. The graph shape check
`rebuilds` is static analysis. DirectML compilation and timing require a card.

### Repeat the waveform schedule comparison

Continue with the trusted fixture above. The optional final argument picks
one graph and schedule per process. `check` verifies all four against the
complete upstream float waveform, then tests shortened inputs against the
dynamic graph and stops all three streaming consumers after one callback.
The two-argument command still compares whole and fixed calls.

```bash
manifest="$V/../Cargo.toml"
cargo build --offline --locked --release -p speech-hybrid --example v5_vocoder --manifest-path "$manifest"
target=$(cargo metadata --no-deps --offline --locked --format-version 1 --manifest-path "$manifest" | jq -er .target_directory)
demo="$target/release/examples/v5_vocoder"
R="$S/wave-batches"
mkdir "$R" "$R/trials"
ORT_DYLIB_PATH=$(realpath -e "$ORT_DYLIB_PATH")
export ORT_DYLIB_PATH
sha256sum "$demo" "$ORT_DYLIB_PATH" > "$R/build.sha256"
"${cpu[@]}" "$demo" "$D/vocoder" "$digest" check > "$R/check.json"
"${cpu[@]}" "$demo" "$D/vocoder" "$digest" trim > "$R/trim.json"
"${cpu[@]}" python -IBS - "$R/trials" "$demo" "$D/vocoder" "$digest" <<'PY'
from itertools import permutations
from pathlib import Path
import hashlib, json, os, subprocess, sys, tempfile, time

out, program, fixture, digest = sys.argv[1:]
def sha(path):
    with open(path, "rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()

with (Path(out) / "build.json").open("x") as f:
    json.dump(dict(binary=sha(program), runtime=sha(os.environ["ORT_DYLIB_PATH"]),
                   receipt_sha256=digest, affinity=sorted(os.sched_getaffinity(0))), f)
for block, order in enumerate(permutations(("whole", "window", "growing"))):
    for pos, arm in enumerate(order):
        with tempfile.TemporaryFile() as dst:
            start = time.monotonic()
            with subprocess.Popen([program, fixture, digest, arm], stdout=dst) as child:
                _, status, usage = os.wait4(child.pid, 0)
                child.returncode = os.waitstatus_to_exitcode(status)
                if child.returncode:
                    raise SystemExit("waveform check failed")
            elapsed = time.monotonic() - start
            dst.seek(0)
            trial = json.load(dst)
        with (Path(out) / f"{block}-{pos}.json").open("x") as report:
            json.dump(dict(trial=trial, block=block, position=pos, peak_kib=usage.ru_maxrss,
                           cpu_seconds=usage.ru_utime + usage.ru_stime,
                           process_wall_seconds=elapsed), report, allow_nan=False)
PY
sha256sum --check "$R/build.sha256"
```

The collector above repeats the single-clip comparison. To isolate the
schedule on that clip, use a separate fresh output folder and change the
three names in `permutations` to `("window", "trim", "growing")`. The
standalone `trim.json` only checks the selected mode. The other eight
fragments require the separate upstream mel inputs and a measurement
driver outside this example. Do not pool the two studies.

Keep the six process blocks distinct. Pair by block and warm take index.
For each take, `arrivals_ms_samples` records elapsed milliseconds and the
number of samples already delivered. The ideal continuous start in ms is
`max_i(arrival_ms[i] - prior_samples[i] / 48)`. Take the maximum after
subtracting each block's own offset. It can occur before the last block.
Compare it to the first arrival before ranking. Verify the graph receipt,
sample rate, device, runtime, threads and output length across all arms.
Reject a changed receipt, malformed take, missing slot or error over 0.005.
For 24 observations the nearest ranks are the 12th and 23rd sorted values.
Each process's CPU cost includes loading and all five checked takes.
Divide by five times the clip duration. Use Linux peak RSS in KiB.

### A future hybrid comparison

Use an isolated manual Beta build and the approved V2 control. Verify the
provider actually selected for each graph. A software renderer can check
correctness only. Compare CPU throughout, then the same CPU GPT with encoder,
flow and vocoder on a card, then move the GPT separately. Lock the model
digests, text, seed, sampling and playback settings for each pair. Verify
the encoder and all four flow steps against upstream before changing precision
or cache policy. Start with exact lengths. Test a masked 1,000-frame flow
bucket separately at both sides of the 525-target-frame boundary. Start
with 475 reference frames. For the following window keep the first 443
and append the last 32 predicted frames from the preceding window. Confirm
padding cannot enter attention, residual paths or the valid output.

On a qualified host alternate orders, discard a warm sweep and measure at
least 20 takes per line. Measure process-cold and first-after-load separately.
Log GPU model, driver, provider, precision, power mode and actual process
memory. Separate graph compile, conditioning, token generation, transfers,
synchronized graph execution, first playable block, stalls and completion.
Run idle, frame-capped and uncapped game cases with the same scene and a game-only
control. Record frame-time p95/p99, peak VRAM, CPU seconds per audio second,
drops, cancellation latency, 4.8 s watchdog misses and 6 s bridge misses.
Keep worker transport separate with the existing scripted-voice
[`link_overhead` check](../../../docs/RUST_PLAN.md#keeping-the-checked-worker-socket-2026-12-26).
No fallback, installer, profile or opt-in change follows from a benchmark.

## Reproduce the historical format 2 comparison

These commands require an already verified public format 2 export with
`vits.onnx`, `sv.onnx` and the matching historical fixtures. The
[current workflow](../../../.github/workflows/sovits.yml) exports a split
decoder. For that model use the format 3 instructions above. Never rename
graphs, move voices between profiles or combine their scores.
Run from the repository root. Set `S` to a fresh scratch directory
outside every checkout, `SAY` to the release build of `sovits-say`, and
`KAFKA_SOVITS_MODEL`, `KAFKA_SOVITS_FIXTURES` and `ORT_DYLIB_PATH` to the verified
inputs. Keep the reports, model files and takes there. The additional public download
is 1,590,780,882 bytes. `upstream.tsv` pins paths, byte counts and SHA-256 digests
at the [source](https://github.com/RVC-Boss/GPT-SoVITS/tree/6d51ffceafbf240145619af4c92408a6e54b7924)
and [model revision](https://huggingface.co/lj1995/GPT-SoVITS/tree/8f8857563c040d542de108a2c18b0425abd6c9c5/gsv-v5-pretrained)
used by R6. Only `assets.py` fetches files. Replay stages checked source in a fresh
directory, verifies the selected public weights, loads tensors with `weights_only=True`
and requires strict state dictionaries. For each V5 variant it checks the reference
tokens by quantizing the public HuBERT features again. Choose two available CPU
IDs on different cores for `taskset`. The example uses the pair on the test host.

```bash
V=research/low-latency/v5
export NUMBA_CACHE_DIR="$S/numba" OMP_NUM_THREADS=2 MKL_NUM_THREADS=2 OPENBLAS_NUM_THREADS=1
python -m pip install x-transformers==2.35.24 einops==0.8.2 librosa==1.0.1 tqdm==4.70.2
python -m pytest -q "$V/test_v5.py"
python -I "$V/assets.py" "$S/v5-inputs"
"$SAY" --model "$KAFKA_SOVITS_MODEL" --provider cpu --threads 2 --seed 1234 \
  --bench 1 --json "$S/base.json" --out "$S/base" --lines app/sovits/tests/data/lines.txt
common=(--assets "$S/v5-inputs" --onnx "$KAFKA_SOVITS_MODEL" --fixtures "$KAFKA_SOVITS_FIXTURES"
        --report "$S/base.json" --threads 2)
replay=(taskset -c 0,2 python -I "$V/replay.py")
"${replay[@]}" pro    "${common[@]}" --out "$S/pro"
"${replay[@]}" turbo  "${common[@]}" --out "$S/turbo" --profile
"${replay[@]}" dev    "${common[@]}" --out "$S/dev"
"${replay[@]}" table  "${common[@]}" --out "$S/table"
"${replay[@]}" compact "${common[@]}" --out "$S/compact"
"${replay[@]}" int8   "${common[@]}" --out "$S/int8"
"${replay[@]}" prefix "${common[@]}" --out "$S/prefix"
"${replay[@]}" short  "${common[@]}" --out "$S/short"
"${replay[@]}" short-int8 "${common[@]}" --out "$S/short-int8"
python -I "$V/compare.py" "$KAFKA_SOVITS_MODEL" "$KAFKA_SOVITS_FIXTURES" \
  "$S/pro" "$S/turbo" "$S/dev" "$S/table" "$S/compact" "$S/int8" "$S/prefix" \
  "$S/short" "$S/short-int8" --rust "$S/base"
python -I "$V/compare.py" "$KAFKA_SOVITS_MODEL" "$KAFKA_SOVITS_FIXTURES" "$S/turbo" "$S/table" "$S/compact" --exact
```

Each run uses a fresh process and output directory. A warm-up of the first selected
line precedes the requested rounds. Use `--lines 4` for a bounded smoke test or
`--rounds 20` for repeated timings. The output records each arrival and checks
finite PCM, length and identical repeat fingerprints. RTF divides elapsed work by
audio duration including the same 300 ms pauses as the Rust baseline. Quantiles use
linear interpolation. After capturing peak RSS, `--profile` verifies exact
projection outputs and alternates the original and lookup sweeps 20 times each.
It separately times 20 pairs of the first attention layer with a full mask and
without one. This isolated test uses synthetic activations at the first prefix
length and the real model weights.

`compare.py` checks that the compared reports use the same seed, phoneme IDs and
semantic tokens. With `--rust` it checks Pro against the original 32 kHz Rust takes
within the 0.005 sample tolerance of the parity test and runs
[`compare_wavs.py`](../../../tools/compare_wavs.py) on both at 24 kHz. It also scores cosine
similarity to the public clip with the exported
speaker model, after resampling to 16 kHz. v2 Pro uses that same speaker model in
conditioning. The score is a proxy and may favor v2 Pro. It compares the jumps at
both ends of a fade to the median absolute sample change in the surrounding 20 ms
and samples control points away from joins. For recognition, pitch and an independent
speaker comparison, use the parent experiment's pinned recognizer and CAM++
graph. The local scoring command uses the same order as the folders below.

```bash
python -I "$V/../score.py" "$ASR" "$S/pro" "$S/turbo" "$S/dev" "$S/table" \
  "$S/compact" "$S/int8" "$S/prefix" "$S/short" "$S/short-int8" --speaker "$CAMPPLUS" --threads 2
```

### Matched listening runs

**Not heard.** The timing sweep uses seed 1234. For a listening test, keep both
arms fixed and generate two more public Rust baselines. Each decoder takes the
seed from its matching report and adds the sentence index for its noise.
Use all six lines in each run. Here is the v2 Pro and whole Turbo comparison,
continuing from the same shell and using the existing seed 1234 outputs.

```bash
for seed in 1235 1236; do
  R="$S/$seed"
  mkdir "$R" || exit 1
  "$SAY" --model "$KAFKA_SOVITS_MODEL" --provider cpu --threads 2 --seed "$seed" \
    --json "$R/base.json" --out "$R/base" --lines app/sovits/tests/data/lines.txt
  for arm in pro turbo; do
    "${replay[@]}" "$arm" --assets "$S/v5-inputs" --onnx "$KAFKA_SOVITS_MODEL" \
      --fixtures "$KAFKA_SOVITS_FIXTURES" --report "$R/base.json" --threads 2 --out "$R/$arm"
  done
  python -I "$V/compare.py" "$KAFKA_SOVITS_MODEL" "$KAFKA_SOVITS_FIXTURES" \
    "$R/pro" "$R/turbo" --rust "$R/base"
  python -I "$V/../score.py" "$ASR" "$R/pro" "$R/turbo" --speaker "$CAMPPLUS" --threads 2
done
python -B "$V/../blind.py" "$S/listening-pro-turbo" --replay \
  --pair "$S/pro" "$S/turbo" --pair "$S/1235/pro" "$S/1235/turbo" --pair "$S/1236/pro" "$S/1236/turbo"
```

Use only the private `listen/` subdirectory for listening and keep the key hidden
until ratings are complete. For another pair, reuse the same baselines and add
only the missing decoder outputs for the two additional seeds. Compare whole
Turbo with Dev for likeness and expression, whole Turbo with Prefix for timing
and joins, Prefix with Short for the reference change, and Int8 with Short-int8
for the full effect of the early policy. On lines 0, 3 and 5
(zero-based), check the first word against the rest of the sentence and listen
for any click or step 0.60–0.64 s into each sentence. The owner decides whether
any take is preferred.

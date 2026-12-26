# V5 decoder replay

This Linux experiment compares decoders using the same public reference, six lines,
phoneme IDs, and sampled semantic tokens. It can show whether waiting for the decoder
alone would exhaust the server's 4.8 s budget. It excludes text processing, token
generation, transfer to the game and playback. Python, PyTorch and upstream native
dependencies are for offline measurements only. None ships, starts with the worker
or serves requests. The player runtime and model inference stay in Rust. This
experiment changes no kit, installer, runtime default or release.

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
and [model card](https://huggingface.co/lj1995/GPT-SoVITS) say MIT.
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

## Reproduce on a Linux CPU

Use the [public v2 Pro export and parity checks](../../../.github/workflows/sovits.yml)
with `--voice-graphs --verify --fixtures` and the kit's default clip. Run from the
repository root with a trusted, local export. Set `S` to a fresh scratch directory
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

# V5 decoder replay

This Linux experiment compares decoders using the same public reference, six lines,
phoneme IDs, and sampled semantic tokens. It can show whether waiting for the decoder
alone would exhaust the server's 4.8 s budget. It excludes text processing, token
generation, transfer to the game and playback. Python, PyTorch and upstream native
dependencies are for offline measurements only. None ships, starts with the worker
or serves requests. The player runtime and model inference stay in Rust. This
experiment changes no kit, installer, runtime default or release.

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
This experiment uses only the GPT-SoVITS checkpoints. It ships no third-party code, weights or takes.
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
  supplies the same four or 32 exact times in every window. The 22 adaptive layer
  normalization projections and the output projection receive only the time embedding.
  Evaluate each once per time in FP32, replace the dense matrices with rows indexed by
  the step, and reject unknown times. This preserves the attention computation,
  guidance, number of passes, random draws and full reference. Compare `turbo` with
  `table`, and `dev` with `dev-table`. Memory during load includes materializing
  the model before converting these layers. The original download size stays the same.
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
  change the noise draws. Both prefix modes can change delivery, timbre and joins.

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
first PCM with a large deficit would still leave the player waiting.

## Transfer to v2 Pro

* Reuse work whose inputs are fixed. For v2 Pro those inputs are the speaker
  embedding for the voice and the text features for the sentence. The parent
  experiment splits these computations from the changing acoustic window.
  v2 Pro has no repeated flow steps, so the timestep table itself does not transfer.
* Reuse an accepted tail and spend available playback time on longer later windows.
  The [upstream scheduler](https://github.com/RVC-Boss/GPT-SoVITS/blob/6d51ffceafbf240145619af4c92408a6e54b7924/GPT_SoVITS/TTS_infer_pack/streaming.py#L97-L139)
  estimates slack from elapsed time. A bounded worker can also use measured queue occupancy.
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
python -I "$V/compare.py" "$KAFKA_SOVITS_MODEL" "$KAFKA_SOVITS_FIXTURES" "$S/turbo" "$S/table" --exact
python -I "$V/compare.py" "$KAFKA_SOVITS_MODEL" "$KAFKA_SOVITS_FIXTURES" "$S/pro" "$S/compact" "$S/int8" "$S/prefix" "$S/short" "$S/dev" --rust "$S/base"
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
  "$S/compact" "$S/int8" "$S/prefix" "$S/short" --speaker "$CAMPPLUS" --threads 2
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
Turbo with Dev for likeness and expression, whole Turbo with prefix for timing
and joins, and prefix with short for the reference change. On lines 3 and 5
(zero-based), check the first word against the rest of the sentence and listen
for any click or step 0.60–0.64 s into each sentence. The owner decides whether
any take is preferred.

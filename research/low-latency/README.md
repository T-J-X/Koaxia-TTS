# Streaming speech experiments

This directory builds separately from the app. It changes no player settings,
installer, bridge, HTTP API, kit or release workflow. All speech and model
outputs belong in scratch outside every checkout. Use only the repository's
public short reference in this experiment. **Not heard.** No private voice or
Windows game session was tested.

## What is being compared

| Mode | Engine and schedule [code] | Purpose |
| --- | --- | --- |
| `sentence` | Existing V2 Pro, growing cache, each sentence in one piece | CPU reference |
| `chunks` | Existing `Faster::chunks` forced to 24, then 48 | The app's experimental early-audio control, forced here on CPU |
| `split` | Same sampler and whole sentence, four ONNX graphs | Check graph boundaries, output samples and token parity |
| `serial` | Split model with bounded window history, one stage at a time | Separate the effect of early rendering from overlap |
| `pipeline` | Same windows with simultaneous token and acoustic work | Deterministic candidate |
| `adaptive` | Choose subsequent window sizes from the playout lead | Check whether variable scheduling helps under load |
| `lux` | Existing Rust LuxTTS streaming with an external phoneme helper | Different model with the same short reference |
| `piper` | Existing isolated worker over its framed pipe | Different trained voice, including the pipe |

[V5 replay](v5/README.md) compares the actual public Turbo and Dev decoders using
the same V2 Pro semantic tokens. The hybrid borrows the idea of increasing the
amount of work per window as speech gets ahead of playback from
[upstream streaming](https://github.com/RVC-Boss/GPT-SoVITS/blob/6d51ffceafbf240145619af4c92408a6e54b7924/GPT_SoVITS/TTS_infer_pack/streaming.py).
Its decoder weights come entirely from V2 Pro.

The [student](student/README.md) is a distinct small neural acoustic model and
source-filter vocoder trained on synthetic English. It measures a lower-cost
design with a different voice. The [transport](stream/README.md) includes
incremental text processing, backpressure and cancellation tests. All Rust
hybrid modes use its same persistent worker. They time complete benchmark
lines, including the production English phoneme front end. No phrase or PCM
replay cache is used.

## Hybrid design

1. On the build machine `prepare.py` finds subgraphs whose inputs depend only
   on the speaker, or only on the sentence. It extracts them and separates
   the acoustic model from the waveform generator. Four float probes must
   match the original graph before the output directory is published.
2. Compute the speaker projections once, then free the speaker session.
   Compute phoneme attention keys and values once per sentence. Move the
   growing transformer K/V outputs directly into the next call. Keep the
   release sampler, seed progression, stop conditions and CPU provider.
3. In overlap modes, send tokens through a bounded 24-token channel. Reserve
   half the requested model threads for the semantic stage, rounding down.
   Use the rest for waveform work. Drop the receiver on error or cancellation
   before joining the scoped producer. Native calls are not interruptible.
   A real process watchdog would still be necessary.
4. Begin with nine committed tokens plus four of lookahead. Keep twelve past
   tokens for acoustic attention. Draw noise in absolute frame order so that
   an overlap sees the same noise twice. Hold three latent frames and mix
   three predicted frames before the next upsampling call. Feed eight
   earlier immutable latent frames to the vocoder for context. Resample
   continuously to 24 kHz, counting each output sample once. This changes
   the waveform compared with a whole sentence.
5. A blocked consumer cannot make the model run arbitrarily far ahead.
   Superseding a line discards queued PCM and wakes blocked sends. Decoder
   state, RNG and token cache belong to the current sentence. A cancelled
   line never supplies the next line's conditioning.

## Reproduce on Linux

Use the repository's [pinned CPU export environment](../../.github/workflows/sovits.yml)
with Python 3.12, Rust supporting edition 2024 and the upstream model licenses.
Choose a local scratch directory with room for the exports. From the repo root,
set `S` to a fresh absolute directory outside every checkout. Do not put any
private voice in this folder. Set the runtime path to the CPU library from
the same ONNX Runtime wheel.

```sh
mkdir -p "$S"
export NUMBA_CACHE_DIR="$S/numba"
export KAFKA_SOVITS_MODEL="$S/pro"
export KAFKA_SOVITS_FIXTURES="$S/fixtures"
export SPEECH_GRAPHS="$S/split"
export ORT_DYLIB_PATH="$(python -c 'import onnxruntime as o, pathlib; print(next((pathlib.Path(o.__file__).parent / "capi").glob("libonnxruntime.so.*")))')"
python tools/fetch_sovits_weights.py "$S/upstream"
python -I tools/export_sovits_onnx.py --gpt-sovits "$S/upstream" \
  --out "$KAFKA_SOVITS_MODEL" --voice-graphs --int8 --two-graphs --verify \
  --fixtures "$KAFKA_SOVITS_FIXTURES"
(cd app && cargo test --locked --release -p kafka_sovits --lib --test parity --test packages)
cd research/low-latency
python prepare.py "$KAFKA_SOVITS_MODEL" "$SPEECH_GRAPHS"
cargo build --locked --release -p speech-hybrid
cargo test --locked --release --workspace
cargo test --locked --release -p speech-hybrid -- --ignored
python -m pytest -q test_measure.py
```

Set `BIN` to `target/release/speech-hybrid`, or the corresponding file under
`CARGO_TARGET_DIR`. Choose CPU IDs available to the process. Keep clocks,
thread counts, inputs and other CPU work fixed for the comparison. An initial
smoke run can use `--blocks 1 --rounds 1`. For measurements use alternating
full runs in one sitting.

```sh
taskset -c 0,1 python measure.py "$S/warm" --bin "$BIN" --threads 2 \
  --quant int8 --modes sentence chunks pipeline --blocks 2 --rounds 20
taskset -c 0,1 python measure.py "$S/cold" --bin "$BIN" --threads 2 \
  --quant int8 --modes sentence chunks pipeline --cold --blocks 4
```

The harness checks the public prompt and the split model's source fingerprint.
Each warm process discards a complete six-line pass, then cycles through the
same six different lengths. A cold process speaks only the designated line.
The OS file cache is left alone. The throwaway directory contains WAVs, JSON
reports, an aggregate and a per-take CSV. Do not commit those files.

## Read the timings

- **First PCM** starts at request submission and ends at receipt of the first
  nonempty 24 kHz mono PCM16 frame. **Active** ends at receipt of the frame
  completing the first 20 ms window over −45 dBFS RMS. Neither includes an
  audio device or game.
- **Extra buffer** is the maximum across chunks of arrival delay since first
  PCM minus audio already available before that chunk, floored at zero.
  **Playable onset** adds the extra buffer and leading quiet audio to first PCM.
  It is a retrospective lower bound for uninterrupted playback. It requires
  knowledge of later arrivals and cannot guarantee live performance.
- **End to end** ends when the consumer receives completion. Cold first and
  completion times add engine load. The Rust measurements exclude process
  creation. Piper starts its isolated child in load time. **RTF** divides
  request time without load by generated seconds, including the release
  sentence pauses. Lower is faster. Report p50 and p95 by nearest rank.
- **CPU seconds per audio second** use Linux user and kernel ticks. **Peak
  RSS** uses the worker process high-water mark. The app control keeps a
  copy of the complete synthesis and each fragment. The split worker does
  not. Lux helper memory and CPU are outside these process counters.
- Sample counts and token hashes must agree for matched V2 Pro runs. The
  existing forced chunk control uses local rounding and waveform overlap,
  so lengths can differ. It must still match tokens. The two new streaming
  schedules may differ from each other. Keep timing and quality separate.

## Listening and recognition

Use full-precision CPU `sentence` as the listening reference. Compare one
change per blind pack. Repeat the two-arm run for three distinct seeds,
for example 1234, 2345, 3456. Use `--quant fp32 --rounds 1 --blocks 1`
and the same thread count. `blind.py` takes three `--pair` arguments, each
followed by the two corresponding `sentence-0-0` and `pipeline-0-0` folders.
It verifies the WAV hashes, matches active RMS with shared peak headroom,
balances A/B position per seed, and randomizes the order. Give the listener
only `listen/`. Keep the key separate until the ratings are locked.

First transcribe without reading the text. Then compare both with the same
public reference. Rate naturalness, speaker match and rhythm independently
from 1 (poor) to 5 (excellent). Mark times of clicks, cut syllables, unnatural
pauses or changes in tone. Choose A, B or tie. In particular, compare the
question, the number and the long final sentence. Retain ties and all seeds.
Report per-listener paired votes and per-line failures. A faster result never
substitutes for the owner's listening verdict.

For an offline ASR cross-check, use `score.py MODEL TAKES...` with
[faster-whisper small.en](https://huggingface.co/Systran/faster-whisper-small.en/tree/d1d751a5f8271d482d14ca55d9e2deeebbae577f)
and `faster-whisper==1.2.1`. The script checks the graph hash, resamples
to 16 kHz, and uses beam five, temperature zero and no history. It sums
Levenshtein errors over normalized words and non-space characters before
dividing. `--speaker` accepts the pinned
[CAM++ graph](https://huggingface.co/FunAudioLLM/CosyVoice2-0.5B/tree/eec1ae6c79877dbd9379285cf8789c9e0879293d).
Cosine to the reference and pitch range are descriptive proxies. CAM++ is
also part of CosyVoice2's conditioning. None of these metrics proves
naturalness, identity or human intelligibility.

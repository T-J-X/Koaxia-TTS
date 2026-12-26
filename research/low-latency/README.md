# Streaming speech experiments

This directory builds separately from the app. It changes no player settings,
installer, bridge, HTTP API, kit or release workflow. All speech and model
outputs belong in scratch outside every checkout. Use only the repository's
public short reference in this experiment. **Not heard.** No private voice or
Windows game session was tested.

## What runs in Rust

The hybrid worker, English phoneme front end, sampling, scheduling, joins,
resampling, pipe and periodic load probe are Rust. The V2 Pro neural graphs
still use the existing native ONNX Runtime through `ort`. The separate small
[student](student/README.md) runs its network and vocoder with the Rust
standard library. No new C or C# components are required.

Python is limited to the build machine for export, synthetic training,
offline model comparisons, tests and measurement. The student teacher uses
the system Flite libraries at training time. The separate Lux control uses
the existing phoneme helper. The Piper control is a separate process. Neither
helper runs on the hybrid path. Existing interop stays in place. No player
build reads this directory.

## What is being compared

| Mode | Engine and schedule [code] | Purpose |
| --- | --- | --- |
| `sentence` | Existing V2 Pro, growing cache, each sentence in one piece | CPU reference |
| `chunks` | Existing `Faster::chunks` forced to 24, then 48 | The app's experimental early-audio control, forced here on CPU |
| `split` | Same sampler and whole sentence, four ONNX graphs | Check graph boundaries, output samples and token parity |
| `serial` | Split model with bounded window history, one stage at a time | Separate the effect of early rendering from overlap |
| `pipeline` | Same windows with simultaneous token and acoustic work | Deterministic candidate |
| `staged` | Predict the next acoustic features while generating the current waveform | Move overlap to the vocoder |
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
lines, including the production English phoneme front end. The pipe also
accepts incremental clean text. No phrase or PCM replay cache is used.
The [contention experiment](contention/README.md) measures speech alongside
a periodic Rust task on the same cores.
The [Qwen and CosyVoice controls](CONTROLS.md) use the same texts and public
reference through their own build-side environments.

## Hybrid design

1. On the build machine `prepare.py` finds subgraphs whose inputs depend only
   on the speaker, or only on the sentence. It extracts them and separates
   the acoustic model from the waveform generator. Four float probes must
   match the original graph before the output directory is published.
2. Compute the speaker projections once, then free the speaker session.
   Compute phoneme attention keys and values once per sentence. Move the
   growing transformer K/V outputs directly into the next call. Keep the
   release sampler, seed progression, stop conditions and CPU provider.
3. In `pipeline` and `adaptive`, send tokens through a 24-token channel.
   Reserve half the requested model threads for the semantic stage, rounding
   down. The rest handle acoustic and waveform work. In `staged`, the producer
   runs the semantic and acoustic models in sequence. It can start the next
   sentence while the consumer finishes the previous waveform. One latent
   block can wait while the next is computed. Each normally covers at most
   64 tokens, with up to four more at end of sentence. This bounds memory
   while allowing several seconds of predicted speech to be in flight.
   Drop the receiver before joining the producer on error or cancellation.
4. Begin with the requested token count, four extra tokens to fill the
   vocoder's right context and four more for acoustic lookahead. For
   `--first 12` this means predicting 20 tokens before the first call,
   or fewer if the sentence ends. Keep twelve past tokens for acoustic
   attention. Draw noise in absolute frame order so that an overlap sees
   the same noise twice. Preserve eleven immutable latent frames on **each**
   side of the waveform boundary. Blend three as-yet uncommitted predictions
   beyond that right margin. Resample
   continuously to 24 kHz, counting each output sample once. This changes
   the waveform compared with a whole sentence. The optional
   [CPU waveform graph](wave/README.md) lifts 1-D convolution to a single
   row and crops discarded context as soon as the remaining layers permit.
5. A blocked consumer cannot make the model run arbitrarily far ahead.
   Superseding a line discards queued PCM and wakes blocked sends. Decoder
   state, RNG and token cache belong to the current sentence. A cancelled
   line never supplies the next line's conditioning. The two-frame PCM queue
   holds at most one second. Native calls remain non-interruptible, so retain
   the process watchdog.

The fixed schedule grows a window by half, rounding up, to a 64-token
ceiling. The adaptive schedule projects the next cost from decoder time on
the first block and actual inter-block time thereafter. Carry at least 80%
of the previous estimate, add a 25% margin, and reserve 100 ms of playout
lead. Grow if that fits, otherwise hold or repeatedly halve, down to eight
tokens. If even eight will miss the deadline, the worker still tries eight.
The fixed and adaptive paths both see the same semantic sequence. Changing
window boundaries can change a waveform even with identical tokens.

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
cargo test --locked --release -p speech-hybrid -- --ignored --test-threads=1 --nocapture
python -m pytest -q test_measure.py test_ctc_score.py test_alternatives.py test_layout_pairs.py test_intent.py wave/ contention/test_contention.py
python wave/build.py "$S/trimmed" --trim
python wave/context.py --trim "$S/trimmed"
export SPEECH_GRAPHS="$S/trimmed"
cargo test --locked --release -p speech-hybrid -- real_window_vocoding --ignored --nocapture
```

Set `BIN` to `target/release/speech-hybrid`, or the corresponding file under
`CARGO_TARGET_DIR`. Choose CPU IDs available to the process. Keep clocks,
thread counts, inputs and other CPU work fixed for the comparison. An initial
smoke run can use `--blocks 1 --rounds 1`. For measurements use alternating
full runs in one sitting.
For the short opening used below, `--first 8` means 16 initial codes
including the two four-code margins. For the longer opening repeat with
`--first 12` in fresh output folders. The three reference modes `sentence`,
`chunks` and `split` have their own fixed schedules.

```sh
taskset -c 0,2,4 python measure.py "$S/warm" --bin "$BIN" --threads 3 \
  --quant int8 --first 8 --modes sentence chunks split serial pipeline staged adaptive --blocks 2 --rounds 20
taskset -c 0,2,4 python measure.py "$S/cold" --bin "$BIN" --threads 3 \
  --quant int8 --first 8 --modes sentence chunks pipeline staged adaptive --cold --blocks 20
```

The harness checks the public prompt tokens, transcript and split model's
source fingerprint. It records graph, voice and binary hashes and checks
again after all blocks. These checks alone cannot establish checkpoint
provenance or authenticate the speaker embedding. Start with the pinned
[source files](../../tools/fetch_sovits_weights.py), keep the export log,
and run the parity gate with the original split before enabling the optional
waveform rewrite. That rewrite can change floating-point rounding.

The Rust test `real_window_vocoding` reassembles the actual latent frames
the streaming worker commits, after the joins. It compares the raw 32 kHz
waveform from four windows with a single call on that same sequence. It
also checks both stay within unit peak, so scaling would leave them alone.
This isolates vocoder context. A full sentence supplies more future
information to the acoustic model and can still produce a different take.

Each warm process discards a complete six-line pass, then cycles through the
same six different lengths. A cold process speaks only the designated line.
The OS file cache is left alone. The throwaway directory contains WAVs, JSON
reports, an aggregate and a per-take CSV. Do not commit those files.

The default `parity` suite uses the repository's six lines. The separate
`--suite challenge` option uses [twelve additional lines](challenge.txt)
with very short commands, digits, interruptions, repeated words and longer
phrases. Keep them outside training and tuning. The binary reports its text
fingerprint. Use the same suite in `score.py` and `blind.py`.

`--suite prosody` adds [six punctuation pairs](prosody.txt). Keep the seed
and words fixed within a pair. Subtract the statement from the marked
reading to check duration, level, pitch range and final pitch movement.
The last measure compares median pitch in the last and middle fifths of
voiced windows. The scorer leaves it missing below 15 voiced windows.
These are autocorrelation estimates susceptible to octave errors. Pitch
changes alone cannot tell whether a question or an exclamation sounds right.
The [blinded punctuation test](INTENT.md) pairs statements with marked
readings of the same words. It keeps listener decisions separate from
pitch tracking, recognition and the six-line preference test.

## Local pipe experiment

From this directory run the following on the Linux build host.

```sh
for mode in pipeline staged
do
  taskset -c 0,2,4 python pipe_bench.py "$BIN" --threads 3 --first 8 --rounds 20 --mode "$mode"
done
taskset -c 0,2,4 python pipe_bench.py "$BIN" --threads 3 --first 8 --rounds 20 --mode staged --feed-ms 1000
```

The first command alternates explicit cancellation with direct replacement.
Both interrupt the last benchmark line after the first PCM frame. The
replacement must match the warm reference byte for byte. An acknowledgement
ends the old request on the wire. The time to replacement audio includes
any remaining native call. Use `--mode staged` to check that schedule.

The second command tests a two-sentence line through the same parser in both
arms. Its simulated source releases a prefix through the start of the next
word, then waits one second before the suffix. The buffered arm holds all
text until then. The incremental arm submits the prefix immediately. Count a
start before the suffix only when the first PCM precedes the sender's clock
reading **before** writing the suffix. The consumer stays active throughout.
This is relevant when the text genuinely arrives in pieces. A complete
chat line should be submitted immediately.

`speech-hybrid pipeline int8 3 pipe 1234 12` keeps the engine loaded. The
protocol is private to this research executable on Unix. Each frame starts
with a little-endian nonzero `u64` request ID and a little-endian `u32` field.
Use a new, increasing ID to supersede the active request.

| Direction | Field [code] | Payload |
| --- | --- | --- |
| Request | 1 to 8,192 | Complete UTF-8 text of this many bytes |
| Request | `0x80000000` plus N | N bytes of incremental clean text, same ID across fragments |
| Request | `0x80000000` | Finish that text stream |
| Request | 0 | Cancel the matching request |
| Reply | 2 to 24,000, even | This many bytes of 24 kHz mono signed PCM16, little-endian |
| Reply | 0 | Successful end |
| Reply | `0xffffffff` | Cancelled or superseded |
| Reply | `0xfffffffe` | Failed or stalled |

Incremental requests have a cumulative byte cap of 8,192. Resolve raw
markup and whole-line word lists before input. `Phrases` waits for stable
English phrase boundaries, then the real phoneme front end and neural
pipeline run on each phrase. Phrase boundaries and pronunciation can change.
The sampler progresses by sentence across packets. Separate committed
phrases run sequentially. Limits are 12 fragments per request, 512 characters
and 512 phonemes per fragment, and 1,536 total phonemes.

Use a trusted local parent which writes whole frames, drains stdout
concurrently, discards late PCM by ID and enforces its own deadline. A
header left half-written can block stdin. Closing stdin after complete
input drains the last line. A truncated stream aborts it. Malformed framing
is fatal. A consumer that stops reading can fill the output pipe and stall
admission of later requests. The worker bounds PCM backpressure at 10 s.
The child exits on a write blocked for 30 s. The bench discards a failed
child. No global names, shared memory or network sockets are used by this
transport.

Inside the process a short owned PCM vector can move through the queue
without a payload copy. Sample conversion and writing a framed pipe still
copy data. Keep the [project's shared memory gate](../../docs/skills/kafka-shm-ring/SKILL.md)
in force until the game-side link has been measured on the target system.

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
- **Callback replay** [estimate] starts a 10 ms receiver either immediately
  or 80 ms after the first packet. It uses a packet only if it has arrived
  by that tick. A short callback fills the remainder with silence and
  resumes on the next tick without losing samples. The two `onset_*`
  fields time the sample where energy first crosses the threshold in
  the first active window. A gap within that window counts if it precedes
  the crossing.
  `dry_*` counts inserted silence in milliseconds before the final sample.
  `underruns_*` counts affected takes. These simulations use observed
  packet arrivals with a perfect clock and no device or driver latency.
  They allow a full line to queue at the receiver.
- **End to end** ends when the consumer receives completion. Cold first and
  completion times add engine load. The Rust measurements exclude process
  creation. Piper starts its isolated child in load time. **RTF** divides
  request time without load by generated seconds, including the release
  sentence pauses. Lower is faster. Report p50 and p95 by nearest rank.
- **CPU seconds per audio second** use Linux user and kernel ticks. **Peak
  RSS** uses the worker process high-water mark. The app control keeps a
  copy of the complete synthesis and each fragment. The split worker does
  not. Lux helper memory and CPU are outside these process counters.
- **Decoder time** sums the acoustic and waveform calls. In `staged` these
  can overlap. `wave_ms` isolates the waveform call and peak scaling. The
  release control reports its existing combined decoder time.
- **First block** in the split worker has three sequential intervals.
  `initial_fill_ms` starts after phonemization and ends once the first
  semantic codes and text conditioning are available. It includes prefill.
  `initial_acoustic_ms` times latent prediction and joining. `initial_wave_ms`
  times the first waveform call and peak scaling. The remaining time to
  first PCM includes admission, text processing, handoffs and resampling.
- Sample counts and token hashes must agree for matched V2 Pro runs. The
  existing forced chunk control uses local rounding and waveform overlap,
  so lengths can differ. It must still match tokens. The new streaming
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

For the separate decoder comparison, use `blind.py DEST --replay` with
three `--pair PRO TURBO` arguments or three `--pair PRO DEV` arguments
from [the replay tool](v5/README.md). For each seed it checks the common
semantic input digest, settings, original sample rates and saved WAV hashes.
It downsamples both to 24 kHz before matching levels. The same seed cannot
stand in for three independent takes.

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

Use the [independent greedy CTC check](CTC.md) on exactly the same WAVs.
Both scorers verify the recorded file digest and complete line order for
the current Rust measurements, the V5 replays and the student exports.
For earlier folders with no manifest they can score the six parity lines
without authenticating the inputs. Report results from each recognizer
separately. A ranking that changes with the recognizer calls for listening,
especially on names, numbers and repeated words.

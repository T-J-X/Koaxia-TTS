# Comparing other engines on the same public lines

These measurements are separate from the shipping kit. The Python controls run
on the build machine. None starts a service. Never load private recordings,
trained speakers or external reference text here. Use a fresh scratch directory
outside every checkout for each run. **Not heard.**

## Inputs

The six [English lines](../../app/sovits/tests/data/lines.txt) range from a
short question to multi-sentence text. Use the repository's public 4.75 s
reference and its transcript where applicable. Each engine keeps its own
tokenizer, inference settings and choice of durations. A common reference
cannot guarantee a common voice. Piper uses its existing fixed voice.

The [asset manifest](alternatives.tsv) holds a model tag, relative path and
SHA-256 per line. Obtain only the listed files at the linked revisions. The
model cards list Apache-2.0. Check the provenance, sizes, available space and
upstream digests before transfer. No checkpoints or audio are distributed here.

| Tag | Snapshot | Files | Total bytes |
|---|---|---:|---:|
| `qwen` | [Qwen3-TTS 12 Hz 0.6B Base](https://huggingface.co/Qwen/Qwen3-TTS-12Hz-0.6B-Base/blob/5d83992436eae1d760afd27aff78a71d676296fc/README.md) | 11 | 2,516,100,892 |
| `cosy` | [CosyVoice2 0.5B](https://huggingface.co/FunAudioLLM/CosyVoice2-0.5B/blob/eec1ae6c79877dbd9379285cf8789c9e0879293d/README.md) | 14 | 4,073,955,371 |

`alternatives.py` verifies the pinned local files before model construction and
again before setting `complete`. It also checks both public reference files.
Use clean, trusted directories with regular files. CosyVoice's YAML invokes
constructors, so do not substitute a different configuration or source tree.

## Reproduction on Linux

Start in `research/low-latency`. Use separate environments for the two
Python comparisons. Set `S` to the external working directory, `QWEN` and
`COSY` to the two snapshot directories, and `COSY_SRC` to the pinned source.
Set `NUMBA_CACHE_DIR` and `MPLCONFIGDIR` to writable locations in scratch.
Choose three CPU IDs available to this process, preferably with independent
L1/L2 caches. Keep the same affinity across comparisons. Run one at a time.

The test host had Python 3.12, CPU torch 2.16.0, torchaudio 2.11.1+cpu,
NumPy 2.5.5, SciPy 1.18.1, soundfile 0.14.0, librosa 1.0.1, safetensors
0.8.0 and ONNX Runtime 1.32.0. These describe the host. The available audio
and torch packages were from different releases. The reference reader avoids the optional audio codec
extension. Verify the actual imports before timing in another environment.

### Qwen3-TTS

Use `qwen-tts==0.1.1`, `transformers==4.57.3`, `tokenizers==0.22.2`,
`accelerate==1.12.0`, `huggingface-hub==0.36.2` and `sox==1.5.0`.
The existing [Qwen backend](../../server/kafkatts/backends.py) runs the local
Base checkpoint with bfloat16, SDPA, the public reference and its transcript.
It calls `load` directly. A full unmeasured pass replaces the server's two
warm-up calls. The first arm lets the [pacer](../../server/kafkatts/pacing.py)
release at the earliest three frames. The `--paced` arm uses its automatic
hold. Both use four-frame chunks after startup. A generation cap fails a run.

```sh
export HF_HUB_OFFLINE=1 NUMBA_CACHE_DIR="$S/numba" MPLCONFIGDIR="$S/mpl"
taskset -c 0,2,4 timeout 3600 python -u alternatives.py qwen "$QWEN" "$S/qwen-run" --threads 3 --rounds 1
taskset -c 0,2,4 timeout 3600 python -u alternatives.py qwen "$QWEN" "$S/qwen-paced" --threads 3 --rounds 1 --paced
```

### CosyVoice2

Use [the pinned CosyVoice code](https://github.com/QwenAudio/CosyVoice/tree/06becc8476ae40d1cb9afe8143e7311e650a301c)
and [its Matcha submodule](https://github.com/shivammehta25/Matcha-TTS/tree/dd9105b34bf2be2230f4aa1e4769fb586a3c824e).
The comparison used `transformers==4.51.3`, `tokenizers==0.21.4`,
`huggingface-hub==0.36.2`, the Whisper release `20250625`, `diffusers==0.32.2`,
`HyperPyYAML==1.2.3`, `lightning==2.5.5`, `hydra-core==1.3.2`,
`conformer==0.3.2`, `inflect==7.3.1` and `tiktoken==0.14.0`.

The harness uses only the inference sections of the verified YAML and loads
the FP32 language, flow and waveform checkpoints with the upstream strict
weights-only loader. The reference is decoded with soundfile and resampled
with torchaudio. The prompt is cached before the clock for the first line.
Input text goes directly to the model tokenizer. Each request resets the
initial hop to 25 tokens. The first streaming call also waits for prompt
alignment and flow lookahead, unless generation ends first. Later hops grow.
The upstream flow initializes its own noise. Each request resets the sampling
seed to 1234. Concurrent token generation and decoding can still affect both
timing and sampling order.

The build harness counts tokens before silence suppression. An empty sequence
or a sequence reaching the model's limit fails the run. A producer exception
can otherwise leave the upstream consumer waiting forever. This dedicated
process exits on an uncaught thread exception and never signs off a partial
report. Keep the outer timeout as well.

```sh
export HF_HUB_OFFLINE=1 NUMBA_CACHE_DIR="$S/numba" MPLCONFIGDIR="$S/mpl"
export PYTHONPATH="$COSY_SRC:$COSY_SRC/third_party/Matcha-TTS"
taskset -c 0,2,4 timeout --kill-after=15s 5400 python -u alternatives.py cosy "$COSY" "$S/cosy-run" --threads 3 --rounds 1
```

## Timing and recognition

Model load starts after common numerical imports and file verification.
It includes each model's additional imports and public reference conditioning.
Only the first line of round zero is a fresh-worker observation. Files named
`cold-line*.wav` are the whole discarded pass. Warm results use subsequent
rounds. The request clock includes text processing, model execution and the
conversion to mono PCM16 at 24 kHz. It ends when the model returns, before
saving audio. Callback arrival times exclude any client or device transport.
The worker's CPU seconds include its native threads. Peak RSS covers the
process including imports, model load and the warm-up.

Use the same [onset and gap definitions](README.md#read-the-timings) as for
the Rust hybrid. Inspect individual files and `report.json`, including
`complete`, `versions`, `affinity`, `takes` and `summary`. One warm pass
across six texts is only a screen. The nearest-rank p95 is the maximum.
Do not infer a tail distribution or a game deadline guarantee.

Use the recognition environment separately. Score the same first warm WAVs
with each recognizer. CAM++ also conditions CosyVoice2, so its similarity
scores for that engine are not independent. Do not rely on them to rate
voice likeness.

```sh
python score.py "$ASR" --speaker "$COSY/campplus.onnx" --threads 3 "$S"/{qwen-run,qwen-paced,cosy-run}
python ctc_score.py "$CTC" --threads 1 "$S"/{qwen-run,qwen-paced,cosy-run}
```

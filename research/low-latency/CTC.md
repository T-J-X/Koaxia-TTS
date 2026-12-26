# Greedy CTC cross-check

This is an offline build-side measurement of public takes. Keep the original
recognizer results separate. A second recognizer can expose a ranking that
depends on the first decoder. Neither establishes intelligibility to a person,
expression or voice identity. The takes remain **not heard**.

## Frozen inputs

[The model card](https://huggingface.co/facebook/wav2vec2-base-960h/blob/22aad52d435eb6dbaf354bdad9b0da84ce7d6156/README.md)
identifies the English Wav2Vec2 base checkpoint fine-tuned on 960 hours of
LibriSpeech. The repository lists Apache-2.0. The
[revision metadata](https://huggingface.co/api/models/facebook/wav2vec2-base-960h/revision/22aad52d435eb6dbaf354bdad9b0da84ce7d6156?blobs=true)
binds the public checkpoint to its LFS SHA-256 and the three small JSON files
to their Git blob identifiers. The local SHA-256 values of the JSON files
were computed after their Git identities were checked. All four digests are
in [ctc.sha256](ctc.sha256) and checked again by the scorer before loading.

| File | Bytes | Upstream Git blob ID |
|---|---:|---|
| config.json | 1,596 | 8ca9cc7496e145e37d09cec17d0c3bf9b8523c8e |
| preprocessor_config.json | 159 | 3f24dc078fcba55ee1d417a413847ead40c093a3 |
| vocab.json | 291 | 88181b954aa14df68be9b444b3c36585f3078c0a |
| model.safetensors | 377,607,901 | 942562678fb28df86c055027c18216fa2a7cb5dd |

The last Git ID belongs to the LFS pointer. The scorer verifies the actual
377,607,901-byte safetensors file using its published SHA-256. Total inputs
are 377,609,947 bytes. Keep every input outside all checkouts. The build
never packages this recognizer, audio, weights or transcripts.

## Reproduce

Use Python 3.12, torch 2.16.0+cpu, transformers 5.27.1, safetensors 0.8.0,
NumPy 2.5.5, SciPy 1.18.1 and soundfile 0.14.0. From this directory, set
`CTC` to a fresh absolute scratch folder with sufficient available space.
These download commands are only for materializing the pinned public files.
They use no account or token.

```sh
set -eu
umask 077
RESEARCH="$PWD"
mkdir -m 700 "${CTC:?choose scratch outside every checkout}"
(
  cd "$CTC"
  rev=22aad52d435eb6dbaf354bdad9b0da84ce7d6156
  base="https://huggingface.co/facebook/wav2vec2-base-960h/resolve/$rev"
  for name in config.json preprocessor_config.json vocab.json model.safetensors
  do
    curl -q -fsSL --proto '=https' --proto-redir '=https' --max-filesize 377607901 "$base/$name" -o "$name"
  done
  sha256sum -c "$RESEARCH/ctc.sha256"
)
```

For scoring, place the script next to `score.py` or set `PYTHONPATH` to the
directory containing that module. Use the same public WAVs in the same order
as the primary recognizer. Each invocation loads one model. Each line is
transcribed separately. A JSON object per folder goes to stdout. The default
omits paths, references and hypotheses. Optional `--transcript` is for local
inspection only. Keep the output outside all checkouts.

```sh
export HF_HUB_OFFLINE=1 OPENBLAS_NUM_THREADS=1 MKL_NUM_THREADS=1 OMP_NUM_THREADS=1
python -B -m pytest -q test_ctc_score.py
python -B ctc_score.py "$CTC" "$A" "$B" --suite parity --threads 1
python -B ctc_score.py "$CTC" "$C" "$D" --suite challenge --threads 1
python -B ctc_score.py "$CTC" "$E" "$F" --suite prosody --threads 1
python -B ctc_score.py "$CTC" "$STUDENT" --start 1
python -B ctc_score.py "$CTC" "$TEACHER" --start 1 --pattern 'teacher{}.wav'
```

The scorer uses the shared `checked_paths` before inference. Prefer folders
with a renderer manifest. Legacy parity folders without a manifest cannot
bind the WAVs to the text. The optional `--speaker` takes the same pinned
CAM++ graph as `score.py` and adds a separate reference cosine. Omit it
for the CTC comparison alone. Keep recognition separate from timing runs.

## Method

The model uses a single unpadded 16 kHz mono float32 utterance, polyphase
resampling, and the checkpoint's input normalization. We load only an
explicit Wav2Vec2 architecture and a local safetensors state dictionary on
CPU. The checkpoint omits the training-only masking embedding. Setting both
mask probabilities to zero avoids creating it. Every other tensor must
match strictly. The model runs in evaluation mode with gradients disabled.
There is no remote code, pickle, lexicon, external language model, VAD,
prompt, beam search or text correction.

Take the largest logit at each frame. Collapse adjacent identical symbols
before dropping the blank at index zero. Turn the vocabulary's vertical bar
into a word boundary. Apply the same English normalizer as `score.py` to the
hypothesis and reference. Sum the per-line Levenshtein counts before dividing
by total reference words or total non-space reference characters. Count each
seed as a separate take and report the number of distinct prompts alongside
the repeats. Do not combine the two recognizers' error totals.

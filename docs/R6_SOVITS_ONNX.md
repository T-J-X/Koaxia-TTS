# R6: GPT-SoVITS v2 Pro in Rust, through ONNX and `ort`

The owner asked for it on 2026-12-15: "if I can get this in rust and not python the size and speed will be insane"
(`docs/PHASE2_DECISIONS.md`). Stage 1 measures it on the public base weights; stage 2 puts it in the app, and waits for
the owner's go. Until then nothing in the app, the server or the kit uses it. The settings are the recipe's
(`docs/SOVITS_V2PRO.md`).

## The short answer

It works, and it says exactly what GPT-SoVITS says: for the same clip and lines, the same phonemes, the same tokens and
the same audio. It speaks in Kafka's voice with no Python, no GPL code and nothing to download.

| | Rust | GPT-SoVITS's own Python |
| :-- | :-- | :-- |
| Same output | Yes: six lines, all 1,353 tokens the same, audio within 6e-4 | |
| Size | 0.27 MB in the exe, 282 MB of model (int8 GPT; 510 MB in full precision), ONNX Runtime 23 MB (CPU) or 40 MB (any DirectX 12 GPU) | PyTorch for CUDA alone is a 2.9 GB download |
| Peak memory on a CPU | 0.9 GB (int8), 1.1 GB | 3.0 GB |
| Ready to speak in | about 1 s | about 8 s |
| Speed on the same CPU | int8 GPT: 1.5 times faster a token, 1.3 times a line. Full precision: no faster | |
| First audio on a CPU | 0.3 to 1.5 s for ordinary sentences with the int8 GPT, 2.1 to 2.5 s for the longest tried (two Linux CI runners, 4 vCPUs) | |
| On a GPU | **Not measured**: none here or in CI | Its readme claims a real-time factor of 0.028 on an RTX 4060 Ti (v2 Pro Plus) |

So the gain is size, memory and start-up, and a voice of this quality on a PC with no NVIDIA card. On an RTX card the
Python version is already close to instant, so there is little speed left to win there; stage 2 starts by measuring it.

## What is in the tree

| Piece | Where | What it does |
| :-- | :-- | :-- |
| Networks | `tools/sovits_arch.py` | The GPT, the SoVITS decoder and the reference encoders in plain PyTorch, written for this repository. They load a checkpoint only if every tensor fits: none missing, none left over |
| Export | `tools/export_sovits_onnx.py` | The weights to ONNX, the clips to `voice.json`, the English data files; `--int8`, `--verify`, `--fixtures`, `--reference`. It reads GPT-SoVITS's data files and runs none of its code |
| Engine | `app/sovits` (crate `kafka_sovits`) | Text to phonemes, the GPT's loop, the decoder; ONNX Runtime is loaded by R4's loader (`app/lux`), not a second one |
| CLI | `sovits-say` | Lines to WAV files, with first audio, real-time factor, each stage's time, loudness and pauses |
| Checks | `tools/tests/test_export_sovits_onnx.py`, `app/sovits/tests/parity.rs`, `app/sovits/tests/packages.rs`, `.github/workflows/sovits.yml` | Export against PyTorch, Rust against PyTorch, the front end against the Python packages it replaces; the numbers on Linux and Windows |
| Measuring | `tools/fetch_sovits_weights.py`, `tools/sovits_table.py`, `tools/sovits_text_cases.py`, `tools/sovits_reference.py` | The public weights, pinned; reports as tables; what the packages give; GPT-SoVITS's own run, stage by stage (the only one that runs its code) |

## How a line is made

1. **Text.** `cut4` splits the line at full stops. Each piece is normalised (numbers, money, times) and looked up in
   GPT-SoVITS's English dictionary; unknown words are split into known ones or read by a small network. The model gets
   ARPAbet phonemes. There is no espeak-ng, and no BERT (GPT-SoVITS feeds zeros for English).
2. **GPT** (`t2s.onnx`). It reads the clip's and the line's phonemes and the clip's 133 semantic tokens, then writes the
   line's tokens one by one, 25 for each second of speech, keeping what it worked out before (the cache) on the device.
3. **Decoder** (`vits.onnx`). The tokens, the phonemes and the voice embedding become 32 kHz audio in one go, so a
   sentence plays once all of it is made.

What the reference clips come to is worked out once, by the export, and kept in `voice.json` (22 KB): the first clip's
tokens and transcript, and the voice embedding averaged over all the clips. So the HuBERT and speaker models (another
660 MB) are never needed to speak. `--voice-graphs` exports them too, for an app that takes a new clip by itself.

## Does it say the same as GPT-SoVITS

`tools/sovits_reference.py` ran GPT-SoVITS's own code once (its checkout of 2026-11-12, the public weights, the kit's
clip, the six lines of `app/sovits/tests/data/lines.txt`, greedy, so that nothing is left to chance). Against that run:

| Largest absolute error | This repository's networks | The Rust engine |
| :-- | :-- | :-- |
| The clip at 16 kHz, its spectrogram, its filterbank | 0, 0, 0 | 6e-7, 3e-5, 1.3e-3 |
| HuBERT's features, speaker features | 5e-6, 3e-6 | |
| Voice embedding | 1.4e-5 | 2.7e-4 |
| The clip's tokens that differ, of 133 | 0 | 0 |
| Phonemes that differ, six lines and the transcript | | 0 |
| The lines' tokens that differ, of 1,353 | 0 | 0 |
| Audio | 6e-5 | 6e-4 |

As WAV files the Rust takes are 0.17 to 0.35 dB of mel-cepstral distortion from the originals, with a log-mel
correlation of 0.99998 (`tools/compare_wavs.py`): the same take. In normal use the tokens are drawn at random, as
GPT-SoVITS draws them, from another generator, so a line is a valid take and not the same one.

Every export can check itself: `--verify` holds each graph to PyTorch, and one over its limit ends the export with no
`sovits-onnx.json`, so the engine will not load the folder. The int8 GPT would pick another token 8 to 11 % of the time
after the same words, so its takes differ. CI runs the same checks without GPT-SoVITS's code.

The front end against what the Python packages gave (`app/sovits/tests/packages.rs`): all 815 number words (inflect),
all 38 lines of odd punctuation (nltk's TweetTokenizer), and all 242 names and chat words, split (wordsegment) and
read (g2p_en). For words with two readings GPT-SoVITS asks nltk's tagger, which is not here; a rule reads the words
around them. On 151 lines a player might write, the rule reads 3 wrong and the tagger 20 ("Please read the rules",
"Close the door", "I used my trinket"). The rule was tuned on those lines, so expect more misses on others.

## Does it sound right

The six lines of `app/sovits/tests/data/lines.txt`, base weights, the kit's 4.75 s clip, the recipe's settings:

| | Full precision | int8 GPT |
| :-- | :-- | :-- |
| Words a speech recogniser (Whisper base.en) hears differently | 7 of 87 | 6 of 87 |
| Likeness to Kafka's clip (speaker model, 1 = the same) | 0.87 | 0.84 |

Nearly all of the differing words are spellings ("LGD" for "L G D"), and "thicker" for "Ficker". On the same scale the
rest of Kafka's own recording scores 0.90, the kit's Qwen3-TTS samples 0.83, and other people 0.34. The speaker model is
the one v2 Pro is conditioned on, which favours it. None of this replaces a listen: the takes are in the workflow's
`sovits-samples-linux` and `sovits-samples-windows` artifacts.

The owner's listening line ("Imagine getting accepted like L G D, ..."), beside their own take from trained weights:

| | Length | Loudness (RMS) | Peak | Pauses of 0.2 s or more |
| :-- | :-- | :-- | :-- | :-- |
| The owner's take | 14.3 s | -19.5 dBFS | -3.3 dBFS | one, at 3.2 s |
| Rust, base weights | 14.7 s | -19.3 dBFS | -0.9 dBFS | two, at 2.7 s and 7.8 s |
| Rust, base weights, int8 GPT | 16.1 s | -19.2 dBFS | -1.6 dBFS | three |

## Speed and memory

The CI runners (`sovits` workflow), the six lines after a warm-up, the recipe's settings. Each cell: first audio, whole
line, real-time factor (time spent over the audio's length, pauses included):

| Line (sentences) | Linux, full precision | Linux, int8 GPT | Windows |
| :-- | :-- | :-- | :-- |
| Hello there, Trailblazer. Shall we take a little walk? (2) | 0.59 s, 1.12 s, 0.30 | 0.45 s, 0.85 s, 0.19 | |
| Keep your voice down. The guards at the gate are watching us. (2) | 0.54 s, 1.48 s, 0.31 | 0.34 s, 0.84 s, 0.19 | |
| I found three hundred and twelve silver coins in the chest! (1) | 1.56 s, 1.56 s, 0.31 | 0.86 s, 0.86 s, 0.20 | |
| Meet me at the inn in Stormwind after the raid, and bring the potions. (1) | 1.75 s, 1.75 s, 0.32 | 1.08 s, 1.08 s, 0.21 | |
| Really? You think that will work? (1) | 0.99 s, 0.99 s, 0.33 | 0.73 s, 0.73 s, 0.20 | |
| The owner's listening line (2) | 2.69 s, 4.78 s, 0.33 | 2.06 s, 3.36 s, 0.22 | |
| **All lines, real-time factor** | **0.32** | **0.21** | |
| GPT, ms a token | 8.7 | 4.1 | |
| Load | 0.6 s | 0.4 s | |
| Peak memory | 1064 MB | 905 MB | |

Linux: AMD EPYC 9V45, 4 vCPUs. An earlier run of the same workflow landed on a Xeon 6975P-C, 4 vCPUs: 0.50 and 0.30.
Windows: still running when this was written; the numbers are in the workflow's summary.

This session's container (4 vCPUs of a Xeon at 2.1 GHz, shared, so runs vary by about 40 %): 0.41 to 0.45 at full
precision, 0.28 to 0.41 with the int8 GPT, and 0.46 with the int8 GPT held to two threads. On the older Xeon it had the
day before (2.8 GHz, 4 vCPUs): 0.85 and 0.55.

GPT-SoVITS's own Python on the container, five of the lines, greedy, against Rust saying the same lines within the same
ten minutes (a slow spell: the decoder, the same work in both, took 0.24 to 0.25 of the audio's length in each):

| | GPT, ms a token | Real-time factor | Peak memory | To load, and to read the clip |
| :-- | :-- | :-- | :-- | :-- |
| GPT-SoVITS (PyTorch, 4 threads) | 18.9 | 0.72 | 3019 MB | 5.4 s and 2.3 s |
| Rust, full precision | 21.9 | 0.78 | 1129 MB | 1.3 s, no clip to read |
| Rust, int8 GPT | 12.7 | 0.55 | 866 MB | 1.0 s, no clip to read |

- The recipe wants the first sentence in under 4.8 s, or Piper says the line. On the runners every line made it. On the
  older Xeon the listening line did not (4.9 s with the int8 GPT, 7.4 s without), and here with two threads it took
  4.5 s: a weak CPU, or one busy with the game, is too slow for the longest sentences.
- The GPT's cost is mostly memory traffic (every token reads all of its weights), so leaving Python alone does not make
  it faster, and the int8 GPT, a quarter of the size, takes little more than half the time. The decoder stays at full
  precision.
- There is room left: in the int8 GPT only about 28 % of a step was the matrix products; the rest was joining caches
  and small operations. A graph with fixed caches is the next thing to try if the CPU matters.
- Encoding a new clip in Rust (only with `--voice-graphs`) took 2.8 s and 1.0 GB at its peak.

Exe size: `true_kafka_tts.exe` for Windows (MinGW, the app's release profile) is 12,722,176 bytes, and 12,995,072 with
the engine's whole speaking path linked in. LuxTTS's adds 1.04 MB (its Fourier transform), both 1.24 MB.

## Not measured

- **On a GPU**: speed, memory, and whether DirectML runs the GPT without compiling it again for every token (its cache
  grows). The caches are bound on the device, so they should not cross main memory; that is untested.
- **The owner's trained weights**: the export takes them (below); only they have them. Its test loads a checkpoint
  saved the way GPT-SoVITS saves trained ones.
- **With the game running.** All of the CPU numbers had the machine to themselves.

## Licences

| Part | Licence |
| :-- | :-- |
| GPT-SoVITS's weights, symbol table, English dictionaries, and the rules this front end follows (RVC-Boss) | MIT |
| CMUdict, inside those dictionaries (Carnegie Mellon University) | BSD-2-Clause |
| g2p_en's homographs and network; wordsegment and its word counts | Apache-2.0 |
| chinese-hubert-base (TencentGameMate), only to encode clips | MIT |
| ERes2NetV2 (3D-Speaker), only to encode clips | Apache-2.0 |
| `ort`, `regex`, `rustfft`, `serde` | MIT or Apache-2.0 |
| ONNX Runtime | MIT |
| `DirectML.dll`, in ONNX Runtime's DirectML build | Microsoft's own terms, **not MIT**; the package carries no notice for it. Read them before a kit ships it |

The exe links nothing GPL. The export writes `LICENSES.txt` beside the model, which has to ship with it.

## Your own trained voice

On a PC with GPT-SoVITS, with a Python that has `torch`, `torchaudio`, `transformers`, `onnx`, `onnxruntime`,
`soundfile`, `resampy`, `g2p_en` and `wordsegment` (GPT-SoVITS's own has most of them; this was run on Linux, not yet with
that Python):

```
python -I tools\export_sovits_onnx.py --gpt-sovits <GPT-SoVITS> --out <a folder outside this repository> ^
    --gpt <GPT-SoVITS>\GPT_weights_v2Pro\<yours>.ckpt --sovits <GPT-SoVITS>\SoVITS_weights_v2Pro\<yours>.pth ^
    --ref-wav <main clip, 3 to 10 s> --ref-text <its exact words, a text file> --aux-wav <clip> --aux-wav <clip> ^
    --int8 --verify
```

The export runs for about two minutes. It is for v2 Pro weights; v2 Pro Plus differs only in sizes the checkpoint gives
and should work, but has not been tried; other versions are refused.

A trained voice is private, and this repository and its kits are public. So `--out` may not be inside a checkout,
`.gitignore` and `tools/hygiene.py` keep model files and `voice.json` out of commits, and `tools/make_kit.sh` and
`tools/kit.py verify` refuse a kit that has one.

## Stage 2, if the owner says go

What it has to supply, none of which changes the HTTP API:

1. **GPU numbers first**: `sovits-say --provider directml` (and `cuda`) on the owner's PC, with half-precision graphs.
   ONNX Runtime's CUDA build needs NVIDIA's CUDA and cuDNN libraries: from 1.27 on for CUDA 13, while the kit's PyTorch
   carries CUDA 12, so sharing those means 1.26 or older. DirectML needs only
   `onnxruntime.dll` and `DirectML.dll`.
2. 24 kHz, 16-bit audio in whole 80 ms frames (the engine gives 32 kHz floats).
3. ONNX Runtime in the kit, the update and both installers.
4. The device in use shown in the app: today a GPU that fails falls back to the CPU quietly.
5. A process of its own, so a GPU crash does not take the server and Piper with it; the new exe mode has to be known to
   `is_server_process` and the installers' process checks.
6. An engine id other than `sovits`, which the Python recipe uses; off by default.

**A shorter first step.** The Manager asked whether to begin with a small Python engine folder that starts `sovits-say`
and passes it one sentence at a time. Yes, that is the way to start. The worker already supplies the text rules, the
lexicon, the speech rate, the frames, the idle unload and the warm-up, and it works with both servers. What it needs in
Rust, a mode that stays open, reads sentences and ends when its parent does, is item 5 and is kept; only some 150
lines of Python are thrown away once the Rust server calls the engine itself.

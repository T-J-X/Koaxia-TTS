# R6: GPT-SoVITS v2 Pro in Rust, through ONNX and `ort`

The owner asked for it on 2026-12-15: "if I can get this in rust and not python the size and speed will be insane"
(`docs/PHASE2_DECISIONS.md`). Stage 1, this report, measured it on the public base weights. Stage 2 is Beta 0.1.0
(`docs/BETA_PLAN.md`). Until that puts it in the app, nothing in the app, the server or the kit uses it. The settings
are the recipe's (`docs/SOVITS_V2PRO.md`).

## The short answer

It works, on Windows too. At full precision, with nothing left to chance, it says exactly what GPT-SoVITS says: on the
six lines tried, the same phonemes, the same tokens and the same audio. (Some words with two readings it reads
differently on purpose.) A smaller version, whose GPT is stored in 8 bits (int8), makes other takes of the same lines and
is the faster one. Once the model has been exported, which needs Python and the weights, speaking needs no Python and no
GPL code.

| | Rust, int8 GPT | Rust, full precision | GPT-SoVITS's own Python |
| :-- | :-- | :-- | :-- |
| Same output | No: another token 8 % of the time, so other takes | Yes: six lines, 1,353 of 1,353 tokens, audio within 6e-4 | |
| Files | 282 MB, and ONNX Runtime: 23 MB (CPU) or 40 MB (any DirectX 12 GPU) | 510 MB, and the same | Its own install; PyTorch for CUDA alone is a 2.9 GB download |
| Added to the app's exe | 0.27 MB | 0.27 MB | |
| Peak memory on a CPU | 0.8 to 0.9 GB | 1.0 to 1.1 GB | 3.0 GB, reading the clip included |
| Ready to speak in | about 1 s | 1 to 2 s | about 8 s |
| Time for a second of speech, same CPU | 0.55 s | 0.78 s | 0.72 s |
| On a GPU | **Not measured** | **Not measured** | Fast, by its readme (long texts, v2 Pro Plus) |

- **What it gains is size, memory and start-up**, against running GPT-SoVITS's own install. The kit itself grows by some
  300 MB, because PyTorch stays in it for Qwen3-TTS.
- **It speaks faster than real time on every CPU tried**, so a PC with no NVIDIA card can have a voice of this quality.
  First audio for ordinary sentences, int8: 0.3 to 1.5 s on recent server CPUs, 1.0 to 2.8 s on the Windows runner, whose
  CPU is of the Ryzen 5000 generation.
- **Leaving Python does not make the model itself faster.** Full precision is 0 to 10 % slower than GPT-SoVITS's PyTorch;
  the int8 GPT is what brings the speed.
- **What it would win on an RTX card is open.** Nobody has measured it, so stage 2 starts there.

## What is in the tree

| Piece | Where | What it does |
| :-- | :-- | :-- |
| Networks | `tools/sovits_arch.py` | The GPT, the SoVITS decoder and the reference encoders in plain PyTorch, written for this repository. They load a checkpoint only if every tensor fits: none missing, none left over |
| Export | `tools/export_sovits_onnx.py` | The weights to ONNX, the clips to `voice.json`, the English data files; `--int8`, `--two-graphs`, `--fp16`, `--verify`, `--fixtures`, `--reference`. It reads GPT-SoVITS's data files and runs none of its code |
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
3. **Decoder.** A format 2 voice uses `vits.onnx`. Format 3 separates the speech frames
   (`vits_latent.onnx`) from their 32 kHz waveform (`vits_sound.onnx`). The app reads both formats.
   A new export needs the new app or its matching starter pack. Keep format 2 voices for Alpha 0.13.8.

What the reference clips come to is worked out once, by the export, and kept in `voice.json` (22 KB): the first clip's
tokens and transcript, and the voice embedding (the timbre). With extra clips the embedding is averaged over those
alone, as GPT-SoVITS's own window does (its `inp_refs`), and the file says so (`"timbre": "extra"`); `--timbre all`
averages the first clip in, as its `api_v2` does. So the HuBERT and speaker models (another
660 MB) are never needed to speak. `--voice-graphs` exports them too, for an app that takes a new clip by itself.

### The GPT for graphics cards: two graphs of fixed shapes

DirectML builds a graph again whenever a shape changes, or a value it reads in the processor's memory. `t2s.onnx` has a
cache that is longer at every token, so that is every token. `--two-graphs` writes the same GPT a second way, and the
engine takes it on a card when the folder has it (the processor keeps `t2s.onnx`, which is faster there):

- `t2s_start.onnx` reads the clip and the line once and fills caches of 1024 or 2048 places. On DirectML the
  phonemes are filled up to a multiple of 128, and at least to what an ordinary line comes to, so most lines find a
  start graph that is built already.
- `t2s_step.onnx` makes one token. Its shapes never change; where the token goes is a number that only ScatterElements
  reads, and which places count is a mask. The engine keeps two sets of caches on the device and swaps them.
- `--verify` says the six lines with both graphs and compares every token with PyTorch (888 tokens, none differs). It
  also reads the step graph itself and refuses one with a free shape, or with a changing value where a shape is made
  (Slice, Range, Expand, Reshape and the like).

The cache of 1024 places is made ready at load, and every line that fits takes it, a short one too: a cache of its own
would cost it a second copy of the model and, on DirectML, a start graph built again. A line whose clip, phonemes and
longest answer do not fit takes the longer cache by itself; only one that really fills 2048 places is refused, with "too
long to say in one go". Old exports work as before.

By default, decoder shapes still follow the line's length. DirectML can rebuild its program for each
new length. The optional padding trial below limits this cost. Only measurements on a card can show
whether the saved builds make up for the extra work.

**Half precision** (`--fp16`) writes those two and the decoder again at half the size, for cards. The caches are half
precision too, the logits stay full. Held to PyTorch at full precision on the public weights, on a processor: the GPT's
numbers are 0.1 % off (the limit is 1 %) and it would pick another token at 1.7 % of the steps (limit 10 %); the
decoder's error is 2 % of the audio's loudness (limit 5 %). `sovits-say --fp16` speaks with them.

### Speed work behind a switch

Without a trial the worker speaks a sentence at a time. A format 2 voice always follows that path. The
`SpeedTrial` registry value was proposed for these tests in December 2026. The comparison commands in
[SOVITS_COMPARE.md](SOVITS_COMPARE.md) work without changing the registry.

| Trial | CLI | What the listener gets with a format 3 voice |
| :-- | :-- | :-- |
| Off | No extra flag | All tokens and all samples of a sentence before the first handoff |
| Padding | `--pad-decoder` | All tokens, then each complete sound window as soon as it is ready |
| Chunks | `--early` | A prefix of the sentence while the GPT is still finishing later tokens |
| Both | `--pad-decoder --early` | The same prefix schedule with masked inputs and fixed generator windows |

The worker limits padding to DirectML and early playback to cards. A CPU run of the CLI can exercise
the two options explicitly for comparison. `--cache fixed` controls GPT memory separately. Read
`decoder_format`, `padded_decoder`, `early` and each line's `joins_s` to check what actually ran.
The phrase cache includes every graph used and the effective trials. The starter pack leaves the graphs
for encoding clips out of the speaking folder.

**Complete context.** The decoder masks the padding in the phoneme, content and frame inputs. The noise
covers the real frames. One latent session handles all input sizes. The generator keeps a 128-frame
window and reads 11 neighbouring frames on each side where available. At 50 frames per second the
first complete window releases 2.34 seconds, and later full windows advance by 2.12 seconds. This bounds the
generator input and avoids keeping another copy of the latent model for every length. Changes of length
can still cost a DirectML rebuild. Measure that trade on the card.

**Limited context.** The first 24 tokens have eight more tokens of lookahead. Later steps advance by 48.
Keep a single time grid, draw noise in frame order and blend the overlapping latent frames. The generator
reads those settled frames before handing off audio. No two independent waveform phases are crossfaded.
Short sentences can stay whole. The worker's rate conversion continues across pieces of a sentence.
The worker tells the decoder how fast WoW will play the sound. Before handing off the first piece,
the decoder tries to hold enough for 1.5 times the estimated cost of the next one at that playback
speed. At 2.5 times normal speed a second of sound lasts only 400 ms. This estimate cannot guarantee
smooth playback when the device slows down. Check continuous playback as well as the first sample.
This path can change the sound, so it stays opt-in until heard.

**Why compare both.** The [DirectML documentation](https://onnxruntime.ai/docs/execution-providers/DirectML-ExecutionProvider.html)
explains why predictable dimensions help and [I/O binding](https://onnxruntime.ai/docs/performance/tune-performance/iobinding.html)
explains the cost of device copies. The GPT already binds its caches. The decoder still moves latent
frames through host memory. Measure those copies before adding another device path.
[Research on lookahead](https://arxiv.org/abs/2009.02035) found that even small changes to representations
could affect how listeners judged a line. That study concerns text, so it cannot specify how many semantic
tokens this voice needs. [CosyVoice 2](https://arxiv.org/abs/2412.10117) trained a chunk-aware decoder.
A future model trained on prefixes should be compared against full-context v2 Pro on held-out lines,
including unfamiliar names, sustained vowels and short commands. Compare word errors, blind preference,
speaker features, p95 first sound and peak VRAM together before replacing the current model.

### Which device speaks

`kafka_sovits::pick` tries the devices in order, half precision before full on a card, int8 before full on the processor.
Each loads the model and says "Keep your voice down."; a card then says an ordinary line of another length, and that one
is timed, because DirectML builds its programs the first time and the decoder's for a new length. A card is refused when
it cannot load, gives values that are not numbers, does not end the line or gives silence, has not said a line in 20 s,
or needs more than a second of work for a second of speech. One that is lost or too slow is not tried again in full
precision. When a card needs more than 0.4 s for a second of speech, the processor says the line too, and the faster one
speaks. A slow processor can still serve as the last resort.

Every processor candidate has to finish the warm-up with real sound. When comparing speed with a card,
the timed processor line must also finish with real sound. A silent or cut line on int8 gives full
precision a turn. If neither succeeds, keep the working card and both refusal reasons. The card's time
limit does not apply to the processor. Every refusal keeps its reason (`sovits-say --pick`
prints them). A driver that never answers cannot be left from inside: whoever calls `pick` ends the process then.

If a DirectML padding trial fails on a model or shape, the picker records the error and tries the
ordinary decoder on the same card at the same precision. A timeout or a lost card still ends the
test of that device. Format 2 folders skip the trial.

For whoever drives the engine: `Error::NothingToSay`, `Error::Stopped` and `Error::CardLost` are told apart. A `Stop` ends a
line within one token, and the engine is ready for the next at once. After `CardLost` nothing loaded on the card works
again: drop the engine, then load once more. `warm_up` says a line nobody hears; `set_seed` needs no reload.

## Does it say the same as GPT-SoVITS

A greedy PyTorch fixture can keep repeating long after the player would have stopped the line.
In that case the Rust parity test first reproduces the complete token sequence, including the point
where it ends, and compares the audio from all of it. It also checks the player separately. The
player stops after six tokens per phoneme plus 75, drops the first token on overflow as upstream
does, and must produce the same capped result again after cancellation. An exact match here can
still be a poor take. Listen for repetition and check the cut flag on the lines you intend to use.

`tools/sovits_reference.py` ran GPT-SoVITS's own code once (its checkout of 2026-11-12, the public weights, the kit's
clip, the six lines of `app/sovits/tests/data/lines.txt`, greedy, speed 1, not split). Against that run, at full
precision:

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
`sovits-onnx.json`, so the engine will not load the folder. CI does that, and holds the Rust engine to this repository's
networks on Linux and Windows (one line, 95 tokens), with none of GPT-SoVITS's code.

The int8 GPT, led along the same line as PyTorch, would pick another token at 8 % of the steps, and its numbers are 3 %
off (RMS). Both figures are the same on an emulated CPU with AVX2 but no VNNI, so older gaming CPUs lose speed with it,
not accuracy.

The front end against what the Python packages gave (`app/sovits/tests/packages.rs`): all 815 number words (inflect), all
53 lines of odd punctuation (nltk's TweetTokenizer), all 490 accented letters (`unicodedata`), and all 242 names and chat
words, split (wordsegment) and read (g2p_en). For words with two readings GPT-SoVITS asks nltk's tagger, which is not
here; a rule reads the words around them. On 151 lines a player might write, the rule reads 3 wrong and the tagger 20
("Please read the rules", "Close the door", "I used my trinket"). The rule was tuned on those lines, so expect more
misses on others: a review's 15 new lines were all wrong at first ("Everyone use your potions"), and led to the rule
that a verb is also what has an object after it. Words with one entry in the dictionary have one reading: "live" rhymes
with "five" and "lead" is "led" everywhere.

**English only.** The engine reads English and nothing else. Accents go ("Schöne" is read as "Schone"). A letter that
has no English base is left out and the rest of the line is said: "Say Привет to him." becomes "Say to him." A line with
nothing left, such as one in Cyrillic, Chinese or Korean, is not said: `Error::NothingToSay`. The voice worker counts
such a line as said, so nothing is heard for it: the backup voice does not step in.

## Does it sound right

The same six lines, base weights, the kit's 4.75 s clip, the recipe's settings:

| | Full precision | int8 GPT |
| :-- | :-- | :-- |
| Words a speech recogniser (Whisper base.en) hears differently | 7 of 87 | 6 of 87 |
| Likeness to Kafka's clip (speaker model, 1 = the same) | 0.87 | 0.84 |

Three of the words are "LGD" for "L G D". The rest: "thicker" for "Ficker", "inn in" heard as one word in both versions,
and at full precision an extra "at" in the first line. Listen to "Meet me at the inn in Stormwind". On the likeness scale
the rest of Kafka's own recording scores 0.90, the kit's Qwen3-TTS samples 0.83, and other people 0.34; the speaker model
is the one v2 Pro is conditioned on, which favours it. None of this replaces a listen: the takes are in the `sovits`
workflow's `sovits-samples-linux` and `sovits-samples-windows` artifacts.

The owner's listening line ("Imagine getting accepted like L G D, ..."), beside their own take from trained weights:

| | Length | Loudness (RMS) | Peak | Pauses of 0.2 s or more |
| :-- | :-- | :-- | :-- | :-- |
| The owner's take | 14.3 s | -19.5 dBFS | -3.3 dBFS | one, at 3.2 s |
| Rust, base weights | 14.7 s | -19.3 dBFS | -0.9 dBFS | two, at 2.7 s and 7.8 s |
| Rust, base weights, int8 GPT | 16.1 s | -19.2 dBFS | -1.6 dBFS | three |

## Listening for short stops

A short reply can join the next sentence in the same fragment. In `cut4`, “Wait. The gate is opening.”
then loses its first full stop. The optional `keep-stops` trial gives the model that stop and a space,
without asking it to synthesise “Wait” separately. It leaves decimals alone. If the added marks would
take a group past 510 characters including its last stop, that group keeps the ordinary `cut4` text.
The app and the command line still default to `cut4`.

In a scratch folder outside the checkout, try the same voice and seed three ways.

```text
sovits-say --model voice --seed 1234 --split cut4       --out normal "Wait. The gate is opening."
sovits-say --model voice --seed 1234 --split keep-stops --out stops  "Wait. The gate is opening."
sovits-say --model voice --seed 1234 --split cut0       --out whole  "Wait. The gate is opening."
```

Compare the end of “Wait”, the first word after it, the pause and the time to first sound. Try a longer
opening sentence too. With `cut0`, the model may need to make the whole line before the first
word can play. A mark in the input does not guarantee a particular pause. The listening verdict is open.

## Speed and memory

The six lines after a warm-up, sampled with the recipe's settings, 4 vCPUs each. The real-time factor is the time spent
over the audio's length, pauses included. "Ordinary sentences" are the first five lines; the last one is the owner's
listening line, whose first sentence is over seven seconds of speech.

| Machine | GPT | Real-time factor | First audio, ordinary sentences | First audio, the listening line | Peak memory |
| :-- | :-- | :-- | :-- | :-- | :-- |
| Windows CI: AMD EPYC 7763, the Ryzen 5000 generation, no VNNI | int8 | 0.54 | 1.0 to 2.8 s | 5.0 s | 836 MB |
| | full | 0.77 | 1.3 to 4.1 s | 6.2 s | 972 MB |
| Linux CI: AMD EPYC 9V45 | int8 | 0.21 | 0.3 to 1.1 s | 2.1 s | 905 MB |
| | full | 0.32 | 0.5 to 1.8 s | 2.7 s | 1064 MB |
| Linux CI: Xeon 6975P-C, two runs | int8 | 0.29, 0.30 | 0.5 to 1.5 s | 2.4, 2.5 s | 806 MB |
| | full | 0.46, 0.50 | 0.8 to 2.6 s | 3.8, 4.0 s | 1060 MB |
| An older Xeon, 2.8 GHz | int8 | 0.55 | 1.0 to 3.4 s | 4.9 s | 896 MB |
| | full | 0.85 | 1.0 to 4.9 s | 7.4 s | 1046 MB |

This session's own container, a shared Xeon at 2.1 GHz, gave 0.27 to 0.49 with int8 and 0.41 to 0.70 at full precision,
depending on what else its host was doing; int8 on two threads, 0.46 in a quiet spell.

- **The deadline.** The recipe wants the first sentence in under 4.8 s, or Piper says the line. With int8 every ordinary
  sentence made it on every machine; the listening line missed it on the Windows runner (5.0 s) and the older Xeon
  (4.9 s). A CPU busy with the game will be slower.
- **CPUs without VNNI** (the int8 instructions Ryzen 5000 and most Intel desktops before the 12th generation lack) still
  gain: on the Windows runner the int8 GPT took 8.6 ms a token against 17.1.
- **There is room left.** In a profile of the int8 GPT only about 28 % of a step was the matrix products; the rest was
  joining caches and small operations.
- **Caches of a fixed length do not help a processor.** In this session's container, one line, two rounds: 8.5 and 9.0 ms a
  token with the cache that grows, 10.6 and 10.7 with the two graphs; with int8 5.1 and 5.2 against 7.2 and 5.9. So the
  export makes no int8 version of them.
- Encoding a new clip in Rust (only with `--voice-graphs`) took 2.8 s and 1.0 GB at its peak.

GPT-SoVITS's own Python on this container, five of the lines, greedy, and Rust saying the same lines within the same ten
minutes (a slow spell; the runs were not alternated, but the decoder, the same work in all, took 0.23 to 0.25 of the
audio's length in each):

| | GPT, ms a token | Time for a second of speech | Peak memory | To load, and to read the clip |
| :-- | :-- | :-- | :-- | :-- |
| GPT-SoVITS (PyTorch, 4 threads) | 18.9 | 0.72 s | 3019 MB (all six lines, and reading the clip) | 5.4 s and 2.3 s |
| Rust, full precision | 21.9 | 0.78 s | 1129 MB (1332 MB for all six) | 1.3 s, no clip to read |
| Rust, int8 GPT | 12.7 | 0.55 s | 866 MB | 1.0 s, no clip to read |

The int8 GPT's greedy takes are other takes, and longer (963 tokens against 777; one line ran on to 329), so its five
lines took 21 s against Python's 22. The sixth line is left out because greedy decoding runs on for 23 s of audio on it;
over all six, full precision took the 40.6 s Python took.

Exe size: `true_kafka_tts.exe` for Windows (MinGW, the app's release profile) is 12,722,176 bytes, and 12,995,072 with
the engine's whole speaking path linked in. LuxTTS's adds 1.04 MB (its Fourier transform), both 1.24 MB.

**The runtime that ships.** The Windows job now runs ONNX Runtime 1.24.4's DirectML build, where the numbers above are
1.32's. On its processor side the parity test passes: 95 of 95 greedy tokens, audio within 3.1e-5. On a Windows
runner (AMD EPYC 9V45, 4 vCPUs; one take of each of the six lines, 23 December): real-time factor 0.27 with int8 and
0.41 at full precision; a token 4.8 and 10.0 ms in the middle, 6.1 and 11.9 ms at 95 of 100; peak memory 765 and 971 MB.
Runners differ, so this says nothing about 1.24.4 against 1.32.

**DirectML, on Windows' software renderer.** The same job says a short line on DirectML's own code with no card behind it
(`--provider directml-software`) and gets the processor's greedy tokens, all of them. So the graphs work there. Its speed
means nothing for a card.

## v2 Pro Plus beside v2 Pro

The makers offer two sizes, and their README (read on 24 December) does not compare them. (No version is called Ultra.)
Both export with the same command and hold to PyTorch within the same limits, and the Rust engine says the same as
PyTorch with both: 95 of 95 tokens on the Linux and the Windows runner, the audio within 4.3e-5 and 2.9e-5 with v2 Pro,
1.7e-4 and 3.3e-5 with Plus (the test's limit is 5e-3). No graph had to change.

The two share the GPT: the public weights are the same file (`s1v3.ckpt`), so the exported GPTs are the same to the byte,
and the clip comes to the same tokens. With the same seed both say a line with the same words at the same pace (the same
tokens), and nearly the same pauses: at full precision one pause in the six lines was half as long again with Plus.
Only the decoder, which makes the sound, and the voice embedding differ.

**On one machine.** Public weights, the kit's clip, the six lines, 24 December, this session's container (a shared Xeon,
4 vCPUs, with VNNI, ONNX Runtime 1.32). The rows of two rounds are `sovits-say` with three takes of each line, the two
versions in turn; the first round was the slower one for both:

| | v2 Pro | v2 Pro Plus |
| :-- | :-- | :-- |
| SoVITS weights | 162 MB | 200 MB |
| Decoder, full precision / half | 175 MB / 88 MB | 251 MB / 126 MB |
| Files for a processor (int8 GPT) | 264 MB and 18 MB of English data | 340 MB and the same 18 MB |
| Files for a card (half precision) | 406 MB and the same | 444 MB and the same |
| Load, two rounds, int8 / full | 0.70 and 0.61 s / 1.08 and 0.87 s | 0.75 and 0.67 s / 1.05 and 0.89 s |
| Time for a second of speech, int8, two rounds | 0.35 and 0.26 s | 0.58 and 0.34 s |
| The same, full precision | 0.62 and 0.54 s | 0.56 and 0.45 s |
| Of that the decoder, over the four runs | 0.10 to 0.18 s | 0.20 to 0.34 s |
| First audio of the listening line, int8, two rounds (the middle of three takes) | 2.5 and 2.2 s | 4.8 and 2.7 s |
| Peak memory, int8 / full (MiB) | 800 / 1024 | 1016 / 1247 |
| The decoders alone, timed in turn, for a second of speech | 0.11 s | 0.20 s |
| Likeness to the clip (speaker model; six lines by five seeds, full precision) | 0.802 | 0.807 |

**On the CI runners**, the same day: both an AMD EPYC 7763 (the Ryzen 5000 generation, no VNNI), 4 vCPUs, Linux with
ONNX Runtime 1.32 and Windows with 1.24. One take of each line, so rougher:

| | v2 Pro | v2 Pro Plus |
| :-- | :-- | :-- |
| Linux: time for a second of speech, int8 / full | 0.45 s / 0.64 s | 0.75 s / 0.89 s |
| Of that the decoder | 0.26 to 0.29 s | 0.55 s |
| First audio of the listening line, int8 / full | 3.8 s / 4.9 s | 6.1 s / 7.1 s |
| First audio, the middle of the six lines, int8 / full | 1.5 s / 2.4 s | 2.5 s / 3.5 s |
| Windows: time for a second of speech, int8 / full | 0.50 s / 0.66 s | 0.83 s / 0.99 s |
| Of that the decoder | 0.31 s | 0.64 s |
| First audio of the listening line, int8 / full | 4.4 s / 5.5 s | 7.3 s / 8.5 s |
| First audio, the middle of the six lines, int8 / full | 1.9 s / 2.6 s | 3.1 s / 3.9 s |

- **The cost is the decoder's: about twice the time.** The two decoders alone (the full precision file in Python's ONNX
  Runtime, the first sentence of each line, seven rounds in turn): 1.9 times, each pair between 1.6 and 2.1. The runners
  agree (1.9 to 2.1). In seconds it depends on the processor: 0.1 s more for a second of speech in the container, 0.25
  to 0.33 s more on the runners.
- **With the long line Plus misses the deadline on the runners, and came near it in the container.** Piper says the line
  when the first sentence is not there after 4.8 s, and the voice bridge gives up at 6 s. With int8 the listening line's
  first sentence took 6.1 s (Linux) and 7.3 s (Windows) with Plus, 3.8 s and 4.4 s with v2 Pro; within one job Plus
  added 2.3 and 2.9 s. (v2 Pro alone has taken 5.0 s for it on that processor: "Speed and memory".) Ordinary sentences
  made it with both, with little to spare for Plus on Windows: 3.3 s and 4.7 s at most, against 2.1 s and 2.9 s. At
  full precision Plus needed 0.99 s for a second of speech there, barely as fast as it speaks. In the container Plus
  made the long line in five of six takes: 2.7 to 2.8 s in the faster round, 4.7 to 4.9 s in the slower one (v2 Pro:
  2.1 to 3.5 s). A player's own processor is not measured.
- **The container's rows for all the work are rough.** Its host was busy: the GPT, one and the same file, took up to 1.8
  times as long in one run as in another. That is why Plus even looks faster there at full precision.
- **On a card** neither is measured. The makers' README gives 0.028 s for a second of speech with v2 Pro Plus on a
  4060 Ti, in a long text, and no figure for v2 Pro.
- **The likeness does not tell them apart.** It is the cosine between what the speaker model, the one both are
  conditioned on, gives for the clip and for one take, measured once, as a number beside the ear. Plus was closer in 14
  of the 30 pairs of takes; the differences of the pairs have a mean of 0.005 and a standard deviation of 0.045. A short
  take gives that model little to go on: with the six lines of one seed averaged first it is 0.844 and 0.847. Do not set
  this beside the 0.87 under "Does it sound right": how that was taken is not recorded, and v2 Pro's takes here do not
  reach it, though the rest of the recording scores 0.91 here and 0.90 there.

The artifact `sovits-pro-and-plus` of a `sovits` run (Actions tab, signed in, kept 90 days) has the six lines by both at
full precision, with the same seed, from the Linux job. Trained weights of one do not work as the other: changing means
training SoVITS again. The owner's trained weights are v2 Pro.

## The starter pack for the owner

One download, one line to paste: it puts the owner's own trained voice into the form Koaxia TTS will speak with, says the
same lines with it and with the public voice, and measures how fast each way to run it is on that PC.

1. The `sovits` workflow packs it (`tools/sovits_bundle.py`): the artifact `koaxia-starter-pack`, on the page of a run
   under the repository's Actions tab. GitHub gives artifacts only to people who are signed in, and keeps this one for 30
   days. It holds `sovits-say.exe`, both ONNX Runtime builds, the public voice, the export with a Python of its own, and
   the scripts.
2. When it is in Downloads, paste the line of `tools/sovits_pack_paste.txt` into PowerShell. It unpacks the download
   beside itself and starts `tools/sovits_pack.ps1`.
3. **Own voice.** It asks for the GPT-SoVITS folder and lists the epochs in `GPT_weights_v2Pro` and
   `SoVITS_weights_v2Pro`, and of v2 Pro Plus in `GPT_weights_v2ProPlus` and `SoVITS_weights_v2ProPlus`, each with its
   version; or for the two files themselves if they are elsewhere or renamed; then for the main clip, its words, and
   more clips. The export makes the voice, checked with `--verify`, in "Koaxia voices" in the user's folder, some 1.6 GB
   (1.8 GB for v2 Pro Plus), one folder for each choice of epochs and clips. Its name gives the two epochs, with "Plus"
   when the SoVITS file came from the v2 Pro Plus folder; which of the two a voice is stands in its `sovits-onnx.json`.
   A voice that works is never written over. If the int8 or the half precision model is over its limit, the voice is
   made again without it.
4. **Listen.** Both voices say the six lines on the processor, into "Koaxia voices\Listen", and the long one a second
   time in one piece ("line5 in one piece.wav"): GPT-SoVITS's own window does not cut a line at its full stops, as the
   game's lines are cut. With extra clips, the timbre is taken from those alone, as that window does, and no longer
   from the main clip too (`--timbre all` of the export tool and of `sovits-say` is the other way, GPT-SoVITS's
   `api_v2`); `voice.json` says which (`"timbre"`). A voice of an older pack is made again that way with key 4.
5. **Measure** (`tools/sovits_speed_test.ps1`): about 9 minutes alone, then twice 5 while the game runs, with the own
   voice. The report is on the clipboard at the end, and in "Koaxia voices\Measured". It names the card, its
   driver and the Windows version, and nothing else about the PC; of the voices it says "public voice" and "own voice".
   What was said for it is beside it. When Koaxia TTS came on while it measured, the report says so.

The same line pasted again comes back to a menu: another epoch, other clips, the same voice again, or the measurement.
The choices are in "Koaxia voices", so a newer pack makes the same voice again with one key, beside the old one.

`--verify` says its line after the kit's clip, whatever clip the voice is made of (`--verify-with`): the weights are what
it is to judge. The logits are compared along PyTorch's own line, so that two tokens as good as equal do not send one of
them another way and refuse a good voice. With the words of the kit's clip and the tokens of another, the GPT rambled, and good weights came out
at up to 0.086 for int8, over the limit of 0.05. Now they are at 0.031 with the kit's clip and with another.

Every program and library in the pack is checked for the libraries it asks for: each has to be in the pack or belong to
Windows. A build machine has Microsoft's C++ runtime and would never miss it; a player's PC may.

**GPT-SoVITS's own Python is not used.** The pack brings the versions CI exports with, so it makes no difference whether
GPT-SoVITS is the Windows package or a conda install, and nothing in its folder is run or changed: two weight files are
read. The public files the export needs (HuBERT, the speaker model, the dictionaries) are in the pack too.

CUDA needs NVIDIA's libraries, which the pack does not hold: it takes those of the installed kit's PyTorch, and says so
when there are none. The pack leaves its folder, the download and "Koaxia voices".

The workflow runs that same line on a second Windows machine, with the public weights under other names in the place of
the owner's, and checks the voice, the report and that the GPT-SoVITS folder is as it was. No runner has a graphics card,
so the card rows are only seen there to fail with a reason. How the card is picked, what CUDA does and how fast either
is, only the owner's PC can show.

## Not measured

- **On a graphics card**: speed, memory, and what DirectML's building its program again for every token costs (the cache
  grows). The caches are bound on the device, so they should not cross main memory; that is untested.
- **The owner's trained weights**: the export takes them (the starter pack, or by hand as below); only they have them.
  Its test loads a checkpoint saved the way GPT-SoVITS saves trained ones.
- **With the game running.** It was not, for any number here.
- **v2 Pro Plus on a graphics card, or trained.** What is measured of it is under "v2 Pro Plus beside v2 Pro".
- **V5 on a graphics card, in half precision, with fixed shapes, or trained**, and V5 beside Qwen3-TTS. What is
  measured of it is under "GPT-SoVITS V5 beside v2 Pro".

## Licences

| Part | Licence |
| :-- | :-- |
| GPT-SoVITS's weights, symbol table, English dictionaries, and the rules this front end follows (RVC-Boss) | MIT |
| CMUdict, inside those dictionaries (Carnegie Mellon University) | BSD-2-Clause |
| g2p_en's homographs and network | Apache-2.0 |
| wordsegment, and its word counts (from the Google Web Trillion Word Corpus, by way of Peter Norvig) | Apache-2.0 |
| chinese-hubert-base (TencentGameMate), only to encode clips | MIT |
| ERes2NetV2 (3D-Speaker), only to encode clips | Apache-2.0 |
| `ort`, `regex`, `rustfft`, `serde` | MIT or Apache-2.0 |
| ONNX Runtime | MIT |
| `DirectML.dll`, in ONNX Runtime's DirectML build | Microsoft's own terms, **not MIT**; the wheel carries no notice for it. A kit has the terms and the third-party notices from Microsoft's own package in `onnxruntime-licenses.txt` (`tools/kit-inputs/directml-licenses.txt`): section 1a allows giving the file out in an application for Windows, not by itself |

The exe links nothing GPL. The export writes `LICENSES.txt`, a list of what came from where. Before the model ships, the
full texts with their copyright lines have to go with it, and ONNX Runtime's `LICENSE` and `ThirdPartyNotices.txt` with
its DLL.

## Your own trained voice

On a PC with GPT-SoVITS, with a Python that has `torch`, `torchaudio`, `transformers`, `onnx`, `onnxruntime`,
`soundfile`, `resampy`, `g2p_en` and `wordsegment` (GPT-SoVITS's own has most of them; this was run on Linux, not yet with
that Python):

```
python -I tools\export_sovits_onnx.py --gpt-sovits <GPT-SoVITS> --out <a folder outside this repository> ^
    --gpt <GPT-SoVITS>\GPT_weights_v2Pro\<yours>.ckpt --sovits <GPT-SoVITS>\SoVITS_weights_v2Pro\<yours>.pth ^
    --ref-wav <main clip, 3 to 10 s> --ref-text <its exact words, a text file> --aux-wav <clip> --aux-wav <clip> ^
    --int8 --two-graphs --fp16 --verify
```

The export runs for about two minutes. It is for v2 Pro and v2 Pro Plus weights (for those, the folders
`GPT_weights_v2ProPlus` and `SoVITS_weights_v2ProPlus`); other versions are refused.

A trained voice is private, and this repository and its kits are public. So neither the export nor `sovits-say` writes a
voice or a take inside a checkout, `.gitignore` and `tools/hygiene.py` keep model files and `voice.json` out of commits,
and `tools/make_kit.sh` and `tools/kit.py verify` refuse a kit that has one. They know a file by its name: a model or a
voice under a name of your own is yours to look after.

## Stage 2, if the owner says go

What it has to supply, none of which changes the HTTP API:

1. **GPU numbers first**, on the owner's PC: `sovits-say --provider directml`, and `cuda`. Half-precision graphs (`--fp16`,
   made since) belong in that test. DirectML needs only `onnxruntime.dll` and `DirectML.dll`. The CUDA
   build also needs NVIDIA's CUDA and cuDNN libraries: from 1.27 on ONNX Runtime's packages on PyPI are for CUDA 13,
   while the kit's PyTorch carries CUDA 12.8, so sharing those takes 1.26 or a separate CUDA 12 build.
2. **Where the model files come from**: a download of their own, or an export on the owner's PC. The kit's checks refuse
   them today, as they should for a private voice.
3. 24 kHz, 16-bit audio in whole 80 ms frames (the engine gives 32 kHz floats).
4. ONNX Runtime in the kit, the update and both installers.
5. **The device in use, shown in the app, and a real fallback.** Today only a GPU that cannot load the graphs falls back
   to the CPU, without saying so; one that loads them and then fails gives an error for every line. On a GPU, say one short
   line before accepting it, and otherwise take the next device and keep the reason.
6. A process of its own, so a GPU crash does not take the server and Piper with it; the new exe mode has to be known to
   `is_server_process` and the installers' process checks.
7. A line that can be stopped, checked at every token, for when the caller hangs up or Piper has taken over.
8. An engine id other than `sovits`, which the Python recipe uses; off by default.

**GPT-SoVITS V5** (the makers put its weights up on 5 October 2026) was tried beside v2 Pro on 24 and 25 December:
"GPT-SoVITS V5 beside v2 Pro", at the end. Nothing of it is in the tree, and what Beta 0.1.0 is does not change.

**A shorter first step.** The Manager asked whether to begin with a small Python engine folder that starts `sovits-say`
and passes it one sentence at a time. Yes, that is the way to start. The worker already supplies the text rules, the
lexicon, the speech rate, the frames, the idle unload and the warm-up, and it works with both servers. What it needs in
Rust, a mode that stays open, reads sentences and ends when its parent does, is item 6 and is kept; only some 150 lines of
Python are thrown away once the Rust server calls the engine itself.

## GPT-SoVITS V5 beside v2 Pro

The owner asked to see it: "Sovits V5 tts that released recently would be nice to see". It was set up in scratch on 24
and 25 December, from the makers' code at commit `6d51ffc` (the one `tools/fetch_sovits_weights.py` pins) and their
weights (`lj1995/GPT-SoVITS` at `8f88575`, folder `gsv-v5-pretrained/`). File and line below are in that code, under
`GPT_SoVITS/`; `config.py`, `webui.py`, `README.md` and `LICENSE` are in its root. **Everything here is from a
processor. Nothing was measured on a graphics card, and nobody has heard a take:** the takes went to the owner, and the
verdict on the sound is theirs.

**In short.** V5 keeps v2 Pro's GPT and replaces the part that makes the sound. That part is nine times as large (1,590
MB of graphs against 175 MB), and on a processor it is far too slow: V5 turbo needed 2.3 to 4.6 s for a second of speech
and V5 dev 26 to 60 s, where v2 Pro needs 0.6 s, and no V5 line began to sound within the server's 4.8 s. The speaker
model puts V5's takes nearer the clip than v2 Pro's in 15 of 16, with turbo and with dev. The three networks of V5 turbo
export to ONNX and run in ONNX Runtime with the same result as PyTorch, so the Rust engine could run it. Whether a
graphics card makes it fast enough was not measured; what it would take is listed below. The makers give code and
weights as MIT, with one open point under "Licences of V5".

### What V5 is

| | v2 Pro | V5 |
| :-- | :-- | :-- |
| GPT (text to tokens, 25 a second) | `s1v3.ckpt` | The same file (`config.py:28-31`) |
| From tokens to sound | One network, straight to sound: a graph of 175 MB | An encoder (179 MB), a flow model (1,353 MB; 22 layers, 1024 wide, `module/models.py:1316-1320`) that makes a picture of the sound (100 bands, 100 frames a second) in several passes, and a vocoder (58 MB, `TTS_infer_pack/TTS.py:735-758`) that turns the picture into sound |
| Passes of the large network | 1 for a sentence | For each chunk of a sentence (5.25 s of speech with the kit's clip): turbo 4; dev 64, which is 32 steps, each run twice for guidance of 1.30 (`module/models_v5.py:53-54`) |
| Sample rate | 32 kHz | 48 kHz |
| The voice comes from | The clip's tokens, 1,024 numbers from its spectrogram, and the speaker model's 20,480 | The clip's tokens, 512 numbers from its spectrogram (`module/models.py:1295`), and the clip's own sound picture, at most its last 5 s, put in front of every sentence (`module/models_v5.py:55-59`). No speaker model |
| Clips | A main one and others for timbre | One, with its exact words (`TTS_infer_pack/TTS.py:1265-1266`, `:1791`) |
| The makers' weight files | 162 MB | 766 MB for turbo, 766 MB for dev (both in half precision), and a vocoder of 58 MB for both |

Turbo and dev are two sets of weights for the same networks: 217 of 681 tensors are the same to the bit, in the flow
model 1 of 363.

**A v2 Pro GPT can drive V5.** The makers' settings name the same GPT file for both. The table that turns sound into
tokens is the same but for rounding: of its 786,432 numbers V5 dev's differ from v2 Pro's in 34 and turbo's in 52, by
0.004 at most, and every one of the 1,024 codes has its own number in v2 Pro as the nearest. The kit's clip comes to the
same 133 tokens with V5's own table as with v2 Pro's. So every V5 take here was made from the tokens the Rust engine's
v2 Pro GPT wrote, and a GPT trained for v2 Pro should serve V5 as it is. The SoVITS half does not carry over: the
owner's trained SoVITS weights are for v2 Pro's decoder, and V5 has another.

**Training V5 on a speaker's clips**, by the makers' code, none of it run here: the GPT is trained as for v2 Pro. The
sound half is trained as small added matrices (LoRA, rank 16 to 128, 32 by default, `webui.py:1738-1742`) on the flow
model's attention (`s2_train_v3_lora.py:153-158`), from the same prepared folders as v2 Pro (text, HuBERT features, 32
kHz clips), for 2 rounds by default and 16 at most (`webui.py:128-132`). The page sets the batch to the card's memory in
GB divided by 8, where v2 Pro's is divided by 2 (`webui.py:119`): one clip at a time on a card of less than 16 GB. When
the weights are read the matrices are folded into the flow model (`TTS_infer_pack/TTS.py:655-667`), so a trained V5
would be the same graphs with other numbers. How long it takes is not written there and was not measured. The makers'
own claim for V5 is "Significantly improved voice similarity without SoVITS fine-tuning" (`README.md`, "V5 Release
Notes").

### The takes

Eight lines written for this (two shouts, a long sentence, a question, numbers, a fantasy name, a calm paragraph of
three sentences, a call in a fight), English, the kit's clip and its words, the recipe's settings, seeds 1234 and 4321.
v2 Pro is the Rust engine at full precision. The V5 takes were made from the same tokens, so in every row the words, the
pace and the length are the same and only the part that makes the sound differs. They went to the owner as one page with
the takes side by side; none is in the repository. **Not heard.** What can be said without an ear, 16 takes of each:

| | The clip | v2 Pro | V5 turbo | V5 dev |
| :-- | :-- | :-- | :-- | :-- |
| Sample rate | 24 kHz | 32 kHz | 48 kHz | 48 kHz |
| Likeness to the clip by the speaker model, middle take of seed 1234 / of seed 4321 | 0.88 between its two halves | 0.83 / 0.74 | 0.89 / 0.85 | 0.88 / 0.84 |
| The same, lowest to highest | | 0.46 to 0.91 | 0.43 to 0.93 | 0.48 to 0.92 |
| Brightness: 4 to 11 kHz against 0.3 to 3 kHz | -14.5 dB | -17.7 / -16.4 dB | -16.6 / -15.6 dB | -16.9 / -16.4 dB |
| Above 12 kHz, of all the energy | nothing (-113 dB) | -38 dB | -47 dB | -46 dB |
| Level (RMS) | -16.9 dBFS | -19.6 dBFS | -17.8 dBFS | -17.5 dBFS |
| Pitch movement, semitones | 12.0 | 9.4 / 9.1 | 8.4 / 9.2 | 9.6 / 10.0 |
| The 16 takes as WAV | | 5.7 MB | 8.5 MB | 8.5 MB |

- **Likeness** is the speaker model the export already holds (ERes2NetV2): 1 is the same voice by its measure. It
  should be kinder to v2 Pro than to V5, since v2 Pro's decoder is given that very vector and V5 never sees it; that was
  not tested. Even so V5 turbo is ahead of v2 Pro in 15 of the 16 pairs (two of them by 0.002 or less), and V5 dev in 15
  too. Dev is no nearer than turbo: turbo is ahead of dev in 12 of 16. The two shouts of one or two seconds score 0.43
  to 0.62 with all three: on so little speech, and shouted, the number says little. It is a model's opinion, not an
  ear's.
- **Brightness** is the energy from 4 to 11 kHz against that from 0.3 to 3 kHz; both bands lie under the 12 kHz the
  clip's file can hold. All three are duller than the clip by it: v2 Pro by 2 to 3 dB, V5 turbo by 1 to 2 dB, V5 dev
  by 2 dB. The number moves with the words of a line (-23 to -14 dB over the eight), which are the same for all.
- **Above 12 kHz** V5's 48 kHz files hold less than v2 Pro's 32 kHz files, not more: the clip is a 24 kHz file with
  nothing up there, which fits V5 taking its sound from the clip's own picture. A clip with sound above 12 kHz was not
  tried. The game's sound path is 24 kHz (`app/core/src/server/frames.rs`), so nothing above 12 kHz reaches a player
  either way.
- No take has a sample at full scale, and none is silent.

### Speed and memory, on a processor

The session's container (a shared Xeon at 2.3 GHz, 4 vCPUs, with VNNI, 15 GB), the 16 takes, each model in turn. v2 Pro
is `sovits-say` with ONNX Runtime 1.32. V5 is the same run's GPT time with V5's decoder in PyTorch 2.7.1 at full
precision in place of v2 Pro's. Other light work ran beside some of the dev takes, so dev's times are rough.

| | v2 Pro, full precision | V5 turbo | V5 dev |
| :-- | :-- | :-- | :-- |
| Work for a second of speech | 0.57 to 0.64 s | 2.3 to 4.6 s, in the middle 2.7 s | 26 to 60 s, in the middle 33 s |
| Of that the GPT | 0.42 s | the same | the same |
| Of that the part that makes the sound | 0.19 s | 1.9 to 4.2 s: flow model 1.6 to 3.8 s, vocoder 0.2 to 0.3 s | 25 to 60 s, all but 0.2 to 0.3 s of it the flow model |
| First sound: shortest, middle, longest | 0.8 / 2.3 / 7.0 s | 5.7 / 9.8 / 30.7 s | 62 / 110 / 387 s |
| Lines of 16 that began within 4.8 s | 14 | none | none |
| Peak memory | 1.2 GB, the GPT included | 3.2 GB for the sound part alone | 3.1 GB for the sound part alone |
| Load | 1.0 to 1.1 s | 3.1 to 3.3 s, and 0.6 s for the clip | 3.3 to 3.5 s, and 0.7 s for the clip |

(v2 Pro with the int8 GPT, seed 1234: 0.42 to 0.54 s for a second of speech, first sound 1.6 s in the middle, 1.0 GB.)

- **Short lines cost V5 the most** for each second, because the clip's 475 frames go through the flow model with every
  sentence: "Behind you!" is 1.2 s of sound, and the sound part alone works 5.2 s for it with turbo and 74 s with dev.
- **V5 needs the whole sentence before the first sound** as the makers' ordinary path runs it: all the GPT's tokens,
  then every pass, then the vocoder; a request to stream falls back to whole pieces (`TTS_infer_pack/TTS.py:1214-1217`).
- **In ONNX Runtime** on the ten sentences of seed 1234 in turn (the three longest cut to their first chunk), V5 turbo's
  flow model took 1.2 to 2.0 times PyTorch's time (in the middle 1.3; PyTorch keeps the text's part of the work between
  passes and the exported graph does it again each pass), the vocoder 0.9 times. ONNX Runtime with the flow model and
  the vocoder alone: 2.8 GB at the peak, loaded in 3 s.

### Could it run in the Rust engine

**The networks export.** The three of V5 turbo were exported (dev has the same networks; its weights and its second
pass for guidance were not put through the graphs) with PyTorch 2.7.1's exporter at opset 17, in standard
operators only, and held to PyTorch in ONNX Runtime 1.32 at lengths they were not traced with:

| Graph | Takes | Gives | Size, full precision | Against PyTorch |
| :-- | :-- | :-- | :-- | :-- |
| Encoder | tokens `[1,1,T]`, phonemes `[1,P]`, the voice's 512 numbers | features `[1,512,4T]` | 179 MB | 1.5e-6 at 254 tokens |
| One pass of the flow model | the picture so far, the clip's picture, the features (each `[1,·,F]`), the time | the step to take | 1,353 MB | 1.3e-6 after all 4 passes at 1,000 frames |
| Vocoder | the picture `[1,100,F]` | sound `[1,1,480F]` | 58 MB | 4.7e-7 at 437 frames |

A sentence made wholly in ONNX Runtime differs from PyTorch's by 3.4e-4 at most in the sound, over those ten sentences.
The loop of passes, the noise and the cutting into chunks are a few lines of arithmetic outside the graphs
(`module/models.py:1121-1193`, `module/models_v5.py:55-83`). Nothing was written in Rust.

**What changes shape:** the count of tokens and phonemes, and the count of frames, which is the clip's (at most 500) and
the sentence's together, at most 1,000 (`module/models_v5.py:7-13`). A sentence longer than that room is made in
chunks; with the kit's clip a chunk holds 5.25 s of speech. DirectML builds its program again for every new shape, so
on a card the flow model wants one fixed length of 1,000 frames, the rest filled and masked. The exported graph has no
mask input yet; that, and the vocoder at a fixed length, are untried.

**What it would take**, in order:

1. Numbers from a graphics card, with the three graphs as they are (`onnxruntime` and DirectML on the owner's PC): the
   flow model's time for one pass at 1,000 frames decides everything else.
2. The export: V5's three networks in `tools/sovits_arch.py` and `tools/export_sovits_onnx.py`, with `--verify` against
   the makers' code as for v2 Pro; the pace (0.95) as an input, which the trial left at 1 because the makers' code
   takes it into the length (`module/models.py:1366-1370`); a mask for the fixed length; half precision, checked.
3. The voice file: the clip's sound picture and features (some 290,000 numbers) in place of the speaker model's vector.
4. The engine: a third way from tokens to sound in `app/sovits`, with the loop of passes and its noise in Rust, and
   48 kHz brought down to the sound path's 24 kHz.
5. Speaking in pieces, if a card is not fast enough for whole sentences: the makers have an optional path that makes
   2 s windows as the tokens arrive, with 0.12 s of the sound to come, 0.5 s of tokens held back and a 40 ms crossfade
   (`TTS_infer_pack/streaming.py:32-35`, `:210-315`). The first window then waits for some 2.6 s of speech in tokens
   and one run of the passes over the clip and the window.
6. The licence texts (below), and a download.

**The download** would grow. For a card in half precision, by the sizes above (half precision was not made): the flow
model some 677 MB, the encoder 90 MB, the vocoder 29 MB and the GPT's two graphs 318 MB as now: about 1.1 GB, against
406 MB for v2 Pro. A second V5 variant adds another 0.77 GB.

**The 4.8 s to first sound.** On a processor V5 cannot keep it: with turbo the shortest line took 5.7 s and the middle
one 9.8 s, and dev takes 16 times turbo's time in the flow model, a minute at the least. With windows of 2 s turbo still
could not here: the tokens for the first window take about 1 s, and one run of four passes over the clip and the window
about 6 s by the times measured. So on a processor V5 is out, and a PC without a graphics card keeps v2 Pro with the
int8 GPT. Whether a card keeps the 4.8 s is not known and is the first thing to measure: the GPT's share is the same as
v2 Pro's, and in place of a decoder of 175 MB run once V5 has a flow model of 1,353 MB run four times, and a vocoder.

### Licences of V5

- The code: `LICENSE` in the makers' repository, "MIT License", "Copyright (c) 2024 RVC-Boss".
- The weights: the makers' model card (`lj1995/GPT-SoVITS`, `README.md`) says `license: mit` and "pretrained models used
  in https://github.com/RVC-Boss/GPT-SoVITS". The folder `gsv-v5-pretrained/` holds the three weight files and no
  licence file of its own.
- The flow model's code is the makers' copy of F5-TTS's network (`f5_tts/`; their `README.md:466` names where it is
  from), and it carries no licence file there. Before anything of V5 ships, that origin's licence text has to be found
  and go with it, as the texts for v2 Pro must.

### Not measured, for V5

A graphics card, in any way. Half precision, fixed shapes and DirectML. The makers' graphics-card speed-ups
(`cuda_graph`, `flash_attention`). A clip with sound above 12 kHz. A trained V5, and training itself. Languages other
than English. Qwen3-TTS on the same lines: that would have meant setting up the kit's Python worker and its model here,
so it was left out. And the sound itself: not heard.
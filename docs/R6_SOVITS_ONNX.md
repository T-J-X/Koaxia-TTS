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
3. **Decoder** (`vits.onnx`). The tokens, the phonemes and the voice embedding become 32 kHz audio in one go, so a
   sentence plays once all of it is made.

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

**Still built again:** the decoder, whose shapes follow the line's length. Every line of a new length may wait for
DirectML there. How long that is, only a card can show (the speed test says lines of six lengths). If it is much, the
decoder needs a few fixed lengths too.

**Half precision** (`--fp16`) writes those two and the decoder again at half the size, for cards. The caches are half
precision too, the logits stay full. Held to PyTorch at full precision on the public weights, on a processor: the GPT's
numbers are 0.1 % off (the limit is 1 %) and it would pick another token at 1.7 % of the steps (limit 10 %); the
decoder's error is 2 % of the audio's loudness (limit 5 %). `sovits-say --fp16` speaks with them.

### Which device speaks

`kafka_sovits::pick` tries the devices in order, half precision before full on a card, int8 before full on the processor.
Each loads the model and says "Keep your voice down."; a card then says an ordinary line of another length, and that one
is timed, because DirectML builds its programs the first time and the decoder's for a new length. A card is refused when
it cannot load, gives values that are not numbers, does not end the line or gives silence, has not said a line in 20 s,
or needs more than a second of work for a second of speech. One that is lost or too slow is not tried again in full
precision. When a card needs more than 0.4 s for a second of speech, the processor says the line too, and the faster one
speaks. The processor comes last and is only refused when it fails. Every refusal keeps its reason (`sovits-say --pick`
prints them). A driver that never answers cannot be left from inside: whoever calls `pick` ends the process then.

For whoever drives the engine: `Error::NothingToSay`, `Error::Stopped` and `Error::CardLost` are told apart. A `Stop` ends a
line within one token, and the engine is ready for the next at once. After `CardLost` nothing loaded on the card works
again: drop the engine, then load once more. `warm_up` says a line nobody hears; `set_seed` needs no reload.

## Does it say the same as GPT-SoVITS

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

**What may come later: GPT-SoVITS V5.** The makers put its weights up on 5 October 2026: two SoVITS files of 766 MB
each and a vocoder of its own, 58 MB. They promise "significantly improved voice similarity without SoVITS fine-tuning".
Nothing here is built for it. By its files it is made like v3 and v4, a large model with a vocoder beside it, so another
network than v2 Pro; and the owner's trained weights are for v2 Pro.

**A shorter first step.** The Manager asked whether to begin with a small Python engine folder that starts `sovits-say`
and passes it one sentence at a time. Yes, that is the way to start. The worker already supplies the text rules, the
lexicon, the speech rate, the frames, the idle unload and the warm-up, and it works with both servers. What it needs in
Rust, a mode that stays open, reads sentences and ends when its parent does, is item 6 and is kept; only some 150 lines of
Python are thrown away once the Rust server calls the engine itself.

---
name: kafka-voice-listen
description: Find out why a Koaxia TTS voice sounds wrong (robotic, flat, metallic, clicking) in a session that cannot hear it, that is the suspects in a fixed order, fair pairs of takes, checks that need no ear, how to prepare reference clips, and what to hand the owner to listen to. Use when anyone reports how a voice sounds, and before a change to clips, voice files, settings, precision, shapes, streaming or the sound path after the engine is called done.
---

# Why a voice sounds wrong, when the session cannot hear it

Read `kafka-onnx-voice` first (exporting, speed, devices, private voices). This skill is only about the sound.

## The rule

- A change to a voice is not done until it is heard. Only the owner's ear decides whether their voice is right.
- A session that cannot listen writes "not heard" and names the takes to compare. Never write "sounds better".
- A number can show that two takes differ, or that a clip is damaged. It never shows that a take is right.
- One change at a time, in the order below. Stop at the first suspect the owner confirms.

## Private voices

- `kafka-onnx-voice`, "Private voices: read this first", holds in full. Clips, takes, reports (they hold each line's
  text and tokens) and scratch scripts stay outside the checkout: `sovits-say` refuses to write inside one.
- Name a take by what changed ("original clip", "raised clip", "full precision"), never by a file, a folder or the
  voice's name. Takes of the owner's voice are made on their PC: write commands with `<voice folder>`.

## A fair pair

- Same line, same seed, same device, one change. `sovits-say --out` writes `line<i>.wav` at 32 kHz.
- The seed is 1234 unless set (`EngineOptions::default()`; `sovits-say --seed N`; the worker's `--seed`). It drives
  the token draw and the decoder's noise (`say_streaming`, `app/sovits/src/engine.rs`; sentence `i` gets the seed
  plus `i`). So a line is the same take every time, and may be a poor one by chance: make each pair with three seeds.
- The baseline is full precision on the processor, each sentence in one piece: `--provider cpu`, neither `--int8` nor
  `--fp16`, never `--provider auto`. Every other take is compared with it.
- Not the baseline: the starter pack's "Listen" takes (int8 when the voice has `t2s_int8.onnx`,
  `tools/sovits_pack.ps1`), and what `pick` chose in the app (half precision first on a card, int8 on the processor).
- The port is held already: `app/sovits/tests/parity.rs` (greedy tokens equal, audio within 5e-3, public weights, in
  `sovits.yml`) and the export's `--verify`, which the pack runs on the owner's weights with the kit's clip. So a
  difference from GPT-SoVITS's own window is first looked for in the clips and the settings, not in the port. That
  window draws from another generator, does not cut at full stops (`--split cut0`), and starts with top_p 1 and
  temperature 1 (`Sampling::default()`).

## The suspects, in this order

### 1. The clips
- The export (`read_clip`) and the engine (`Clip::prepare`, `app/sovits/src/voice.rs`) resample every clip themselves:
  to 16 kHz for the tokens (resampy's `kaiser_best`; `resample_kaiser_best`), to 32 kHz and on to 16 kHz for the
  timbre (torchaudio; `kafka_lux::dsp::resample`). The clips in `refs/` are 24 kHz. Raising a rate is never needed.
- Raising adds nothing above the original band, and a poor upsampler leaves mirror images there. Nothing above 8 kHz
  reaches the tokens or the speaker features; the spectrogram reads up to 16 kHz, so images reach the timbre.
- Sounds like: a metallic or hissing edge (images), dull (a band that ends early), harsh (clipping), a room or a hiss
  in every line (noise), slow or flat lines (the main clip: its tokens are what the GPT continues).
- Check: checks 1 to 3 on every clip. The main clip is 3 to 10 s (`fits`; `encode_voice` in the export), any other
  60 s at most. The transcript is the exact words; `sovits-say --phones` shows how they are read. At load it prints
  the voice's tokens (25 a second) and phonemes: phonemes over seconds is the main clip's pace.
- Change: the voice made again from the original recordings at their own rate. Decides: the numbers, whether a clip
  is damaged; the owner, whether that was the cause.

### 2. The voice file
- `voice.json` holds the main clip's tokens and words, and one embedding, `ge`: the timbre. With extra clips `ge` is
  averaged over those alone (`"timbre": "extra"`, GPT-SoVITS's own window); `--timbre all` of the export and of
  `sovits-say` averages the main clip in (its `api_v2`). A file without `timbre` is of one clip, or older and of all.
- A voice file belongs with the graphs it was exported with: one from other weights of the same version loads, and
  has the wrong timbre (`Voice::check`). Sounds like: the right words in a voice that is thin, mixed or not hers.
- Check: `clips` and `timbre` in the file. A cosine between two files' `ge` says that they differ, not which is right.
- Change: `--timbre all` against `extra`; then one extra clip left out at a time. Decides: the owner.

### 3. The weights
- The GPT sets the delivery, SoVITS the timbre (`docs/SOVITS_V2PRO.md`, section 4). A late GPT epoch can sound stiff
  or repeat itself: try a less-trained one, around epoch 10 rather than 15. Keep the SoVITS epoch the owner likes.
- If the lines the weights were trained on were raised like the clips, the weights may have learned it. No clip
  repairs that, only training again from the originals. Not verified: ask the owner what the training lines were.
- Check: a voice of the public weights and the same clips (the export without `--gpt` and `--sovits` takes the
  pretrained ones). If that one is not robotic, look at the weights before the clips. Check 5 on both.
- Change: one epoch of one model at a time (the pack's menu makes a folder for each choice). Decides: the owner.

### 4. The settings
- The recipe is fixed: top_k 15, top_p 0.85, temperature 0.85, repetition 1.35 (no flag sets it), speed 0.95, pause
  0.3 s, cut at full stops (`Settings::default()`, `engine.rs`; `docs/SOVITS_V2PRO.md` 3; `docs/BETA_PLAN.md` 4).
- Lower top_k, top_p or temperature make the delivery steadier, so flatter. "Steady" must never mean top_k 1: one
  line then ran on for 23 s. The app changes speed and pause only (`tune`); speed is the decoder's own (`frames_for`).
- Check: `settings` and `seed` in the `--json` report, and three seeds. Change: one of `--top-k`, `--top-p`,
  `--temperature`, `--speed`, `--split`, `--interval`. Decides: the owner; a value they like is not a new default.

### 5. Precision
- The int8 GPT (processor) makes other takes: another token at 8 % of the steps, and on the public weights a longer
  take with more pauses. Half precision (`--fp16`, cards) has written limits (`docs/R6_SOVITS_ONNX.md`, "Half
  precision"). The decoder has no int8 version.
- Check: `device`, `int8` and `fp16` in the report; `sovits-say --pick` prints what was picked and what was refused;
  the worker writes "GPT-SoVITS speaks on ..." to `qwen_console.log`. Then check 7.
- Change: the baseline against `--int8`, then `--fp16`. Decides: the limits for a file, the owner for the sound.

### 6. Shapes: padding and masks
- In the tree today: on DirectML the GPT's phonemes are padded to a multiple of 128 (`PADDED`, `app/sovits/src/gpt.rs`)
  and the step graph reads a mask for the places that count. `--verify` holds both layouts to PyTorch, every token.
- Format 2 has one decoder. Format 3 can pad codes, phonemes and frames with explicit masks. Compare
  `--pad-decoder` with whole decoding at identical precision, prompt, tokens and speed. Check the effective
  `padded_decoder` field. A request against an old export leaves it false.
- Check the true frames only and test the masked tail separately. Keep the noise draw identical over the real
  length. `app/sovits/tests/parity.rs` compares the collected samples with the ones handed to the player.

### 7. Chunked streaming
- Compare the whole line with `--early` alone, then both trials. Confirm the effective `early` field and
  `joins_s` in the report. A sentence can be short enough that it has no joins.
- With padding alone the generator receives windows of a complete sentence. With early playback the decoder
  commits latent frames with limited future context, blends their overlap and sends each sample once.
  The latter can change a held vowel even when the words and total length match.
- Run `tools/sovits_compare.py` on matching reports and WAVs. Listen blind to the same line and seed. Check
  clicks, repeated or dropped syllables, pitch, changes of level and sentence endings. See `docs/SOVITS_COMPARE.md`.

### 8. After the engine
- Each sentence is resampled from 32 to 24 kHz (`kafka_lux::dsp::resample` in `app/shell/src/sovits.rs`), stretched
  for WoW's speed (`Wsola` in `app/core/src/server/voice_worker.rs`) and sent as 16-bit frames (`frames::pcm16`).
- The stretch (`app/core/src/server/stretch.rs`) is WSOLA: 40 ms Hann windows every 20 ms, each moved by up to 12 ms
  to line up with the one before. WoW's rate, -10 to 10, is 0.4 to 2.5 times the pace (`speed_of`). At rate 0 the
  sound passes through untouched. Away from 0 it can sound metallic, doubled or choppy, more so the further away.
- A line said before plays from `phrase_cache` (its key: the text, the rate, the voice's files, settings and seed,
  `SOUND`). A change to the engine's code needs `SOUND` raised, or the old take plays.
- Check: ask for the owner's WoW speech rate. Then the engine's WAV, brought to 24 kHz with torchaudio's defaults,
  against what the worker sends at rate 0 (`kafka-voice-worker`, "Sound"): 16-bit rounding apart, no more. Use one
  plain sentence: the worker rewrites text (`textnorm::for_own_voice`) and says each sentence with the plain seed.
- Change: rate 0 against the owner's rate. Decides: the numbers for rate 0, the owner for the stretch.

## Checks that need no ear

Use [the clip check](../../../app/sovits/REFERENCE_CLIPS.md) for 2 with the original rate known, and
for 3. [Compare paired takes](../../SOVITS_COMPARE.md) for 4 to 7. Keep any other analysis of private
recordings in scratch outside the repository.

1. **Bandwidth.** Average the power spectra of Hann windows (2048 samples, half overlapping), in dB under the peak.
   Real content falls off slowly up to half the rate. A raised clip has a cliff at half its old rate (8 kHz for
   16 000, 11 kHz for 22 050, 12 kHz for 24 000). Proves where the content ends, not that a take suffers from it.
2. **Above the old band.** The power above the cliff over all the power, in dB. A good resampler leaves the noise
   floor there; more, shaped like the band below turned over, is images. Proves a poor upsampler, not that it is heard.
3. **Clipping and noise.** Count samples at 0.999 of full scale or more, and runs of three or more equal samples at
   the file's own peak (clipped, then scaled down). For noise, the level of the quietest tenth of 20 ms windows
   against the loudest tenth. These are warning signs. Quantization can also leave flat peaks. Confirm by listening.
4. **Clicks.** The jump between neighbouring samples at each chunk edge, over the median jump in the 20 ms around it;
   the same ratio at a hundred places away from edges. Check the edges that stand out by ear. A consonant can have a sharp onset too.
5. **Pitch movement.** Autocorrelation of 40 ms windows every 10 ms; the strongest lag between 70 and 400 Hz, voiced
   when over half of lag 0. In semitones around the median, report the 10th to 90th percentile spread. Much less
   spread than the original recordings is flat, and flat reads as robotic. It says nothing of a metallic timbre.
6. **Two takes.** `tools/compare_wavs.py` (mel-cepstral distortion, log-mel correlation, largest sample difference;
   `--dtw` when the timing differs) reads 24 kHz only: resample both takes the same way first. The same take is 0.17
   to 0.35 dB and 0.99998 (R6); another seed is far apart. Proves "the same" or not, never which is better.
7. **Tokens.** The `--json` report has each sentence's `tokens` and the take's `levels` (length, loudness, peak,
   pauses). Equal tokens: the GPT did the same, so a difference is in the decoder or after it.

## Preparing clips

- Use the original recording at its own rate. Never raise the rate. When the rate is outside `RATES`,
  resample once to a supported rate with a good band-limited resampler. The engine accepts 24 000 Hz.
- Trim in pauses, never inside a word. Leave the level alone: never normalise into clipping.
- One main clip of about 5 to 6 s at a natural pace, not slow or breathy, with its exact words in a text file.
- 2 to 3 more clips of the same voice for the timbre. WAV files (`sovits-say --ref` reads nothing else).

## What the owner gets

A short table, with nothing to work out. Each pair is the same line and seed and has one question. Say where the
takes are by what changed, write "not heard" for all of it, and say what stays open.

| Pair | What differs | What the numbers say | Question |
| :-- | :-- | :-- | :-- |
| 1 | original clip / raised clip | check 2: `<dB>` / `<dB>` | Which is robotic: first, second, both, neither? |
| 2 | full precision / int8 | `<n>` of `<n>` tokens differ | The same question |

## Not known yet

- Nothing here has been heard on the owner's voice. Why it sounds robotic is not known.
- Whether the raised clips are the cause, and whether the training lines were raised too.
- #177 brought the speed experiments from `wip/speed-pipelines` behind `SpeedTrial`. Record the effective
  settings and graph format for suspects 6 and 7. Compare whole and streamed output separately from padding.
- How any precision sounds on a real card (R6, "Not measured"), and which settings the owner's own take used.
- What each fault "sounds like", and every threshold in the checks, is an expectation, not a measurement.

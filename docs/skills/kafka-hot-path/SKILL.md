---
name: kafka-hot-path
description: Prove that a change makes Koaxia TTS faster or lighter, that is what each speed number means and where it is printed, where a line's time goes, measuring the voice with sovits-say before and after in turn, why a DirectML build is not speed, what padding has to prove, allocations in the GPT's loop, what each machine can show, the limits of gate A, and the idle, start and pipe cost of the app and the bridge. Use before a change that is meant to be faster or use less memory, before any speed or memory claim, and when a number comes from another session or PC.
---

# Hot paths: a number before, a number after

Read `kafka-onnx-voice` first: its "Measuring" has the lines, the takes, the states and what a report holds. This
skill adds how a change is proven. It stands in for `rust-performance` and `rust-memory` while those are not loaded.

## The rule

- No speed or memory claim without a number from before and one from after: same machine, same lines, same settings,
  same build, taken in turn (A, B, A, B). Two takes of the same build show the noise. A gain under it is not shown.
- Tag every number as `docs/RUST_PLAN.md` does: **[measured]** timed by the session that writes it, **[code]** read in
  the code, **[estimate]** worked out and not timed.
- A number from another session or another PC is **as reported**, with its machine and date, until it is taken again
  from this tree. Code that is not in the tree has no number in the tree.
- "The same" and "slower" are results. Write them down, and do not keep a change for a gain nobody saw.
- A faster line that says something else is not a speed change: parity first (`kafka-onnx-voice`).

## The words

| Word | Means | Where it is printed |
| :-- | :-- | :-- |
| Time for a second of speech | Work over the audio's length, pauses too. Lower is better | `rtf`, `cost_per_second` |
| "2.4x", speed | The other way round (2.4x is 0.42 s). Higher is better | the worker's `/health` `speed` |
| First sound | From the call until the first sentence's audio is made | `first_audio_s` |
| Start of a line, a token | The GPT's first call for a sentence; each call after it | `start_of_line_ms`, `token_ms` |
| Decoder | One call for each sentence | `decoder_ms`, `vits_ms` |
| Load | Until the graphs are loaded, or a device is picked | `load_ms` |
| Peak memory, the card's | The whole process; on the card, read ten times a second | `peak_rss_mb`, `peak_card_mb` |

The fields are `sovits-say --json`'s: `all` has every measured take, `warm_up` the first round, `lines` each line. A
spread is `{n, median, p95}`: the middle and 95 of 100. `/health` `speed` is speech made over time taken, smoothed
over the lines (`app/core/src/server/voice_worker.rs`).

## Where a line's time goes

| Stage | Code | It grows with | Field |
| :-- | :-- | :-- | :-- |
| Text to phonemes | `app/sovits/src/text` | the sentence's length; always the processor | `text_ms` |
| GPT, first call | `Fixed::first`, `Growing::call` | the clip's tokens and all phonemes | `prefill_ms` |
| GPT, each token | the loop in `Gpt::generate` | 25 tokens for a second of speech | `token_ms` |
| Decoder | `SovitsEngine::vocode` | the sentence's frames, about two a token | `decoder_ms` |
| 32 to 24 kHz, frames | `app/shell/src/sovits.rs`, `app/core/src/server/frames.rs` | the samples | none |
| Pipe | `bridge/src/pipe.rs` | once a line | its `overhead` test |

- In this tree a sentence plays only once all of it is made. So first sound is the first sentence's tokens times
  the token time, plus one decoder call. A long first sentence is the hard case (the last of the six lines).
- `first_audio_s` stops inside the engine. The server's text rules, the resample, the frames and the pipe come after.
  What a player waited is in `qwen.log` ("the first after N ms") and `bridge.log` ("first audio after ...").

## Measuring the voice

Build as CI does, from `app/`: `cargo build --release -p kafka_sovits --locked`. The release profile is small, not
fast (`opt-level = "s"`, `app/Cargo.toml`), and it is what ships. A debug build's times mean nothing.

```
<build>/sovits-say --model <folder> --provider directml --fp16 --bench 20 --json <out>/<build>-<round>.json \
    --lines app/sovits/tests/data/lines.txt      # on a processor: --provider cpu --int8 --threads 4
python tools/sovits_table.py "before 1=<out>/a-1.json" "after 1=<out>/b-1.json" "before 2=<out>/a-2.json" ...
```

- Run it for the build before and the build after in turn, two rounds of each or more. `<out>` is outside every
  checkout: `--json` and `--out` refuse a path inside one. The runtime is `--runtime <library>` or `ORT_DYLIB_PATH`.
- Round 0 says every line once and is the warm-up. `--bench N` says them N more times, round by round, and only
  those are measured. Without `--bench` the warm-up itself is measured, the first line after a load included.
- Takes: 20 for a claim (`docs/BETA_PLAN.md` section 7). CI runs `--bench 1`, one take of a line, which is rough.
  `--for S` ends the run after S seconds, warm-up included: then read `out_of_time`, `unfinished` and `all.takes`.
- The seed is 1234 unless `--seed` gives another, so a line's takes are the same tokens. Keep it on both sides.
- Name `--threads` on a processor: left out, ONNX Runtime takes its own count, and the worker takes 2 to 4.
  `--cache fixed|growing` sets the GPT's two layouts side by side on one device.
- Name the provider: `cpu`, `cuda` or `directml` (`directml-software` is what CI's runners have). `auto` takes the
  first device that loads the graphs, without a word. Then read `device` ("CPU", "CUDA", "DirectML", "DirectML in
  software"), `card`, `driver`, `fp16`, `int8` and `fixed_cache` in the report. With `--pick`, read `picked.way` and
  each `picked.refused[].why`; its test lines are inside `load_ms`.
- `tools/sovits_table.py "name=file" ...`: a column for each report. A dash is a number the report does not have.

## DirectML: a build is not speed

- DirectML builds its program again when an input's shape differs from the last call's, or the value of an input it
  reads in processor memory does (`docs/BETA_PLAN.md` section 6 "B1", read in ONNX Runtime 1.24.4). The operators
  that may not take a changing parameter are listed there and in `kafka-onnx-voice` ("Devices").
- Shapes known when a session is made move work from the first call to the load (ONNX Runtime's DirectML page).
  `session_with` sets the step graph's `room` that way, so that time is in `load_ms`: report it too. The start
  graph's phonemes are padded to a multiple of `PADDED` (128). In this tree the decoder is not padded: `vocode`
  gives it the sentence's own lengths, so a new length may be a build (`docs/R6_SOVITS_ONNX.md`, "Still built
  again"). `wip/speed-pipelines` pads it: see the section on that branch below.
- A build that happens once is not speed, and it is a player's wait. Keep it out of the time for a second of
  speech, and report `first_line_after_load_s`, `warm_up` and each line's `warm_up_first_audio_s` beside the middle.
  A build that comes back with every new length is paid by every line: it counts in both.
- The six lines are said in turn, so the decoder sees another length at nearly every call, in measured takes too.
  Say a line of one sentence alone, then in turn with the others: the builds are the difference in its `vits_ms`.
- Fixed lengths (buckets) trade builds for padding: a short sentence pays for the whole bucket. Measure short and
  long lines, and one at each bucket's edge. When padding is added, prove this before any number counts:
  - The greedy tokens are equal with and without it: `app/sovits/tests/parity.rs` holds the GPT's two layouts so.
    The audio is within that test's 5e-3, half precision within `FP16_DRIFT` and `FP16_AUDIO` of the export tool.
  - The mask is right: the padded part changes nothing and is not heard, and the audio is cut back to the
    sentence's own length. The GPT does it with `real` (the phonemes that count) and `hidden` (unused places).
  - A sentence over the longest bucket takes a longer one or is refused with a reason, never cut in silence. The
    export's `--verify` holds the new graph as it holds the step graph: no free shape, no changing parameter.

## Allocation in a loop

No crate under `app/` or `bridge/` has a counting allocator or a benchmark harness (looked for on 24 December). So
read the loop, then show the gain in `token_ms`. What ONNX Runtime allocates, only `peak_rss_mb` shows.

- Read for `Vec::new`, `vec!`, `to_vec`, `clone`, `collect`, `push`, `format!` and `Tensor::from_array` inside the
  loop. Today each token of `Fixed::next` makes a `hidden` vector as long as the room and four tensors, and binds
  them. `logits_of` copies the logits. With the recipe's settings `Sampler::sample` sorts two new vectors as long
  as the vocabulary. `Growing::call` makes a new binding, copies its inputs and binds every cache again.
- Bound once, in `Fixed::room_for`, and to stay so: the caches (two sets on a card, which change places, one on
  the processor), each step binding, and `logits` to processor memory. A reused buffer is written or masked again for
  each sentence: the start graph fills the first set, `first` sets `place` and `turn`, `hidden` hides the rest.
- Never carried from one sentence to the next: the sampler's state, `pace` and the tokens. The parity test says
  short, usual, long and short again, and a line after a stopped one, and wants the same tokens. Keep it passing.

## What each machine can show

| | It can show | It cannot |
| :-- | :-- | :-- |
| A Linux container | Parity; the processor; A against B in turn, in one sitting | A card, DirectML, graphics memory |
| A CI runner (`sovits.yml`) | The same, on Windows too; the right tokens from DirectML in software | Speed on a card |
| The owner's PC | A card, the game running, with and without a frame limit (`tools/sovits_speed_test.ps1`) | |

Runners differ from run to run, and a container's host is shared: one file took up to 1.8 times as long in one run
as in another (`docs/R6_SOVITS_ONNX.md`). Compare inside one job or one sitting, never one run with another.

## The limits (`docs/BETA_PLAN.md` section 7; proposals until gate A)

| | Passes | Fails |
| :-- | :-- | :-- |
| Idle | First sound in 1.0 s for ordinary sentences; 0.25 s for a second of speech; 2 GB on the card | |
| Game, no frame limit | First sound in 2.5 s for 95 of 100; the listening line under 4.0 s; 0.7 s for a second | |
| Any | | A warm line after 4.8 s; over 1.0 s for a second; slower than the processor; over 3 GB |

Also a fail: values that are not numbers, and a lost card that ends the server. The backup voice takes a line with no
sound after 4.8 s (`Timings::first_audio`, `app/core/src/server/timings.rs`). The bridge gives up at 6 s.

## The app and the bridge

- Start, idle and poll cost: the `measure:` lines of `app/shell/tests/lifecycle/lifecycle.ps1` (`app.yml`, the
  `windows` job). Quote the line from the run before the change and the one from the run after.
- The window's idle cost: `tools/app_window_check.ps1`, the middle of three idle stretches as a share of one core.
- The pipe: `cargo test --release --lib pipe::tests::overhead -- --ignored --nocapture` in `bridge/`, on Windows
  (`bridge.yml`). It prints the time of a run for TCP and for the kept pipe, and fails over 2 ms.

## Reporting

A small table: before, after, the takes, the middle and 95 of 100. Under it the machine (processor or card, driver),
the ONNX Runtime version, the precision, the layout, the threads and the date. Say "public voice" or "own voice": no
name, file or folder of a private voice, no path of a PC. End with what was not measured (`docs/R6_SOVITS_ONNX.md`).

## What `wip/speed-pipelines` changes (one commit on `main`, not merged)

Read in the branch's code on 24 December. Nothing of it was built or run here, and none of its speed numbers has
been reproduced outside the owner's PC: each is **as reported** until it is taken again as this skill says.

- **A padded decoder, on DirectML only.** `vocode_with` (`app/sovits/src/engine.rs`) pads `codes` to the next of
  `VITS_CODE_BUCKETS` (64, 128, 192, 256, 384, 512) by repeating the last token, and `phones` to
  `VITS_PHONE_BUCKETS` (128, 256) with id 0. The graph gets no mask and no length: its inputs are still `codes`,
  `phones`, `ge`, `noise` and `noise_scale`. The noise is drawn for the padded length. The audio is cut back to the
  sentence's own frames times `SAMPLES_PER_FRAME` (640). Over 512 tokens or 256 phonemes nothing is padded, and
  nothing is refused. So of the three proofs above only the cut is there, and no test compares padded audio with
  unpadded: the DirectML step of `sovits.yml` holds the tokens, which the decoder does not make.
- **Chunks.** `Settings::stream_chunk_tokens` is `None` by default. `app/shell/src/sovits.rs` sets `Some(24)` after
  `pick`, on every device, and so does `sovits-say --stream-chunks` (no value; its usage text does not list it).
  `say_piece_chunked` then decodes the first 24 tokens once `STREAM_RIGHT_CTX` (4) more are made, and each later
  chunk of `STREAM_NEXT_CHUNK` (48) the same way with `STREAM_LEFT_CTX` (6) tokens before it, and crossfades over
  `STREAM_FADE_SAMPLES` (640, 20 ms). A sentence under 28 tokens is made whole. So first sound is 28 tokens and one
  decoder call **[code]**, `first_audio_s` is the first chunk's, and `decoder_ms` and `vits_ms` add up several calls
  a sentence, each with up to 10 tokens of context and, on DirectML, its bucket's padding. The second chunk needs 48
  more tokens and a decoder call while the first one's second of sound plays, or the sentence has a gap
  **[estimate]**.
  Chunk `n` draws its noise from the seed plus 31 `n`: a chunked take is another take, not the same one sooner
  (`kafka-voice-listen`, suspects 6 and 7). Keep the flag off the baseline, and report `rtf` beside first sound.
- **`token_ms` is not like for like.** On `main` a token's clock starts at the top of the loop in `Gpt::generate`,
  so the sampler is in it. On the branch (`generate_with_callback`) it starts just before the graph's call: the
  sampler, the chunk's callback and its decoder call are outside. Between the two trees compare `rtf` and
  `first_audio_s`, not `token_ms`.
- **The loop still allocates.** `Fixed::next` fills `Room::hidden_buf` and clones it into a new tensor for every
  token, with the three `ints` tensors as before. `Fixed::first` binds the voice's tokens again only when their
  count changes (`Room::prompt_len`).
- **The decoder's warm-up is not reached on a card.** `warm_up` decodes zeros at the first bucket (two without
  chunks) on DirectML. Only `pick` calls it, and only for the processor: on a card `pick` says `say_warm_up` and a
  timed line, whole, before the app turns chunks on. Whether the first chunk's shape is built by then is not known.

## Not known yet

- Every number on a card, with the game running, or on an AMD or Intel card. The tree has none of its own.
- What a build costs on DirectML, and whether an earlier shape's program is kept. The check above is not yet run.
- Whether a padded decoder is faster for the short sentences players write, and what chunks do to first sound and
  to the time for a second of speech. Both are on the branch only: no number for them was taken in this tree.
- What the allocations of a token cost. Nobody has timed the loop here with and without them.

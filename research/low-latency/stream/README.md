# Bounded speech handoff

This is an in-process Rust experiment. The hybrid benchmark uses the same
worker and PCM conversion on both sides of its comparisons. The production
supervisor, voice worker, transport, phrase cache and bridge stay unchanged.

## Using the worker

- Load the model once and move it into the closure passed to
  `Worker::spawn`. Each call gets the line text and an `Output`. Return
  per-line measurements in `Ok` or a model failure in `Err`.
- Give `out.stop_flag()` to `Stop::watching` and check before each token.
  This flag indicates cancellation. Report model failures with `Err` so
  they reach the receiver.
  After stateful resampling to 24 kHz mono, call `out.send_f32(samples)`.
  An owned short PCM16 vector can instead move directly through `out.send`.
  A borrowed slice uses `out.send_slice`. Propagate delivery errors.
- Submit once per utterance. Drain `line.recv_timeout(remaining)` until
  `Event::Done`. A receive timeout allows another look. The caller owns
  the deadline and must cancel on expiry. In service the supervisor's
  first-audio limit is 4.8 s and the gap limit is 10 s. The bridge allows
  6 s to first audio. The offline benchmark measures slow lines too.
- Only the newest request is wanted in this experiment. Replacing or
  cancelling a line invalidates its queue and wakes a blocked sender.
  Dropping an older handle cannot cancel a newer line. Already returned
  samples belong to the caller, which must also discard its own stale audio.
- One producer sleeps on a condition variable while idle. At most one
  request waits behind a cancelling model call. Its flag has a fresh
  allocation, so an old callback can never address the successor's queue.
  Dropping the worker requests cancellation. `shutdown(timeout)` also waits
  for model teardown. A stuck native call can outlive the timeout, which is
  why the production process boundary and watchdog are still needed.

[code] The text limit is 8,192 UTF-8 bytes per request. Two queued frames
of 12,000 signed 16-bit samples hold at most 48,000 payload bytes, one
second at 24 kHz. This bound excludes a producer's working frame, caller
buffers, model memory, returned metrics and transport headers. After 10 s
on a full queue the default worker abandons that line. A queued partial
take cannot then be reported complete.

## When text is still arriving

Use `Worker::spawn_streaming` to allow both complete and incremental
requests. A regular `submit` always carries a complete string, even an
empty one. Calling `begin` on a regular worker returns `Error::Closed`
and leaves its active line alone.

1. Call `worker.begin()` once. Feed the resulting line with
   `line.push_bytes(chunk)` in order. Empty packets are harmless.
   Call `line.finish()` once for clean input EOF. On disconnect cancel or
   drop the line. Continue draining PCM while text arrives.
2. In the callback, `out.streaming()` distinguishes incremental input.
   Its initial string is empty. Read `out.next_bytes(timeout)` until
   `Ok(None)`. Each `Ok(Some(bytes))` combines every unread packet and
   can end partway through a UTF-8 character. An input timeout permits a
   retry. Respect the request deadline and propagate terminal errors.
3. Feed each batch to `Phrases::push_bytes` and render each stable phrase
   immediately. At EOF render the remainder from `Phrases::finish`.
   A callback returning success before reading EOF produces a model
   error. A callback returning an error keeps its original reason.
   Both close input, even while previously queued PCM is being drained.

[code] One allocation holds up to 8,192 input bytes for the entire line,
including bytes already read. Validation checks new bytes and up to
three bytes of an incomplete character. Each read copies its batch once
into the renderer's own vector. Writers never wait for PCM space or a
model call. Invalid UTF-8, a truncated character at EOF or a byte over
the limit cancels the active request and discards its queued PCM.
The writer gets the specific error. Other readers see cancellation.
Further writes after successful finish return `Error::Closed`.
See the [input tests](tests/input.rs) and the
[early phrase example](tests/phrases.rs). The transport timings below
use complete submissions and predate incremental worker input.

`Phrases::prepare` applies the existing supervisor cleanup, shared lexicon
and voice lexicon to a full chat line. Unresolved markup or multi-word
rules must stay together. A stream that already supplies clean text can
start directly with `Phrases::push` or `push_bytes`. These accept text or
fragments of UTF-8 and return only the stable phrases. Feed each to the
model in the **same** rendering call, then call `finish` once. On a text
error, cancel the line.

The default waits for a stop, whitespace and the start of the next word.
It holds decimals and common English titles and spells dotted initials
together. It reuses the worker's punctuation, initial spelling and
long-sentence rules. The title and initial exceptions are heuristic and
can join two sentences. Across the 27 shared voice cases the intentional
difference is the dotted-initials case. `with_clauses(24)` also accepts
commas and semicolons after 24 characters and keeps a comma for the next
model call. That can change pitch and pauses. **Not heard.** Compare the
same seed, voice and speed with this option off and on for lines 4 and 6,
especially pauses around the first comma and the following word.

[code] How many cleaned input bytes are needed to start the first model
call, feeding one byte at a time on the six repository lines. A full
length means the end signal was needed. The test fixes these points.
The current game supplies complete requests, so this table describes
only prefix availability.

| One-based line | Full | Sentences | Optional clauses |
| ---: | ---: | ---: | ---: |
| 1 | 54 | 27 | 27 |
| 2 | 61 | 23 | 23 |
| 3 | 59 | 59 | 59 |
| 4 | 70 | 70 | 49 |
| 5 | 33 | 9 | 9 |
| 6 | 206 | 114 | 38 |

## Boundaries with the shipping implementation

| Area | What this experiment checks or leaves to the application |
| --- | --- |
| Text | `server/tests/voice_vectors.json` and `app/core/src/server/textnorm.rs` supply the shared cases and rules. Keep the production caller's lexicons and rate settings. |
| Samples | Uses `frames::pcm16`, `SAMPLE_RATE` and `MAX_FRAME_SAMPLES` from core. Tests compare complete framed bytes, clipping, NaNs, partial last frames and silence. A successful completion maps to one zero length. No model or transport failure maps to success. |
| Failure | As in `voice_worker.rs` and `bridge/src/client.rs`, before audio the backup may take over, after audio the line stops. No replay. This crate only signals the outcome. |
| Scheduling | In the app the voice serializes requests and a cache hit can run concurrently. Supersession here is deliberately opt-in. No cache is used. Different phrase cuts would require a distinct cache identity. |
| Cancellation | Tests fill the queue and replace the line from four concurrent submitters. No later token of the cancelled script runs, and all 1,001 stale handles reject reads. One non-cooperative model call can still delay the next line. |
| Process and network | No child process, service port, mapping, key, HTTP route or installer change. Existing worker restart, backup, SAPI and game tests still apply before any integration. This measurement does not decide the T3 shared-memory gate. |

[code] The nested queue test also puts a 24-token channel ahead of the PCM
queue, as in the hybrid pipeline. With both full, replacing the line wakes
the PCM sender. Its error drops the token receiver, releasing the blocked
token producer before the scoped join. This verifies the handoff with a
synthetic producer. A graph that has already started has to return before
its thread can process the stop.

[measured] A separate Linux check fed the real bridge `FrameParser` the
worker events encoded by core's `frames::frames`, appending `END` on
success. The bytes matched framing the entire payload at once. All 120
parses produced exactly the input, including a clean end and no corruption.
To repeat, use sample counts 0, 1, 2, 959, 960, 961, 11,999, 12,000,
12,001, 23,040, 120,000 and 360,000. Use `(53 * i + 11) as i16` from
index zero. Split each resulting body into packets of 1, 2, 3, 4, 5, 13,
1,023, 24,000 or 65,536 bytes and also feed it whole. The check used an
external harness to avoid adding a bridge dependency to this workspace.

## Reproduce the transport experiment

Run these commands from `research/low-latency` with the build target outside the checkout.

```sh
cargo test --locked -p koaxia_stream --all-targets
cargo clippy --locked -p koaxia_stream --all-targets -- -D warnings
cargo run --release --locked -p koaxia_stream --example handoff
```

All variants use one warm model-free thread per shape and the same
deterministic float samples. The consumer checks every resulting PCM16
sample. Copy converts the incoming block and copies each outbound frame.
Move hands off a block that fits, otherwise it splits and copies. Fuse
converts directly into each bounded frame. JSON includes a separate
summary per block of takes. One warm-up per mode is excluded, then two
rounds of copy, move, fuse, 100 takes per mode per round. Quantiles use
nearest rank. The first interval begins before request submission and
ends when the first frame reaches the receiver. Completion includes the
sample checks. There is no model, playback delay or IPC in these timings.

## What the receiver measured

[measured] On 26 December 2026 the Linux cloud worker ran Rust 1.101.0
on an AMD EPYC 9V74 host with a four-core CPU quota. The release build
used size optimization and LTO. Other experiments paused for this run.
All 4,200 timed handoffs passed the sample comparison. Peak process RSS
was 3,168 KiB across all variants, including fixtures and the results.
This single high-water mark cannot establish a memory difference.

[measured] Each cell gives **p50 / p95 in microseconds** across 200
takes. The block is what the simulated producer delivers at once. An
outgoing frame is capped at 500 ms.

| Audio s | Block ms | First copy | First move | First fuse | Complete copy | Complete move | Complete fuse |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 40 | 18.2 / 21.7 | 18.1 / 30.8 | 18.2 / 26.8 | 114.2 / 159.9 | 124.8 / 194.4 | 120.5 / 170.4 |
| 5 | 40 | 18.1 / 25.3 | 18.6 / 31.6 | 18.4 / 26.4 | 594.1 / 1338.7 | 567.5 / 691.0 | 566.8 / 699.2 |
| 15 | 40 | 18.9 / 50.9 | 18.4 / 31.3 | 18.6 / 32.0 | 1715.7 / 4915.0 | 1705.0 / 3146.4 | 1673.9 / 5239.3 |
| 5 | 10 | 17.5 / 37.4 | 16.9 / 27.5 | 17.6 / 28.6 | 4327.9 / 7139.9 | 3843.3 / 4785.8 | 4430.4 / 4754.2 |
| 5 | 500 | 33.8 / 50.1 | 33.4 / 36.9 | 33.3 / 49.3 | 231.2 / 270.5 | 226.3 / 258.3 | 226.3 / 258.0 |
| 5 | 960 | 48.1 / 66.6 | 48.4 / 58.9 | 33.3 / 35.7 | 208.8 / 253.2 | 209.5 / 245.2 | 231.5 / 262.9 |
| 5 | 5000 | 105.0 / 171.6 | 114.7 / 200.1 | 33.0 / 50.1 | 145.9 / 268.1 | 168.6 / 268.3 | 224.8 / 258.6 |

[measured] For the single 5 s input block, conversion per frame delivered
earlier in both rounds. First-frame medians were 104.9 and 105.1 µs for
copy, 23.1 and 33.5 µs for fuse. Completion was mixed. The corresponding
medians were 145.9 and 145.7 µs for copy, 139.7 and 226.4 µs for fuse.
For 40 ms blocks the first-frame differences were within run-to-run
variation. Very small blocks added substantial scheduling cost. The
benchmark gives no evidence that moving short vectors alone materially
accelerates speech.

[measured] A separate 1,000 replacements of a line with a full PCM
queue all delivered only the new samples. From submission to receiving
the new 960-sample frame, p50 was 17.3 µs, p95 24.0 µs, p99 80.9 µs and
maximum 324.6 µs. This excludes waiting for a model call to finish.

Use direct conversion for large float blocks to bound temporary PCM16
storage and expose the first frame early. Avoid splitting an already
short block into many tiny sends. The sub-millisecond savings here are
too small to explain a substantial change in time to speech. Measure
the acoustic pipeline and real player separately.

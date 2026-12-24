---
name: kafka-voice-worker
description: The contract between Koaxia TTS's server and the processes that speak for it (the voice worker and the backup voice), that is command line, requests, sound frames, deadlines, loading, resting and restarts. Use before writing or changing anything that makes the server start, stop, ask or replace a voice, in Rust or Python.
---

# A process that speaks for the server

The server (`app/core/src/server/`, or `server/kafkatts/supervisor.py`) never makes sound itself. It asks a child
process, watches it, and lets the backup voice say a line when that child is late. This is what the child has to do. The
code to compare with: `server/kafkatts/httpd.py` and `voice_worker.rs` (the worker's side, in Python and Rust),
`worker.rs` and `supervisor.rs` (the server's side). What both sides of a line share is in `frames.rs`.

In Rust the voice is behind the trait `Voice` in `voice_worker.rs`, so `app/core` never sees ONNX Runtime. `hum` is the
stub: `kafka_supervisor --voice-worker` speaks with it, and so does the exe in a `test-hooks` build. Which program a
model starts is decided in one place, `cli::replace_worker_model_args`.

## Being started

- Read the options by name; the last one of a name wins. `--port <n> --parent-pid <n>` come at the end, but the order of
  the others changes when the player changes a voice setting. Accept and ignore options meant for another model.
- `KAFKA_TTS_WORKER_KEY` is in the environment only with the pipe. Take it out before any thread or child starts.
- Standard output and errors go to `qwen_console.log`. Nothing is read from them: being ready is told by `GET /health`
  only.
- Open the port and answer `/health` before loading. Load on another thread. The server asks every second, waits two,
  and ends a child that has not answered for 90 s.
- Look every 2 s whether the parent is still there (or wait on its handle, as the Rust one does on Windows); end with
  code 3 when it is not.

## Requests

The Rust server sends three. All are HTTP/1.1 to 127.0.0.1, one for each connection, with `X-Kafka-Key` when there is a
key.

| Request | Answer |
| :-- | :-- |
| `GET /health` | JSON: `state` (`loading`, `ready`, `idle`, `error`), `error`, `backend`, `sample_rate`, `loading_s`, `last_load_s`, `speed`, `lines`, `cached_lines`, `cache_hits`, `consistency`, `seed`, `idle_unload_minutes` |
| `POST /speak` `{"text","rate","clean"}` | 200 and sound, as below. 503 when not ready; anything but 200 means the backup voice says the line |
| `POST /voice-settings` `{"idle_unload_minutes"}` | the settings |

- The guard comes first (`guard::refusal`), then the key, compared in constant time: 403.
- `error` means "did not load". A voice that works on the processor because the card failed is `ready`. The device goes
  into `backend` in brackets. The reason belongs in `worker.status`, which the child cannot write: the server makes
  `worker` (`pid`, `starts`) itself and replaces the child's. So the child sends `device_reason`, only when there is
  one, and `Worker::health` in `worker.rs` moves it to `worker.status`: it is no key of the public `/health`.
- The words "trying again at HH:MM" and "starting it again in" tell the installer that an error is not final. Keep them.
- The server shows the child's last answer, up to a second old: its counts and state lag behind a line.
- No key of `/health` is renamed, and `qwen` in `voice`, `lines_by_voice` and `X-Kafka-Voice` means "the main voice",
  whichever it is.

## Sound

`u32` little-endian byte count, then that many bytes of 16-bit mono at 24 kHz. A count of 0 ends the line.

- Between 2 and 24,000 bytes in a frame, always an even number, never an empty frame before the end.
- The line comes cleaned, and at her own pace. The worker adds what belongs to its voice: in Rust its own word list
  (`lexicon.txt` in the voice's folder), then letters spelled out, plain punctuation and one sentence at a time
  (`textnorm::for_own_voice`). A voice makes the pause after a sentence itself.
- `rate` is WoW's speed, -10 to 10: 0.4 to 2.5 times the pace at the same pitch (`stretch.rs`). Python and Rust are held
  to the same text and sound by `server/tests/voice_vectors.json`.
- A line said before plays from `phrase_cache` (memory, and a folder next to the logs that Python uses too), also while
  another line is being made. In Rust its key is the text as the voice gets it, `rate`, and `Voice::identity`: the model
  file that runs, the voice's settings, and what is in its files. Whatever else changes the sound goes in there.
  A line that did not end by itself (`Spoken::Cut`), or that nobody wanted any more, is not kept.
- **Nothing to say** (no word in the line): only the end frame. The line counts as said.
- **Failed before the first sound:** close without a frame, also after a 200. The backup voice then says the line.
- **Failed after the first sound:** close without the end frame. The line stops there. Nobody says it again.

## Time

| | |
| :-- | :-- |
| 4.8 s | no sound yet: the backup voice takes the line, and it counts as slow. Three slow lines in a row end the worker |
| 10 s | a gap in the middle of a line breaks it |
| 6 s | the bridge gives up, whoever was speaking |
| 0.25 s | how often the server looks whether WoW has hung up. It then closes the connection: notice it at the next token and stop |

One line at a time. A line that nobody wants any more must stop at once, or it makes the next ones late; one that was
hung up while it waited its turn is never begun.

## Loading, failing, resting

- `ready` only after a real warm-up line on the device that will be used.
- `restarts.txt` (tries, time, logon session) is written as a load starts and removed when it worked. Tries of the last
  hour, in this logon session and since this boot, make the next worker wait: 2 minutes, doubling, up to 30. A new logon
  or a restart of the PC forgets them. Python and Rust workers share the file, so its format stays (`load_tries.rs`).
- Picking another model removes the record: its tries were the old model's (the Rust server; the Python one keeps it).
- A failed load: say so in `/health`, end 15 s later with code 3.
- After the rest time without a line: say `idle`. The server then ends the process and starts it again for the next
  line, but not within 30 s of a line, because it trusts that the line woke it. So a `/speak` that comes to an `idle`
  worker has to be served: the Rust one still has its voice, turns `ready` and says it. The Python one has dropped the
  model: 503, and it **must start the load**.
- The first line after a rest waits for a voice that the exe speaks itself, when its last load and the slowest first
  sound of its last 8 lines fit in the 4.8 s (`Worker::back_before`, as measured by this server). Else, and as soon as
  that no longer fits, the backup voice says it, and the next lines do not wait for that load. A line that waited is never counted as slow.
- Rest time, when nobody chose one (`--idle-unload-minutes`, else `voice-settings.json`): 10 minutes for Qwen and for
  SoVITS on a card, never for SoVITS on the processor. But 10 minutes there too when a card of this PC was tried and
  refused (`Voice::card_refused`): a game had filled it, and only the next load tries it again. Only the worker knows
  which it is, so it reports the time.
- `speed` begins with the test line of the load (`Voice::speed`) and goes on with her lines. Kafka Doctor and the
  installers call less than 1.3 too slow, and they may ask before she has said a line.
- A driver that never answers cannot be left from inside. The watch ends the process, code 3, when a load takes 20
  minutes or when a line is still being said 30 s after nobody wants it. It counts its own looks, every 15 s, and not the
  time, so a sleeping PC runs into neither.
- Codes: 0 a normal end, 2 bad options or no port, 3 "start me again fresh".
- The server ends a child without warning. Any file must survive that: write a new one, then swap it in.

## The engine behind the Rust worker

`app/shell/src/sovits.rs` is the one place that knows both `kafka_sovits` and the server; `app/core` never links ONNX
Runtime. `kafka_sovits::pick` tries DirectML, then the processor, each with test lines. `onnxruntime.dll` comes from
beside the exe by its full path: Windows has one of its own in System32, of another version. On a card the process gets
above-normal priority. On the processor it sets the normal one, or it would take over a lower one from the app that
starts with Windows, and takes a quarter of the logical cores (2 to 4). Raise `SOUND` there when a change to the engine
changes how a voice sounds, or old lines play from the cache.

## The backup voice is asked another way

It has no port, no key and no `/health`; requests, `restarts.txt` and resting above are the voice worker's only.
`piper.rs` starts it with `--piper <voice.onnx>` and talks over stdin and stdout; its errors go to `piper_console.log`.
The protocol is in `server/kafkatts/piper_proc.py`:

- **Out:** messages, each a `u32` little-endian length and that many bytes. The first, within 180 s, is `{"state":
  "ready"}` after a warm-up line, or `{"state": "error", "error": "..."}`.
- **In:** one JSON object a line. `{"id": n, "text": "...", "speed": 1.0, "hurry": false}` asks for a line; `{"cancel":
  n}` stops it between two sentences.
- **For every line:** its sound frames as above, a zero length, then one JSON message: `{"ok": true, "samples": n}`,
  `{"ok": false, "cancelled": true}` or `{"ok": false, "error": "..."}`. A failed or cancelled line gets the zero length
  and the message too. A closed pipe means that the process died.
- A line may take 60 s, and the next one waits behind it. So never wait without a limit for anything of your own.
- Nothing else may write to stdout. It ends when stdin closes.

## Being known

A new mode of the exe, or a new helper program, has to be known to `launch::is_server_process`, the installer's
`rules::role`, `app/core/src/win/install/procs.rs` and `install/common.ps1`. An unknown first argument counts as the
open app. An update then asks the player to close it, or misses it and finds its files locked.

## Tests that pin this

`server/tests/test_httpd.py` (the Python worker), `app/core/src/server/voice_worker/tests.rs` (its cases for the Rust
one), `test_voice_worker.py` (the Rust one under the real server), `bridge/tests/sapi_sovits.ps1` (SAPI to SoVITS and back,
on Windows), `test_supervisor.py` and `supervisors.py` (both
servers), `test_pipe.py`, `fake_worker.py` (a child that misbehaves on purpose), `switch_vectors.txt` (which server and
transport). A new kind of child has to pass the same cases.

The Python tests skip the Rust server when it is not built. From `app/`:
`cargo build -p kafka_app_core --locked --features test-hooks --bin kafka_supervisor`. Then run them with
`KAFKA_TTS_REQUIRE_RUST=1`, which makes a missing server a failure and not a skip (`server/tests/supervisors.py`).

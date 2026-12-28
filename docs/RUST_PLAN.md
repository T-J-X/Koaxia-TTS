# Rust-first plan and the PowerShell question

Decision doc, written on 2026-12-11. It recommends; it does not survey.

**Status (2026-12-22).** Phases 1 and 2 shipped: the one app in 0.12.3, the Rust app in 0.13.0 (now Koaxia TTS). The
named pipe (section 3), the server in Rust, the installer in the exe and LuxTTS on ONNX (section 5) are built, each
behind a switch or not used yet. What is left is in `ALPHA_TODO.md`. "Today" below means December 11.

Every number is tagged:

- **[measured]**: timed on a real PC (numbers carried over from earlier logs).
- **[code]**: read from the code as it is on this branch.
- **[estimate]**: worked out or expected, not yet timed. Time it before building on it.

## 1. PowerShell 5.1 vs 7.x

The newest PowerShell is 7.x, which runs on .NET and on several operating systems. True Kafka TTS uses
**Windows PowerShell 5.1**, which runs on .NET Framework 4.x.

Why 5.1 today:

- It ships with every Windows 10 and 11. 7.x does not, so the one-line installer
  (`irm .../get-kafka.ps1 | iex`) cannot assume it. On a stock PC, typing "PowerShell" in the Start menu
  opens 5.1.
- WPF windows (installer, download screen, the True Kafka TTS window) work in both. Moving to 7.x fixes
  nothing the user can see.
- Per-PC Authenticode signing of the scripts works the same in both.

What 5.1 costs us [code]:

- `.ps1` files must stay pure ASCII. 5.1 reads a BOM-less file in the ANSI code page, and `irm | iex`
  breaks on a BOM.
- Quirks need workarounds, for example `ConvertFrom-Json` returning an array as one object
  (`Select-KitUpdate` in `common.ps1`).
- Process identity: every window is a `powershell.exe`. Task Manager shows "Windows PowerShell", not
  "True Kafka TTS". `Get-VoiceStudioProcesses` has to find the app window (`helper-ui.ps1`) by command
  line, and single instance needs a named mutex we manage ourselves.

**Decision:** stay on 5.1 for as long as PowerShell is used at all. Do not move to 7.x: it would add an
install step and fix none of the problems above. When PowerShell goes, replace it with the Rust app
(section 2, phase 2). Keep PowerShell only for the installer and the one-liner, where "built into
Windows" is the whole point.

## 2. One app, ending in Rust

True Kafka TTS is **one app with its tray built in**, like Steam: one process, closing the window hides it
to the tray, and Exit/Quit lives in the tray menu. The plan gets there in three phases, and the app ends
up in Rust.

Where it starts [code]: `helper-ui.ps1` (the WPF window) and `kafka_tray.py` (a pystray tray, which runs
Windows checks through `tray-helper.ps1`) are separate programs. They have separate mutexes and logon
tasks. The supervisor and the worker run as `pythonw.exe`, each behind a 0.6 MB venv launcher stub, so
Task Manager lists four entries.

### Phase 1: the WPF app becomes the one app (being built now)

- `helper-ui.ps1` becomes the single app, with its own Windows tray icon. There is one mutex for the whole
  app and one logon task, which starts the app hidden in the tray.
- The separate Python tray process (`kafka_tray.py`, with `tray-helper.ps1`) is retired.
- The app starts the server on the **base interpreter**, with no venv launcher stub in front. Each
  process then shows up once in Task Manager.
- **Quit** stops the server, the worker and Piper, and leaves `app-quit.flag`. While that flag exists,
  nothing starts the server again (logon task, bridge wake-up). Opening the app again removes the flag
  and starts the server.

### Phase 2: the app in Rust (recommended next)

- **Rust host** (`True Kafka TTS.exe`). It owns:
  - the tray icon and its menu,
  - single instance,
  - starting, stopping and supervising the Python model worker and Piper (in a Job Object with
    `KILL_ON_JOB_CLOSE`, so a crash cannot leave orphans),
  - the updater,
  - the transport to the bridge (section 3).
- **UI: a WebView2 page via Tauri 2.** Tauri 2 provides the tray, single instance and updater, and WebView2
  ships with Windows 10 and 11. The look is the reason:
  - Glass, blur, parallax, hero art and the animated threads are ordinary HTML/CSS.
    `install/tutorial.html` already has that style.
  - In pure-Rust toolkits (egui, Slint, iced) the same look means writing our own blur, compositing and
    animation code.
- Python is kept only for the model worker (torch plus faster-qwen3-tts CUDA graphs; nothing else runs
  Qwen this fast). The host first starts `supervisor.py` as it is, then takes its routes over one at a
  time, keeping the same paths and JSON.
- Tray menu: Tauri's tray uses the native Win32 menu, so keep the `SetForegroundWindow`-before-popup fix
  for the hover highlight. (As built, the menu is a window of the app's own.)
- Watch out: Piper's phonemizer is espeak-ng, which is GPL-3.0. Keep it in its own process or DLL, never
  linked into the exe.

**Carries over unchanged from phase 1 to phase 2:**

- The server HTTP API: `/speak`, `/health`, `/models`, `/model`, `/model/delete`, `/hardware`, `/hf/search`,
  `/hf/download`, `/hf/cancel`, `/hf/status`, `/unload`, `/voice-settings`.
- The quit flag (`app-quit.flag`) and what it means.
- The single logon task, which starts the app hidden in the tray.
- The version rules (`docs/VERSIONING.md`).
- The installer steps: signing, SAPI registration, venv, model copy.

**Replaced:**

- The `helper-ui.ps1` window and its tray code.
- `tray-helper.ps1`.
- `kafka_tray.py` (already retired in phase 1).

### Phase 3: ONNX models in-process via `ort`

- LuxTTS-class and Piper-class models run inside the Rust app with no Python.
- Python becomes an optional download for Qwen only, and the kit shrinks by gigabytes.
- This depends on an ONNX export of LuxTTS (section 5).

Not recommended: PowerShell 7 (section 1), or a .NET rewrite of the WPF window. Either one is a second
rewrite before the Rust app.

## 3. Transport

Today [code], every line makes **two** fresh TCP connections:

1. Bridge to supervisor. `bridge/src/client.rs` does a connect, an HTTP/1.1 `POST /speak` with
   `Connection: close`, and starts a reader thread, then reads length-prefixed 16-bit PCM frames
   (`u32` byte count, 0 ends the line).
2. Supervisor to worker. `supervisor.py` `_relay` opens a second localhost connection to the worker's
   random port and relays its frames byte for byte.

Measured overhead of the whole path is **3 to 6 ms** per line [measured]. Line latency is measured in
hundreds of milliseconds to seconds (section 4), so the protocol is not where the time goes.

Recommendation:

- Replace both hops with a **Windows named pipe** (`\\.\pipe\KafkaTTS`). Keep the frame format exactly
  as it is: same `u32` length prefix, same 0 frame to end the line, hang up to skip. The parser
  (`FrameParser`) and its tests stay.
- The bridge keeps one pipe open per WoW process instead of connecting per line. Connection setup and the
  per-line thread spawn go away. Expected under 0.5 ms per line [estimate].
- **Do not build a shared-memory PCM ring buffer.** Audio is 48 KB/s. The ring buffer only wins when
  frames are tiny and many, and here they are neither. Keep it as a note in case profiling ever says
  otherwise.
- Do this in phase 2 (section 2), when the Rust host owns the bridge side, not before. Changing the
  Python supervisor to pipes is throw-away work.

The pipe also closes a security gap for good, which is the real reason to do it:

- Up to Alpha 0.12.2 the supervisor's JSON routes sent `Access-Control-Allow-Origin: *` and read any
  body as JSON. Any web page open in a browser could send a "simple" cross-origin POST to
  `127.0.0.1:41729`, for example `/model`, `/model/delete`, `/hf/download`, `/unload` or `/speak`.
- The stop-gap is in Python now (`server/kafkatts/guard.py`, used by the supervisor and the worker):
  the Host must be a loopback name (no DNS rebinding), a browser may only read `/health` and gets
  only the fields the Setup Guide shows, and a POST body must be `application/json`.
- A loopback TCP port is still open to every local process. A pipe with an ACL for the signed-in
  user closes that too.

### The ring, asked again (2026-12-24, task T3)

[code] A shared-memory ring for the sound (`KafkaShm`, `shm.rs`) came from the owner's PC on the branch
`wip/speed-pipelines`. It targets the server to voice worker link (`Supervisor::relay` to `Service::speak`).
The Windows benchmark in #176 compares the prototype with the two paths measured in #172. Only that
benchmark uses the prototype.

**The gate, written before anything was measured.** The ring is finished only if that link, as it is on `main`,
costs a line more than one of these. Below all three, T3 is closed and the ring is not merged.

| | What is timed | The ring goes on above |
| :-- | :-- | :-- |
| First sound | From the server asking the worker until the line's first sound is in the server's hands, with a voice that takes no time. 95 of 100 lines | 10 ms |
| A stall | From the voice handing over a piece of sound until the server holds it, with pieces coming as a card makes them. 99 of 100 pieces | 20 ms |
| Processor | Both ends together, for each second of speech | 10 ms, which is 1% of one core while she speaks |

- The line: 5 s of speech, which is 240 KB. Handed over whole (as `main` does for a sentence), in pieces of 24 tokens
  (0.96 s, as the speed work on that branch does) and of one token (40 ms: "tiny and many", the one case this section
  names). A line of 1 s and one of 15 s beside it.
- Why 10 ms: the fastest first sound reported from the owner's card is 0.16 s, and takes of one line differ by more
  than 6% of that. It is 1% of the 1.0 s that `BETA_PLAN.md` section 7 asks for, and 0.2% of the 4.8 s after which
  the backup voice takes a line. A gain under it is not heard and cannot be shown.
- Why 20 ms: a piece is heard late only when it comes after the piece before it has been played. A voice that makes a
  second of speech in 0.13 s is most of a second ahead. 20 ms is half of one token's sound.
- The ring is not free, and its own cost counts against it: memory mapped in both processes, a mapping and two events
  with names and a descriptor at every start of the worker, a wake through the scheduler for every piece as a
  connection has, and a second way for the sound beside HTTP, which stays for `/health`, the settings, the Python
  workers and the engines added by hand. So the best a ring can do is measured in the same sitting: one writer and
  one reader over plain memory in one process, woken as an event wakes. A real ring is never faster than that.
- Where: a Linux container, the release profile, both ends over a real port of 127.0.0.1, turn by turn. The owner's PC
  is where a number counts (`docs/TASKS.md`), so the result also says how many times under the gate it is.

**What was measured (2026-12-24).** `link_overhead` in `app/core/src/server/voice_worker/tests/link.rs`, the release
profile, 1,110 lines a sitting through today's link, the same lines through a ring at its best, and on Windows through
`KafkaShm` as it was pushed (made to compile; both ends in one process). [measured]

| | Gate | Linux container, 3 sittings | Windows CI runner, 3 runs |
| :-- | :-- | :-- | :-- |
| First sound, the worst shape, 95 of 100 | 10 ms | 1.9 to 2.3 ms | 15.1, 16.4 and 27.0 ms: **above** |
| First sound, all lines: middle / 95 of 100 / 99 of 100 / longest | | 0.39 / 1.29 / 1.64 / 2.87 ms | 1.1 to 1.4 / 2.1 to 3.8 / 15 to 21 / 27 to 30 ms |
| A piece, the worst shape, 99 of 100 | 20 ms | 2.6 to 4.1 ms | 2.2 to 5.0 ms (14.4 ms once, a 15 s line handed over whole) |
| Processor for a second of speech, the worst shape | 10 ms | 3.8 to 4.1 ms | 3.9 to 5.1 ms |
| A ring at its best: first sound, 95 of 100 | | 0.04 to 0.25 ms (0.7 ms for 15 s whole) | 0.001 to 0.28 ms |
| `KafkaShm` as pushed: first sound, 95 of 100 | | not built there | 0.02 to 0.6 ms |

- Moving the sound is under the gate on both. On Linux the whole link is 4 to 5 times under it, and the most a ring
  could give a 5 s line is about 1 ms.
- What is over the gate on the Windows runner is not the sound. Of 55 slow lines (first sound after more than 5 ms)
  that two runs printed stage by stage, 53 spent it finding out which program holds the port (`peer_is_mine`, asked
  of every line): 11 to 26 ms in bursts, against 0.5 ms on a middle line. After that check, asking and the first
  sound took under 1.5 ms on 46 of the 55. The other two lost theirs after the check (one waited 7 ms for the voice's
  side to take the request).
- `KafkaShm` in the same run (51643974680): the mapping and its two events made in 1.7 ms and opened in 0.014 ms, a
  piece 0.02 to 0.7 ms for 99 of 100, processor 0 to 1.6 ms for a second of speech, no line called done early. Its
  own test fails on Windows (run 51642285543: a wake left by "room in the ring" ends the one wait for the next
  line), so that test is ignored on `main`, and nothing a player runs uses the file.
- **At that point, not decided.** A ring is faster than today's link on Windows only by what the check of every line costs,
  and a connection that is kept, or one check for each start of the worker, would save the same without a second way
  for the sound [estimate, not measured]. Work left by that measurement, in `docs/TASKS.md` T3: time the check apart from the sound in
  the test (its step in `app.yml` fails on a Windows run whose burst lands in one shape), and take the numbers on
  the owner's PC with T1's pieces on.

### Keeping the checked worker socket (2026-12-26)

[as reported] On 24 and 25 December 2026 the Windows runners for [#172][old-link] and [#174][win-link]
reported worst first-sound p95 values of 15.137 ms and 21.107 ms. Every logged line over 10 ms spent over
10 ms between connecting and finishing the Windows peer check (34 lines on #172 and 111 on #174, including
warm-ups). The same gate passed at 2.731 ms on [#176][win-ring]. The one-call TCP table experiment at
`5298502` still saw individual lines over 20 ms. Those intervals include time off the CPU. The logs cannot
pin the delay on one Windows call.

[code] The supervisor now keeps one idle socket for a keyed Rust voice worker. Each **new connection**
must still pass the Windows owner check before any key or text is written. Every request still goes through
the worker's guard and key check. The private link uses HTTP/1.1 with `X-Kafka-Relay: 1` and ends a line
at the zero-length PCM frame. A complete, clean answer can return its socket for reuse for less than 15 s.
The worker gives the next request 30 s to start. A concurrent line gets its own connection. If the reader
has already seen EOF or an error, the next line starts on a fresh socket. A close during a send follows
the usual pre-audio fallback. No request is replayed. A cancellation or worker change retires the affected
link. The public API, Python workers, fallback deadlines, PCM format and ring benchmark stay as they were.

[code] At normal speed, samples go directly to PCM conversion. The first frame can leave before the rest of a
long sentence is converted. The writer takes ownership of each batch of frames. A queue of four lets a slow
disk finish saving phrases after a line ends. When full, the extra phrase stays in the memory cache only.

[measured] On 26 December 2026, Linux x86-64, AMD EPYC 9V74, one logical CPU, Rust 1.101.0 release
profile, real loopback and a scripted voice in the same process. No model, GPU or audio playback. The
five unpaced shapes from `link_overhead` used 900 distinct uncached lines per run. A scratch comparison
alternated the two builds, adding a third pass in the last eight pairs with a fresh socket on every line
to measure the connection cost after idle. The table gives the median of each run's percentiles.

| Worker link | Runs | First sound p50 | First sound p95 |
| :-- | --: | --: | --: |
| Before (`24daaa2`) | 10 | 0.562 ms | 1.834 ms |
| Checked socket reused | 10 | 0.383 ms | 0.925 ms |
| New socket every time, same new code | 8 | 0.568 ms | 1.378 ms |

Both percentiles improved in eight of the ten pairs. The fresh-connection median was close to the old
one. On Windows the first request and the first after a long pause still pay for the owner check.

[measured] The full `link_overhead` runs included paced pieces. Both reused the socket for 1,109 of 1,110
measured lines. **Neither run passed the gate.** The limits apply to the worst workload in each column.

| Linux CPU affinity | Overall first p95 | Worst first p95 | Worst piece p99 | Worst CPU per second of speech |
| :-- | --: | --: | --: | --: |
| One logical CPU | 1.551 ms | 12.456 ms | 21.847 ms | 6.500 ms |
| Two logical CPUs | 2.402 ms | 18.499 ms | 92.756 ms | 12.375 ms |

Other jobs ran on the host. The container recorded throttling in the first run and very little in the
second. On two CPUs the same 15 s whole-line workload went from 20.227 ms to 1.334 ms first-sound p95
between rounds. All measured lines over 10 ms in that run used an existing socket. The source of the
remaining delay is unresolved. Repeat on the owner's PC with chunks enabled before closing T3.
From `app/`, run
`cargo test --release -p kafka_app_core --locked --lib link_overhead -- --ignored --nocapture`.

[measured] On 26 December two hosted Windows x64 MSVC jobs ran the same release-profile check
with a scripted voice, 1,110 measured lines on each transport. Both checked worker links stayed within
all three limits. Each cell under a limit gives the worst shape for that measure. The line and piece
columns can describe different shapes.

| Windows check | Overall first p95 | First p95 (10 ms) | Piece p99 (20 ms) | CPU ms per second of speech (10 ms) |
| :-- | --: | --: | --: | --: |
| [Alpha 9e49780](https://github.com/T-J-X/Koaxia-TTS/actions/runs/51882755671/job/160405745348) | 0.714 | 1.514 | 1.910 | 4.688 |
| [Beta 1ef0660](https://github.com/T-J-X/Koaxia-TTS/actions/runs/51883498617/job/160408156069) | 0.659 | 0.744 | 10.401 | 3.711 |

[code] The shared memory comparison in `app/core/src/win/shm.rs` compiles only into Windows unit tests.
It uses two threads of one process. The writer accepts each line once, waits at most ten seconds for
space without progress and gives up its right to write when it ends the line. Cancellation stops delivery
even of samples already waiting. The reader checks the final write position after observing the line's
state. A missing sample now fails the comparison instead of dropping the observation and timing another
line. Both earlier Windows runs reported zero retried lines. This does not settle the time to speech in game.

**Recommendation.** Keep the checked warm socket for the worker and the existing pipe for the bridge.
Keep shared memory in the benchmark. The first-sound timing ends when the supervisor gets PCM bytes.
Time to audible speech also includes synthesis, the bridge and playback.

- [as reported] On 25 December 2026 the [Windows worker benchmark][win-link] put the ring's worst
  first-sound p95 at 0.524 ms and piece p99 at 0.854 ms, against 21.107 ms and 2.674 ms for fresh TCP.
  The ring's scripted writer bypasses HTTP, guard, text and cache handling.
  [code] `ShmHost::begin` borrows the host exclusively for a whole line. A cache hit would wait behind synthesis.
  `write_samples` and `ShmCall::next` copy PCM into and out of the mapping. The wrap and cancel test in
  `shm.rs` runs alongside checks for a stale wake, a stalled reader, a split read and write, a forgotten
  request and a cancelled request that has yet to be read.
  A real two-process transport would still need its own lifecycle and failure tests.
- [as reported] The [bridge test][win-bridge] averaged 0.027 ms for a kept pipe and 0.945 ms for fresh
  TCP over 500 short replies the same day. It measures another hop. A second pipe would need a comparison
  with warm TCP on the worker link.
- [code] The relay reader queues up to four 64 KiB chunks. Its [bounded channel][channel]
  waits when full. `frames::Writer` still has an unbounded queue. [measured] In three Linux debug trials
  with a keyed stub, a client stopped reading a 2,924-character reply at stub speed 5,000. Worker RSS rose
  by about 5.4 MiB and fell back on disconnect. A concurrent cache hit returned identical PCM each time.
  Profile the writer queue under real playback before adding buffers or blocking the synthesis thread.
- For scheduling, compare `sovits-say --threads` at 1, 2 and the default with the game running.
  [ONNX Runtime's thread pools][ort-pools] can set their own CPU affinity and spin between calls. Check
  actual thread placement when profiling.

[old-link]: https://github.com/T-J-X/Koaxia-TTS/actions/runs/51643785433/job/159632646547
[win-link]: https://github.com/T-J-X/Koaxia-TTS/actions/runs/51863420109/job/160343446492
[win-ring]: https://github.com/T-J-X/Koaxia-TTS/actions/runs/51647121650/job/159643729569
[win-bridge]: https://github.com/T-J-X/Koaxia-TTS/actions/runs/51863420093/job/160343479398
[channel]: https://doc.rust-lang.org/std/sync/mpsc/fn.sync_channel.html
[ort-pools]: https://onnxruntime.ai/docs/performance/tune-performance/threading.html

## 4. Where latency really goes

| Stage | Time | Source |
| :-- | :-- | :-- |
| Bridge + HTTP, both hops | 3 to 6 ms | [measured] |
| Qwen first audio, GPU not contended | 174 to 224 ms | [measured] |
| Qwen speed while WoW renders uncapped | 0.56x to 0.63x real time | [measured] |
| LuxTTS, a whole line (RTX 3070 Ti) | about 300 ms | [measured] |
| A tester's RTX 5060 Ti 16 GB: line latency | about 4 s | [measured], logs not yet broken down |

Why a slow GPU turns into seconds of silence [code + estimate]:

- `pacing.py` holds back the first audio until playback can never catch up with generation. The hold is
  `est_frames * (1 - speed / (margin * playback))`, and the Qwen backend uses `margin=1.12`.
- Example: a 60-character line is estimated at 63 frames (5 s of speech). At 0.6x real time the pacer
  holds 30 frames.
- Making 30 frames at 0.6x takes about 4.0 s. `FIRST_AUDIO_BY_S` caps the wait at 4.5 s.
- That matches the tester's "about 4 s" closely. The likely cause is a GPU starved by the game, with the
  pacer doing its job (no stutter, late start). Transport and model load are not the likely cause.
  Confirm it from the logs (below) before acting.

Fixes, in order of payoff:

1. **Cap WoW's foreground FPS** (WoW: System > Advanced > Max Foreground FPS). This gives the GPU back.
   It is free; say it in Kafka Doctor and the guide.
2. **Use LuxTTS on GPUs where Qwen runs below about 1.1x under game load** (below the pacer's
   margin). LuxTTS makes a whole sentence in about 300 ms and needs about 0.5 GB VRAM, so the pacer
   never holds. A good default: suggest the switch when `speed` in `/health` stays under 1.0 for
   several lines.
3. Already done [code]: a high-priority CUDA stream (`torch.cuda.Stream(priority=-1)`) for Qwen and
   LuxTTS, and `--chunk-frames 2` / `--first-frames 2`.
4. Transport (section 3): last. It saves a few ms.

How to break down the tester's logs, per line, by matching timestamps:

- `bridge.log`: `said "..." in X (first audio after Y, Z s of speech)`. This is what WoW heard.
- `server.log`: `line '...': qwen, N ms` or `piper, ...`. This shows who spoke and the supervisor's total.
- `qwen.log`: `line '...': {"first_audio_ms": ..., "speed": ..., "frames": ..., "cached": ...}`. This
  shows the model's own first audio and its speed.
- If `first_audio_ms` is about 4000 and `speed` is under 1.0, it is GPU contention plus pacing. If
  `qwen.log` says `ready in` shortly before the line, it is a load.

## 5. Piper-class speed for a cloned voice

Target: start in under 100 ms, 0 VRAM, on the CPU, in Kafka's cloned voice.

- Today [measured]: Piper is instant on the CPU but flatter. LuxTTS (4-step distilled flow matching plus
  Vocos) takes about 300 ms a line on an RTX 3070 Ti. LuxTTS also runs on the CPU [code:
  `LuxTTSBackend` falls back to `cpu`], but its CPU latency has not been measured.
- Next, in this order:
  1. **Time LuxTTS on the CPU** with the same reference clip (`refs/kafka_ref_clean.wav`). If a line
     takes under about 1 s on a 6-core CPU, it is already a 0-VRAM option for WoW players.
  2. **Export LuxTTS to ONNX.** The architecture is in this repo (`server/kafkatts/zipvoice_arch/` plus
     the Vocos head in `luxtts.py`), so the export is ours to do. Try int8 on the CPU through
     onnxruntime, which Piper already ships. This export is also what phase 3 (section 2) needs.
  3. **Stream LuxTTS by clause.** Done, as `LuxStream` (2026-12-15; `docs/R4_LUXTTS_ONNX.md`, "Clause
     streaming"). The first clause is sent while the rest is made, when that plays without a gap
     [measured: first audio 35 to 38 % sooner on the CPU when forced, for about 50 % more total work; the
     pacing keeps sentences whole on a CPU too slow for that].
  4. Watch for other distilled flow-matching or ONNX-exportable TTS models that clone from a short
     reference. Judge every candidate on one test: the Kafka reference clip, first audio, real-time
     factor on the CPU, and VRAM.

## 6. "Quick wake": fast VRAM swap from pinned RAM

What happens today [code]:

- An idle unload in the worker (`Backend.unload(full=False)`) already moves Qwen's weights to host RAM
  (`.to("cpu")`, ordinary pageable memory, not pinned). It drops the CUDA graphs.
- Reloading copies the weights back and **captures the CUDA graphs again**.
- The worker process and its CUDA context stay alive the whole time.

Two consequences [code]:

- **Free VRAM now** through `/unload` does not free everything today. The CUDA context, 400 to 500 MB
  [measured], stays until the worker process ends. For a real "0 MB", the button should end the worker,
  which the supervisor already does on a model switch (`replace_argv`). The next line then goes to Piper
  while the worker starts again.
- Keeping weights in RAM saves the disk read, but not the graph capture.

Measured cold loads [measured]: LuxTTS 1.6 s. Qwen 0.6B about 14 s, mostly CUDA graph capture rather
than disk.

Recommendation:

- **Measure first.** Log the load in phases (disk to RAM, RAM to VRAM, graph capture, warm-up) in
  `qwen.log`. Build nothing until the 14 s is split up.
- **Default: cold reload from disk, after a full unload that ends the worker.** Piper covers the first
  line, as it does now.
- **Quick wake (opt-in, Qwen only)**: keep the worker and its CUDA context, and keep the weights in
  pinned host RAM. Costs:
  - RAM: about 1.2 GB for Qwen 0.6B and about 3.4 GB for 1.7B (bf16 weights) [estimate].
  - VRAM: 400 to 500 MB kept while "asleep" [measured].
  - Wake time: the copy back is well under a second [estimate], so the graph capture decides it. Quick
    wake is only worth shipping if capture can be cut, for example by capturing fewer batch shapes.
- **LuxTTS: never Quick wake.** A 1.6 s cold load is already quick.

## 7. Recommended order

1. **Measure.** Break down the tester's RTX 5060 Ti 16 GB logs (section 4) and log Qwen's load phases
   (section 6).
2. **Cheap latency wins.** Add the WoW FPS-cap advice to Kafka Doctor and the guide. Suggest LuxTTS when
   Qwen's speed stays under 1.0.
3. **Finish phase 1:**
   - one app with its tray built in,
   - the server on the base interpreter,
   - Quit stops everything and leaves `app-quit.flag`.
4. **Close the localhost POST gap** (section 3, the Python-side fix).
5. **Phase 2: the Rust app** with Tauri 2 and a WebView2 UI. The host takes over supervision, the
   updater and the named-pipe transport. Keep the HTTP API.
6. **Phase 3: ONNX LuxTTS in-process via `ort`** (section 5). Quick wake only if the step 1 numbers
   justify it.

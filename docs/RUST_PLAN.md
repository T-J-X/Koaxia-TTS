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
  frames are tiny and many, and here they are neither. One was measured on 24 and 25 December 2026, and
  the numbers say the same (the end of this section).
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

### The ring, asked again (2026-12-24, task T3) and closed (2026-12-25)

A shared-memory ring for the sound (`KafkaShm`: `shm.rs`, never compiled, wired into nothing) came from the owner's
PC on the branch `wip/speed-pipelines`. Its own first lines say which link it is for: the server to its voice
worker, in place of the request and the connection of each line (`Supervisor::relay` to `Service::speak`).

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

**The result and the decision (2026-12-25).** Today's link is below all three. So T3 is closed, and the ring is out of
the app. It was measured on Windows in CI, which is nearer to a player's PC than the container above: four runs of 1110
lines each (the test `link_overhead` in the `windows` job of `app.yml`, runs 51643785433, 51647121650, 51649170928 and
51848715653). In turn with the link went the best a ring can do and, in the last three runs, `KafkaShm` itself, made to
compile. The last column holds both.

| | The gate | Today's link | Under the gate | A ring |
| :-- | :-- | :-- | :-- | :-- |
| First sound, 95 of 100 | 10 ms | 2.1 to 3.8 ms, over all lines | 2.6 to 4.8 times | 0.4 to 0.7 ms at the worst shape |
| A stall, 99 of 100 pieces, at the worst shape | 20 ms | 1.7 to 5.0 ms | 4 to 11 times | 0.4 to 0.8 ms |
| Processor for a second of speech, at the worst shape | 10 ms | 4.5 to 8.2 ms | 1.2 to 2.2 times | 0.6 to 1.4 ms |

- What a ring could win: the first sound comes after 1.1 to 1.6 ms in the middle (12.9 to 21.0 ms for 99 of 100 lines),
  and through a ring after 0.03 to 0.6 ms, by the shape of the line. The first sound of a line on the owner's card is
  about 160 ms, as reported from there. So the ring could win 1 to 3 ms of it, which is not heard and cannot be shown.
- Where the link's time went in these runs: into the look at whose program is on the port (`win::owner::peer_is_mine`).
  That was 40 to 46% of the middle line's, and most of it in 86 of the 87 lines that took more than 5 ms. What is left
  to win here is in that look, and it needs no ring.
- The first sound is held over all lines together, as the gate says (95 of 100 lines). At the worst shape alone it went
  over the 10 ms in two of these runs and in two more (51643974680 and 51861513824), with 12.7 to 19.0 ms: six of the
  100 takes of one shape were slow, or three of the 50 of another. Over all lines those two more had 2.1 and 3.0 ms. The
  other two limits are held at the worst shape.
- The test stays as the stopwatch of today's link, with the gate's numbers as its limits
  (`app/core/src/server/voice_worker/tests/link.rs`). If it fails, the link has begun to cost something, and the
  question is open again.
- The ring's code is on the branches `t3-shm-decision` (it compiles, beside the measurement of both links) and
  `wip/speed-pipelines` (as it came), and in the history of `main` (d8cb4c5). No published kit had it. What it got wrong
  is in `docs/skills/kafka-shm-ring/SKILL.md`.
- Not measured: two processes (both ends are threads of one test), the owner's PC, the game running.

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

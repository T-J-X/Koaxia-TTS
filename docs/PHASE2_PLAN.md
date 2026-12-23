# Phase 2: the app in Rust (build plan)

**Status (2026-12-22): done.** Phase 2 shipped as Alpha 0.13.0 on 2026-12-15, and PR #12 is merged. This file is the
record of how it was built. Read these changes with it:

- The look in decision 5 gave way to the Stage redesign (`REDESIGN.md`), in kits since 0.13.3.
- The exe is `Koaxia TTS.exe` since 0.13.4.
- Of "everything in Rust that can be" below, R1 to R4 are in the phase branch, each behind a switch or not used yet.
  Finishing them comes first; SoVITS in Rust (R6) follows, and R5 may fold into it. What is left is in `ALPHA_TODO.md`.

`docs/RUST_PLAN.md` section 2 decides what phase 2 is. This file says how it is built: the layout, the
decisions every cluster shares, and the clusters in order. Each cluster was built, reviewed and merged on
its own branch, in its own work session, into the phase branch.

## What phase 2 delivers

- `True Kafka TTS.exe`: a Rust host on Tauri 2 with a WebView2 UI. It replaces `install/helper-ui.ps1`
  feature for feature: the window, its four tabs, the tray icon and menu, single instance, the quit flag,
  starting and supervising the server, and the update check.
- Python stays for the model worker. The host starts `server/kafka_server.py` (the supervisor) as it is.
  The HTTP API on `127.0.0.1:41729` does not change, and neither does `server/kafkatts/guard.py`.
- Piper and espeak-ng (GPL-3.0) stay in their own process. Nothing from them is linked into the exe.
- The installer and `get-kafka.ps1` stay Windows PowerShell 5.1. They change only as far as needed to
  install and register the exe instead of `helper-ui.ps1`.

Not in phase 2 (later, on purpose):

- A SoVITS voice engine (GPT-SoVITS v2Pro; owner, 2026-12-14): the owner adds it from the repo themselves, so
  the repo gets an "add an engine" guide instead of a SoVITS cluster. Until then nothing assumes a fixed set
  of engines: the app reads them from `GET /models`, the installer and the clean reinstall keep whatever
  engines and models are there, and a new engine runs in its own process until its licence is checked.
- The named pipe (`RUST_PLAN.md` section 3). Its point is closing the loopback TCP port, and the port stays
  open while `supervisor.py` serves HTTP. It goes in with the step that moves `/speak` into the host.
- Porting supervisor routes to Rust, and ONNX models in-process: the R clusters below, after 0.13.0's app.

## After phase 2: everything in Rust that can be (owner, 2026-12-14)

The owner wants a full Rust build: everything in Rust that can be. Phase 2 (0.13.0) moves the app; these
clusters move the rest, in this order, each behind a switch until the owner's live checks pass, so 0.13.0 is
not put at risk.

| # | Cluster | What moves to Rust | What stays, and why |
| :-- | :-- | :-- | :-- |
| R1 | Supervisor in Rust | `supervisor.py`, `models.py`, `hardware.py`, `guard.py`, the lexicon and text rules it applies, `launch.py`: the HTTP API on 127.0.0.1:41729, worker lifecycle (Job Object, park, idle, swap), the Piper fallback relay, Hugging Face search and downloads. `True Kafka TTS.exe --server` runs it headless, so `start-server.cmd` and the task can start it without the window | The model worker (`httpd.py`, `backends.py`, `luxtts.py`, `streaming.py`): PyTorch and the Qwen CUDA graphs |
| R2 | Named pipe transport | Bridge to host over `\\.\pipe\KafkaTTS` with an ACL for the signed-in user, same frame format (`RUST_PLAN.md` section 3); then the TCP port closes to everything but `/health` | Nothing |
| R3 | Installer logic in the exe | The install, clean reinstall, signing, SAPI registration and uninstall steps become `Koaxia TTS.exe --install` / `--uninstall`, and the app's Download update fetches and checks the kit itself (as built: `docs/R3_INSTALLER.md`, behind `InstallerEngine`) | `get-kafka.ps1`: the one-line bootstrap must be PowerShell, the only thing on a stock PC that can download and start the installer |
| R4 | LuxTTS in-process | LuxTTS exported to ONNX, run with `ort` inside the host on GPU or CPU (`RUST_PLAN.md` phase 3, section 5) | Qwen3-TTS until a native or ONNX path matches the Python one's speed |
| R5 | Piper-class voice | A Piper-class ONNX voice through `ort` | espeak-ng phonemizer (GPL-3.0) stays in its own process, or is replaced by a non-GPL phonemizer |

- R4's live check (owner, RTX PC; for the R phase, not 0.13.0's section 10): GPU latency and VRAM of the ONNX
  LuxTTS against PyTorch, `lux-say --provider directml --bench 10` against `tools/bench_luxtts.py --device
  cuda:0`, as `docs/R4_LUXTTS_ONNX.md` says. CI runners have no GPU; audio parity with PyTorch is measured
  there (MCD 0.25 dB). Owner, 2026-12-14: LuxTTS uses a 4 to 5 s reference clip instead of 9.5 s (about half the start-up time).
- R2 design note (from a first read of R1, PR #45): R1's `http::Conn` and the supervisor's writer and hang-up
  watch are tied to `TcpStream`; the pipe server needs a stream trait (or a pipe `Conn`) so `/speak` is served
  over the pipe as well as TCP. R2, R3 and R5 are paused (owner, 2026-12-14, to save usage) until a leaner plan.
- R2 as built (#82, #94, #99): HTTP/1.1 over `\\.\pipe\KafkaTTS-<the user's SID>`, one pipe for each account on the
  PC, so every route, the guard and the bridge's `FrameParser` stay; the pipe stays open after a clean line. The
  setting `Transport` (`HKCU`, then `HKLM\SOFTWARE\KafkaTTS`; `http` by default) chooses `pipe` only together with
  `ServerEngine` `rust`: the Rust supervisor then serves the pipe, and its TCP port answers only `GET /health`,
  without the last line spoken. The app's `server_api` and the bridge use the pipe. When there is none, or it does not
  open, they use the port, but only if the server there runs as the same user, because every account on the PC shares
  it. The pipe allows only that user's SID (denies network and anonymous logons), is created as the first instance and
  refuses remote clients; clients open it at the identification level and check that its server runs as the same user.
  The model worker's own port then answers only the server that started it (a random key for each start). By default
  no pipe is looked for.
- R1's contract: the existing HTTP tests in `server/tests` (`test_httpd.py`, `test_supervisor.py`,
  `test_guard.py`, `test_memory.py`, `test_hardware_hf.py`) run against both supervisors, Python and Rust,
  and both must pass before the switch's default changes.
- The SoVITS engine (above) plugs into whichever supervisor is current, as data.
- R1 status (PR #45): the supervisor in Rust is `app/core/src/server/`, run by `True Kafka TTS.exe --server`
  (with `--server` alone it runs the install's `ServerPythonw` and `ServerArgs`). `ServerEngine` = `rust`
  (`HKCU`, then `HKLM\SOFTWARE\KafkaTTS`) makes the app start it, and `kafka_server.py` hands over to it, so
  `start-server.cmd`, the task and Kafka Doctor follow the switch with no installer change. Piper runs in its
  own process (`server/kafkatts/piper_proc.py`). If the Rust supervisor fails within a minute of its start, the
  Python one starts in its place: the app does this for the server it starts, and `kafka_server.py` for the voice and
  the task (#99). Not when it ends with code 183: then a server of this user runs already, or the port is not to be
  had. The bridge waits three seconds for that change of servers before it runs the start command, which would end the
  new one. `server/tests/switch_vectors.txt` has the rules and defaults of both switches, and the tests of the
  app, the launcher and the bridge all read it. The server tests run against both supervisors in `app.yml`
  (Linux: `kafka_supervisor`; Windows: the test build's `--server`). Left before the default changes: the
  owner's live checks with `ServerEngine` = `rust` on the RTX PC (WoW lines with Qwen3-TTS and LuxTTS, Piper
  while a model loads, Free VRAM and the idle unload, a model pick, a Hugging Face search and download through
  WinHTTP and the PC's proxy, Quit and Restart in the app, a reboot with the task).

## Layout

```
app/
  Cargo.toml            workspace: core + shell
  core/                 crate kafka_app_core: no Tauri, builds and tests on Linux and Windows
    src/lib.rs
    src/paths.rs        %LOCALAPPDATA%\KafkaTTS, app.log, app-quit.flag
    src/server_api.rs   HTTP client for the supervisor (loopback, JSON, guard-safe headers)
    src/health.rs       /health -> state colour, status line, greeting, tray tip
    src/version.rs      kit version rule and Select-KitUpdate, shared test vectors
    src/launch.rs       how the server is started (registry values, pyvenv.cfg home, __PYVENV_LAUNCHER__)
    src/supervise.rs    when to start the server again (pure policy, clock injected)
    src/models.rs       model cards, stability, idle chips, Hugging Face fit and action
    src/wow.rs          WoW process names, addon detection, Spoken Players paths
    src/checks.rs       the six Windows voice checks (logic; the Windows calls live in win/)
    src/win/            cfg(windows): mutex, events, Job Object, registry, processes, WinVerifyTrust
  shell/                crate true_kafka_tts: the Tauri 2 binary "True Kafka TTS.exe"
    build.rs            stages app/ui + the art it uses from install/assets into ui-dist/, then tauri_build
    tauri.conf.json
    src/main.rs         builder, plugins, windows
    src/commands/       one file per area: app.rs, voice.rs, wow.rs, health.rs, models.rs, update.rs
    src/tray.rs         tray icon and the tray menu window
    src/host.rs         single instance, quit, server supervision
  ui/                   plain HTML, CSS and ES modules; no bundler, no npm
    index.html          frame, hero stage, glass column, tab bar, empty panel containers
    css/kit.css         the glass kit: tokens, cards, buttons, chips, fields (from install/tutorial.html)
    css/<tab>.css       one per tab
    js/api.js           call(cmd, args): Tauri invoke in the app, the mock table in previews
    js/hero/            the hero stage (WebGL): layers, parallax, threads, heartbeat, scene changes
    heroes/<scene>.json per-pose thread layouts, made from the masks by tools/hero_threads.py
    js/tabs/<tab>.js    voice.js, wow.js, health.js, models.js: each renders into its own panel
    dev/mock.js         answers for every command, per state, for screenshots
    tray.html           the tray menu window
tools/shot_app.js       Playwright screenshots of app/ui with dev/mock.js (like tools/shot_tutorial.js)
.github/workflows/app.yml
```

## Decisions every cluster follows

The owner's later decisions are logged, dated, in `docs/PHASE2_DECISIONS.md`; where they differ from this
file, they win.

1. **Two crates.** `core` has the logic and its tests, and builds on Linux. `shell` is the Tauri binary.
   Linux CI tests `core` and cross-checks `shell` for `x86_64-pc-windows-gnu` (MinGW, as in `bridge.yml`).
   Windows CI builds `shell` for MSVC with a static CRT, runs every test, and runs clippy with `-D warnings`.
   Tauri 2 checks and links for `x86_64-pc-windows-gnu` from Linux (tried: about a minute each).
2. **The page never calls the server.** The guard refuses a browser `fetch()` on every route but `/health`.
   Every server call goes through a Tauri command and `core::server_api`, which sends `Host: 127.0.0.1`,
   `Content-Type: application/json` on every POST, and no `Origin` or `Sec-Fetch-*` headers.
3. **The UI is static files.** No bundler and no npm, so the page can be screenshotted from disk.
   `js/api.js` uses `window.__TAURI__.core.invoke` in the app (`withGlobalTauri`), and `dev/mock.js` in
   previews. Each tab's markup is built by its own module into an empty `<section>` in `index.html`, so
   clusters working on different tabs do not edit the same file.
4. **Art is embedded.** `shell/build.rs` copies `app/ui` and the art it uses (fonts, `kafka_hero_lace_*`,
   avatar, rings, logos, icon) from `install/assets` into `shell/ui-dist/` (git-ignored), and that is
   `frontendDist`. `install/assets` stays the only copy in git. `tools/shot_app.js` stages the same way.
5. **Look: an improved version of today's app, not a new design.** The `KIT:BEGIN..KIT:END` and
   `HERO:BEGIN..HERO:END` blocks of `helper-ui.ps1` are the spec; `install/tutorial.html` is the web reference: Exo 2 and JetBrains Mono, dark glass column on the
   left with backdrop blur, the subject on the right stage, hairlines, the state colours (blue-violet
   ready, amber Piper or resting, red offline, grey checking). Window 1224x700 frameless, as the WPF one.
   The window is rounded like the WPF one (owner, 2026-12-14): a transparent window with a 20 px rounded
   shell, the cyan hairline and a soft shadow, everything clipped to the radius, the tray menu too.
   Animations stop when the window is hidden or minimised (`visibilitychange` and a host event), and
   `prefers-reduced-motion` turns them off.
6. **Names stay.** Mutex `Local\KafkaTTS-App`, events `Local\KafkaTTS-App-Show` and
   `Local\KafkaTTS-App-Exit`, flag `%LOCALAPPDATA%\KafkaTTS\app-quit.flag`, registry `HKCU\SOFTWARE\KafkaTTS`
   (`PlayerName`, `QuitWithoutAsking`, `TrayHintShown`, update channel) and `HKLM\SOFTWARE\KafkaTTS`
   (`Port`, `TokenKey`, `ServerPythonw`, `ServerArgs`, `ServerDir`), AppUserModelID
   `TJX.TrueKafkaTTS.VoiceStudio`, log `%LOCALAPPDATA%\KafkaTTS\app.log`. The installer, the bridge's
   `start-server.cmd` and `launch.py` keep working unchanged. Single instance is our own mutex and events
   (not `tauri-plugin-single-instance`), because the installer's `Stop-VoiceStudio` sets the exit event.
7. **The tray menu is the app's own small glass window** (`ui/tray.html`), as in phase 1, not a native
   popup: hover always shows, in dark and light Windows. It takes focus when shown and hides when it loses
   it or on Esc.
8. **The server runs in a Job Object** with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, started on the base
   interpreter with `__PYVENV_LAUNCHER__` (as `Start-KafkaServerDirect` and `launch.py` do), hidden, as the
   signed-in user. A server the host did not start (the scheduled task, `start-server.cmd`) is adopted:
   Quit ends it by command line, as `Stop-KafkaServer` does.
9. **Speaking a test line** runs the exe again in a hidden speak mode (`--speak`), which speaks through
   SAPI with the Kafka voice. Stop ends that process. The bridge DLL is never loaded into the app.
10. **The updater** is the kit's own: the GitHub releases check with the kit version rule (ported from
    `Select-KitUpdate`, same test vectors), and "Download update" runs the same `get-kafka.ps1` one-liner
    as today. The Tauri updater plugin is not used (it needs its own signing keys and bundle format).
11. **Tests as we go.** Logic goes in `core` with unit tests. Each phase 1 behaviour in
    `install/tests/test_app_lifecycle.py`, `server/tests/test_launch.py` and `bridge/tests/sapi_smoke.ps1`
    gets a test for the exe that says the same thing. Windows CI starts the exe against a stub server.
12. **Agent guide and skills.** `AGENTS.md` and `SKILLS.md` at the root, project skills in
    `docs/skills/`; every cluster reads them first and finishes with `kafka-cluster-finish`.
13. **Repo rules** (`AGENTS.md`) apply: commit as `TJX <TJX@Ngage.com>`, no
    attribution trailers, no real names or personal paths or AI tool names in committed files, `.ps1`
    pure ASCII with LF endings, the `KIT:BEGIN..KIT:END` block identical in the three WPF screens while
    they exist.

## Clusters

Each cluster: its own branch from the phase branch, a draft PR into the phase branch, tests and CI green,
a self-review (code review, design critique, accessibility review, Rust review), then merged into the phase
branch. Later clusters start from the merged phase branch.

| # | Cluster | Needs | Can run with |
| :-- | :-- | :-- | :-- |
| C1 | Scaffold and CI | - | - |
| C2 | Host lifecycle: instance, tray, quit, server | C1 | C3 |
| C3 | UI frame and the Voice tab | C1 | C2, C7 |
| C4 | WoW and Health tabs | C3 | C5, C6 |
| C5 | Models tab | C3 | C4, C6 |
| C6 | Updater, installer, kit and docs | C2 | C4, C5 |
| C7 | Hero stage (WebGL) and per-pose threads | C1 | C2, C3 |
| C8 | Parity audit, review and live-check list | C2 to C6 | - |

### C1: Scaffold and CI

- The `app/` workspace, both crates, `tauri.conf.json`, `build.rs` staging, icons from
  `install/assets/kafka_app.ico`.
- `core`: `paths`, `server_api` (blocking HTTP with `ureq` or similar, short timeouts, the guard-safe headers
  above; a test against a local listener checks the exact request), `health` (state colour and status line
  from `/health`, matching `Update-LiveStatus`), `version` (format rule and update selection with the test
  vectors from `install/tests/test_version_rule.py` and `version_checks.ps1`).
- `shell`: one window that loads `ui/index.html`, the commands `app_info`, `health` and `server_call`.
- `ui`: the frame (drag bar, window buttons, glass column, tab bar, four empty panels), `kit.css`,
  `api.js`, `dev/mock.js`.
- `tools/shot_app.js` and `.github/workflows/app.yml`: Linux job (core tests, clippy, cross-check and cross
  build of shell for windows-gnu, Playwright shots uploaded as an artifact), Windows job (release build,
  tests, clippy, the exe uploaded as an artifact).

### C2: Host lifecycle

- Single instance with the mutex and the show and exit events. A second start shows the first window. The
  exit event closes the app without marking a quit (the installer's way).
- `--minimized`: start hidden in the tray (the logon task). X and Alt+F4 hide to the tray; the first time,
  one balloon says the app is still running (`TrayHintShown`).
- Tray icon in the ring colour of the state (`kafka_ring_*.png`), tip under 64 characters, left click
  opens, right click opens the tray menu window: header with version, state dot and line, Open, Test voice,
  Start or Restart server, Free VRAM now, Check for updates, Run Kafka Doctor, Open logs folder, Quit.
- Quit: asks first while WoW runs (the same process names), with "Don't ask again" (`QuitWithoutAsking`);
  then writes the flag, stops the server, the worker and Piper, and exits.
- Opening the app clears the flag and starts the server when it is down. While the app runs, a server down
  for 20 s and not started in the last 5 minutes is started again.
- The Job Object, the base interpreter launch, and the fallbacks (`StartCommand`, then the task). `app.log`
  with the same 200 KB rotation.
- Tests: the policies in `core`; on Windows CI, the exe against a stub `kafka_server.py`: one instance, show
  event, exit event, Quit leaves the flag and no stub process, killing the exe kills the stub (job).

### C3: UI frame and the Voice tab

- Uses the hero stage through a small interface that C7 fills in: `hero.setScene(id)`, `hero.setVoice(level)`,
  `hero.setState(colour)`, `hero.pause()`, `hero.resume()`. Until C7 lands, a static picture stands in.
- The frosted glass column (676 px) blurs a live copy of the stage, as in the WPF window. Sheen and the logo
  glitch from the KIT block.
- Header: avatar in state rings, title, state dot and line, equaliser, Qwen and Piper line counts.
- Tab bar (Voice, WoW, Health, Models; Ctrl+1..4, F5 refresh), name field (saves `PlayerName`), Guide
  (opens `tutorial.html`), Restart. The update banner's markup (C6 wires it).
- Voice tab: greeting card and Play greeting, the chat with bubbles naming the voice, quick tests,
  composer (Enter speaks, Up and Down history, Esc stops), the speak mode and Stop, the speech meter.
- Footer: WoW state, last line, the GitHub link, the TJX badge.

### C4: WoW and Health tabs

- WoW: addon detection (`Update-WowAddonDetection`, `Find-WowSpokenPlayers`), Copy `/sp`, CurseForge,
  the three steps, the voice badge, Edit lexicon (Notepad on `server\lexicon.txt`).
- Health: the three voice tiers (active tags), the six checks (`Get-VoiceChecks` in `common.ps1`, done in
  Rust: registry, the DLL, WinVerifyTrust, the per-PC certificate, SAPI voice list, Wine key), the pipeline
  line, and the four tools (Kafka Doctor, Voice console, Open logs, Simulate WoW).

### C5: Models tab

- The three model cards (`GET /models`, `POST /model`, `POST /model/delete`, download progress), Voice
  stability chips and Memory (`/voice-settings`, `POST /unload`, idle chips), Find more voices
  (`/hardware`, `/hf/search`, fit badges, `/hf/download`, `/hf/status`, `/hf/cancel`, gated repos say they
  need a login, "Also show models Kafka cannot use").
- Logic and its tests come from `install/tests/test_models_tab.py`.
- Live system readout (owner, 2026-12-11): CPU usage, GPU usage and dedicated GPU memory, and the loaded
  model (or "none" after Free VRAM or an idle unload). A compact strip in the frame on every tab (C3 leaves
  the slot `id="sys-stats"`) and the detail on the Models tab. Read natively in Rust: CPU from system
  times, GPU utilisation and dedicated memory from the Windows GPU performance counters (any vendor), no
  `nvidia-smi` process; the loaded model through `core::server_api`. Poll about every 2 s, only while the
  window is visible.

### C6: Updater, installer, kit and docs

The Rust app ships as **Alpha 0.13.0** (release `kit-v0.13.0`). Its installer does a **clean reinstall**, not
an upgrade in place (0.12.2's tray kept coming back: its server task ran every 5 minutes and its tray was a
pair of venv `pythonw` processes).

- First, close the running app politely (set `Local\KafkaTTS-App-Exit`, wait), then find and remove every
  leftover **by task name, process command line and shortcut name, never by paths an old kit wrote**:
  processes (`helper-ui.ps1` under PowerShell, `kafka_tray.py` under pythonw, the supervisor and its worker,
  an older exe), the scheduled tasks "KafkaTTS Server" and "KafkaTTS Tray" whatever their triggers, Start menu
  and desktop shortcuts of every older kit ("Kafka voice tray", "True Kafka Voice Studio", the current ones),
  the old install folder's code (`install\`, `server\`), the bridge DLL registration (the SAPI voice
  token is made fresh), `app-quit.flag` and the restarts record.
- The venv (owner's ruling, 2026-12-14): kept when it is complete and matches 0.13.0's pinned packages;
  a stale or broken one is removed and that PC takes the full kit (no 3 GB online rebuild that could fail
  halfway).
- Keep: the downloaded voice models (reuse in place or move into the new layout), the player's registry
  settings (name, token key, idle unload, quiet mode), `server\lexicon.txt` edits, and the logs.
- Then install 0.13.0 fresh. Reference: `install/uninstall.ps1` and the upgrade cleanup in
  `install/install.ps1`.
- No fixed set of engines (owner, 2026-12-14): the installer and the clean reinstall keep whatever engines and
  models are installed, and read them rather than listing Qwen, LuxTTS and Piper by name.
- Test: an install over a simulated 0.12.2 layout leaves exactly one app process, two tasks with the new
  definitions, no 5-minute trigger, and the models in place.

- Update check every 30 minutes and on demand, channel toggle, banner states (checking, ready, current,
  failed), dismiss, Download update.
- Installer: copy and sign the exe, Start menu shortcut and the logon task point at the exe with
  `--minimized`, `Stop-VoiceStudio` and `Start-VoiceStudio` find and start the exe, the WebView2 runtime is
  checked (and its installer offered when missing), uninstall removes it. `installer_checks.ps1` covers it.
- `kit.yml` and the update zip carry the exe (built by a Windows job). `helper-ui.ps1` stays in the kit as a
  fallback until the owner's live checks pass; a later change retires it.
- README, READ ME FIRST, the Setup Guide and `docs/ALPHA_TODO.md` describe the new app.

### C7: Hero stage (WebGL) and per-pose threads

The new rainy lace art is in `install/assets` (seven scenes, 1920x1080, each with `_clean.jpg` and
`_mask.png`; `plate*(1-a) + art*a == art`). Screens to scenes: studio mic, studio_wow finger, studio_health
exam, studio_models runway (download desk, install walk or balcony).

- A GPU stage (WebGL) running at the screen's refresh rate, at rest and while she speaks (owner, 2026-12-14:
  120 fps on a 120 Hz screen), with the safety nets for slow and software renderers, and with the WPF layer stack: clean plate, her soft shadow, the back half of the
  threads, Kafka (art through the mask), a rim light in the threads' colour, the front half of the threads,
  near motes. Art fills and is right-aligned.
- Mouse parallax by depth in art px (Plate 4, Shade 6, Dust 7, Aura/Back/Fig/Front 11, Near 20); nearer
  layers grow more as the camera drifts slowly in towards Focus. Scene change: cross-fade with a short tape
  glitch. Threads calm and dim at rest; with her voice they brighten, quicken and open out.
- Motion stops when Windows animations are off (`prefers-reduced-motion`), the window is minimised or
  hidden, or a screenshot run is going.
- Threads adapt to each pose: layouts as data (`ui/heroes/<scene>.json`: centre, radii, tilt, period,
  direction, light share, width, optional radius profile round the ring), made by a tool that reads the
  mask (body centre and width at a height, tilt across the local body axis, rx about 1.2 to 1.3 times the
  half-width), with threads round limbs where the pose invites them and a spiral up the runway figure.
  Tests equal to `test_the_threads_really_go_round_her` in `install/tests/test_ui_design.py`: at least 30%
  of each far half beside her, the two ends of a far half not both inside her, at least 20% of the near half
  crossing her.
- The exam heartbeat Spot from `$HeroSpec` (light down the stethoscope tube, lub-dub glow and ripple,
  quicker with her voice).
- Starting data: the per-pose rings in `$HeroSpec` (HERO block of `helper-ui.ps1`), format
  `cx cy rx ry tilt(deg, clockwise) seconds-per-turn direction(1/-1) light-share line-width` in art px on
  the 1920x1080 art; the far half (upper half before tilt) is drawn under her, the near half over her. Each
  scene has its own count, including quick threads round limbs and props. Carry them into the JSON, then go
  further: radius varying round the ring from the mask, and a true helix for the runway. Keep the tests
  above plus "no two scenes share a thread".

### C8: Parity audit and review

- A feature-by-feature table of `helper-ui.ps1` against the exe, every gap closed or listed. It includes the window
  itself: rounded corners, hairline and shadow match.
- Full review pass; `docs/ALPHA_TODO.md` section 10 gets the exe's live checks for the owner.
- The one-time rewrite of the commits in `tools/hygiene-known-commits.txt` (owner, 2026-12-14): done by the
  merge orchestrator right after C3's #34 and C6's #36 merge. Every session stops pushing, each open branch
  is force-pushed once, the file is emptied, and every session hard-resets to its rewritten branch. No new
  session or branch starts until it is done.
- 0.13.0 also waits on the follow-ups to C8's first audit (`docs/PHASE2_PARITY.md`): the hero's frame-rate cap,
  speech going on after Alt+F4, hiding with no tray icon, the update check lost after a minimised start,
  Ctrl+R reloading the page, and the rest each owning cluster fixes before or after its merge.
- Carried items: the composer's text caret keeps blinking while the window is hidden (stop it with the
  rest of the motion).
- Format the whole Rust tree once (`cargo fmt`, with a `rustfmt.toml` for the 120-column style) and add
  `cargo fmt --check` to CI.

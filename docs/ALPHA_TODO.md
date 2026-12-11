# True Kafka TTS: what still needs finishing (Alpha, after 0.12.2)

## Start here (for whoever picks this up)

- Branch: the Alpha work is merged into `main` (from `fe8886b`, kit `0.12.2`), on the owner's call once every CI check passed.
  The three live checks in section 10 (Quit, tray highlight, VRAM drop) need a Windows PC and are still open: run them on an
  alpha kit before the next release. `main` is live for the one-line installer (`get-kafka.ps1` fetches `download-ui.ps1` and its
  art from it); the kit itself only changes for players when `kit.yml` is run.
- Status (latest pass): sections 1 to 7 are written and covered by tests on Linux. What is left needs a Windows PC (the live checks in
  section 10) or the tester's log zip (section 9). The new hero art is in (section 7).
- Work order that unblocks the most: section 3 (one app, clean Quit) -> section 2 (tray highlight) -> section 4 and 5 (Models tab UI over the
  endpoints that already exist) -> section 1 check -> section 7 (sheen, art) -> sections 8 and 9 (writing, log analysis).
- Tests (the torch-dependent ones need the installed venv; Program Files is read-only, so put pytest on `PYTHONPATH`):
  `uv pip install pytest --target <scratch dir> --python "<install dir>\venv\Scripts\python.exe"`, then with `PYTHONPATH=<scratch dir>` and
  `NUMBA_CACHE_DIR=%LOCALAPPDATA%\KafkaTTS\numba_cache` run `python -m pytest server\tests install\tests -q`. Last result on this branch: **412 passed, 7 skipped** (Linux, with `tools\tests`).
  UI renders: `powershell -File install\tests\ui_checks.ps1`. Installer and one-liner: `install\tests\installer_checks.ps1`, `tools\tests\get_kafka_test.ps1`.
- Repo rules: commit as `TJX <TJX@Ngage.com>`, never add a `Co-Authored-By` trailer, no real names or `C:\Users\<name>` paths and no AI tool names in
  committed files. `.ps1` files stay pure ASCII with LF endings, and the `KIT:BEGIN..KIT:END` block must stay identical in all three screens
  (`install/tests/test_ui_design.py` enforces this).
- Machine notes: scratch files go outside the repo; the model worker needs `NUMBA_CACHE_DIR` set or it hangs importing `librosa`.
- Release flow when ready: `gh workflow run kit.yml -f version=v0.X.Y -f channel=alpha` (release tag `kit-v0.X.Y`, shown as Alpha 0.X.Y).

Snapshot of the unfinished redesign. Base is `kit-v0.12.2` (`fe8886b`). This work was started by a
multi-agent run that stopped on a quota error part way through, so the **server side is largely
written but never wired to the UI**, and the **UI/tray side was not started on top of 0.12.2**.

Legend: DONE = written and covered by tests, PARTIAL = code exists but is not wired or not verified,
TODO = not started.

## 0. Where things stand

| Area | State | Where |
| :-- | :-- | :-- |
| Hardware probe (GPU, VRAM, CPU, RAM) | DONE (tests) | `server/kafkatts/hardware.py`, `server/tests/test_hardware_hf.py` |
| Hugging Face TTS search + compatibility + download | DONE (tests), live check pending: Models tab "Find more voices", gated repos say they need a login | `helper-ui.ps1`, `install/tests/test_models_tab.py`, `models.py` |
| Qwen consistency presets and seed | DONE (tests): "Voice stability" Steady / Balanced / Expressive; the phrase cache is keyed by preset and seed | `helper-ui.ps1`, `backends.py`, `server/tests/test_consistency.py` |
| Manual unload of VRAM | DONE (tests): **Free VRAM now** ends the worker process (0 VRAM, 0 RAM); the next line or a model pick starts it, Piper says that line | `supervisor.py` (`Worker.park`), `server/tests/test_supervisor.py` |
| Idle auto-unload | DONE (tests): default 10 min for Qwen on a GPU, off for LuxTTS; an idle worker is ended too | `backends.py`, `supervisor.py`, `server/tests/test_memory.py` |
| Version display `Alpha 0.x.y` and stale-`installed.txt` bug | DONE (tests): one rule checked across the tray, `common.ps1` and `get-kafka.ps1` | `install/tests/test_version_rule.py`, `install/tests/version_checks.ps1` |
| Unified single app (the window is the app, the tray is its icon) | DONE (tests), live check pending | `helper-ui.ps1` (`APP:` block), `install/tests/test_app_lifecycle.py`; `kafka_tray.py` steps aside |
| Tray right-click highlight | DONE (option b, a kit WPF menu), live dark/light check pending | `helper-ui.ps1` `New-TrayMenu` |
| Quit shuts the server down fully | DONE (tests), live check pending: Quit stops the server, and `app-quit.flag` keeps WoW or a task from starting it until the app opens | `helper-ui.ps1`, `common.ps1`, `server/kafkatts/launch.py` |
| Duplicate processes in Task Manager | DONE (tests), live check pending: the base interpreter is started with `__PYVENV_LAUNCHER__` | `server/kafkatts/launch.py`, `common.ps1` `Start-KafkaServerDirect` |
| Web pages could drive the local server | DONE (tests): loopback Host only, browsers may only read `/health`, POST bodies must be JSON | `server/kafkatts/guard.py`, `server/tests/test_guard.py` |
| Hero sheen consistency | DONE (tests): one `KSheen*` definition in the `KIT:` block, timers stop when hidden | `helper-ui.ps1`, `installer-ui.ps1`, `download-ui.ps1` |
| Concept art (penthouse, balcony) as hero scenes | DONE: all seven scenes replaced with the new rainy art; threads, focus and the exam heartbeat placed and tested | `install/assets/`, `HeroSpec` in the three screens |
| Rust-first transport (named pipe / shared memory) | Spec written (`docs/RUST_PLAN.md` section 3), code **TODO** | `bridge/src/client.rs` uses TCP today |
| Pinned-RAM fast VRAM swap | Plan written (`docs/RUST_PLAN.md` section 6, measure first), code **TODO** | `models.py`, `backends.py` |
| A tester's RTX 5060 Ti 16 GB latency logs (about 4 s) | **TODO** (zip was never analysed; likely cause and method in `docs/RUST_PLAN.md` section 4) | the tester's log zip (not in the repo) |
| PowerShell version / wrapper-replacement plan | DONE (writing) | `docs/RUST_PLAN.md` |
| Phase 2: the app in Rust (Tauri 2, WebView2) | IN PROGRESS: build plan and clusters in `docs/PHASE2_PLAN.md` | `app/` |

## 1. Version numbering and updater (finish and verify)

- A release tag `kit-v0.12.2` must show as **Alpha 0.12.2**. Legacy tags `kit-v9`..`kit-v11` must still sort below it.
- The "installed version" must come from the install folder's `kit-version.txt` first. `%LOCALAPPDATA%\KafkaKit\installed.txt`
  is only a download-cache note and went stale (UI showed V9 with v11 installed). Confirm `Get-InstalledKitTag`-style logic
  in `common.ps1` and `installed_kit_version()` in `kafka_tray.py` agree (the tray already prefers `kit-version.txt`).
- Both Voice Studio and the tray must call the same rule. Add a test that feeds `kit-v0.12.2`, `kit-v11`, `v0.12.0 (abc1234)`.
- Alpha number policy: DONE, written down in `docs/VERSIONING.md` (`0.MINOR.PATCH`, minor bumps for features, patch for fixes).

## 2. Tray: right-click highlight

- Cause: pystray draws the native Win32 popup menu. `enable_windows_menu_theme()` calls the undocumented
  `uxtheme` ordinal 135 (`SetPreferredAppMode`), which can leave items with no visible hover state when the app is not the
  foreground window at the moment of the click.
- Fix options (pick one): (a) call `SetForegroundWindow` on the tray's hidden window before `TrackPopupMenu`
  (the documented fix for menus that do not track hover), then re-test dark and light mode;
  (b) replace the native menu with a small custom WPF popup that uses the Kafka Glass kit (hover brush, press brush, focus ring).
- Option (b) also matches the "one app" decision, because the tray becomes part of the same WPF process.

## 3. One app, one process tree

User decision: **True Kafka TTS is one app**. Voice Studio is its main window; the tray is the ordinary Windows tray icon.

- `X` hides to tray. Tray **Quit** exits the app.
- **Quit must stop everything it started**: supervisor, model worker, Piper, and (if enabled) the logon scheduled task must not
  respawn it until the next launch. Target: zero `pythonw.exe` left in Task Manager, 0 MB RAM and VRAM.
- Reopening the app starts the server if it is not running.
- Task Manager showed four entries: supervisor + worker, each with a 0.6 MB `venv\Scripts\pythonw.exe` launcher stub in front
  (a venv `pythonw.exe` re-launches the base interpreter). Fix by launching the base `python\pythonw.exe` with `PYTHONHOME`/`pyvenv.cfg`
  semantics, or by starting with the venv interpreter but killing the whole tree (`taskkill /T`) and using a Windows Job Object
  (`KillWithMe` in `supervisor.py` already does this for the worker; extend it to the supervisor).
- Single instance: one named mutex for the whole app (today there is one for the helper and one for the tray). Remove the
  separate tray scheduled task once the tray lives inside the app, or keep a tiny launcher task that only starts the app.
- Decide: does closing the app while WoW is running warn the user that Kafka will go silent? (Suggested: one confirm, with "don't ask again".)

## 4. Models tab: Hugging Face search with detected hardware

Server is ready; the UI is missing.

- Add a "Find more voices" panel: shows detected GPU, VRAM, CPU, RAM (from `GET /hardware`), a search box (`GET /hf/search?q=`),
  result rows with a fit badge (Runs great / Runs / Too big), size on disk, VRAM estimate, license, and a Download button
  (`POST /hf/download`, progress from `GET /hf/status`, `POST /hf/cancel`).
- Only models the engine can actually run should say "Use". Everything else should say "Download only" or be hidden. State
  which backends exist (Qwen3-TTS, LuxTTS today) and what adding a new backend takes.
- Gated repos must show a clear "needs a Hugging Face login" message, not a failed download.
- Remember every model must clone from `refs/kafka_ref_clean.wav` (+ transcript). A model with no cloning is useless here.

## 5. Memory behaviour

- Only one model resident at a time (worker is a separate process, so switching frees RAM and VRAM). Add a test that asserts the
  old worker PID is gone after a swap and that no inactive model is cached in the supervisor process.
- Add **Free VRAM now** button (calls `/unload`) and an **Unload after N idle minutes** setting (default decision needed;
  suggested 10 min when a GPU model is active, off for LuxTTS).
- First line after unload: Piper covers it while the model reloads (already how swaps work).
- Fast reload: keep weights in pinned host RAM only when the user opts in ("Quick wake", costs RAM). Otherwise cold reload from disk.
  Measure first: LuxTTS cold load was 1.6 s, Qwen 0.6B about 14 s (mostly CUDA graph capture, not disk).
- VRAM reality for the docs: Rust bridge 0, Piper 0, LuxTTS about 0.5 GB, Qwen 0.6B about 2.2 GB, Qwen 1.7B about 4.2 GB.
  A bare PyTorch CUDA context is already 400 to 500 MB.

## 6. Voice consistency (1.7B vs 0.6B)

You are not imagining it. Reasons (all measured or documented in code):

1. Different model sizes read the same reference clip differently, so timbre and pacing differ between 1.7B and 0.6B.
2. Sampling is random (temperature, top-k, top-p). The server already reseeds each sentence (`--seed`, default 1234), but a
   line is split into sentences, so the second sentence starts from a different point of the voice.
3. Streaming chunk size and the pacing margin change when audio starts, which changes how the first words sound.
4. Phrase-cache hits replay stored audio, so a repeated line sounds identical while a new line is freshly sampled.

Remaining work: expose the presets that exist in `backends.py` (`DEFAULT_CONSISTENCY`, `DEFAULT_SEED`) in a "Voice stability" control
(Steady / Balanced / Expressive), include the preset and seed in the cache fingerprint (check `test_consistency.py` covers this),
and show the active preset in the UI.

## 7. UI polish and art

- One sheen definition in the shared `KIT:BEGIN..KIT:END` block, used by every screen (hero, buttons, cards): same angle, speed,
  and intensity. Today each screen tunes its own. Update the identical-kit test if the block changes.
- Animations from 0.12.x (3D depth, spirit threads, parallax, speech meter) stay. Cap GPU cost when the window is hidden or minimised
  (stop timers on hide). Verify idle CPU is about 0 when minimised to tray.
- DONE: the owner's new rainy art replaces all seven hero scenes (mic is the rainy penthouse window, balcony the rainy
  balcony). Each scene is the art at 1920x1080, `_mask.png` (Kafka's outline, cut out with an anime-trained matting model) and
  `_clean.jpg` (Kafka painted out where she is solid, the untouched art elsewhere). `HeroSpec` has new focus points and threads fitted to
  each pose (rings sized to her width and lean, small quick ones round the microphone, a raised hand or the arm she leans on,
  a different count and speed per scene), and the exam scene now uses the heartbeat spot: a light runs down the stethoscope tube and beats on the chestpiece.
  Still optional: depth maps for parallax.
- Check the 21+ gate and text in the installer, guide and README are consistent. Found: there is no 21+ gate anywhere today;
  whether to add one is the owner's decision.

## 8. Rust-first plan and PowerShell question (writing)

DONE: expanded into a decision doc, `docs/RUST_PLAN.md`. The notes below are the original brief.


- Latest PowerShell: **7.x** (cross-platform, .NET). The app uses **Windows PowerShell 5.1** because it ships with every Windows 10/11
  and needs no install. WPF windows work in both, but 7.x is not preinstalled, so the one-line installer cannot assume it.
- Better wrapper options, in order of effort: (1) keep PowerShell only as the installer, move the window and tray to one compiled
  app (Rust with `windows` crate + a small UI layer, or .NET/WinUI if Rust UI is too slow to build); (2) keep Python for the model
  worker only, with the supervisor, tray, transport and updater in Rust; (3) later, run ONNX models in-process in Rust (`ort`)
  so Python is optional for LuxTTS/Piper-class models.
- Transport: today `bridge/src/client.rs` opens a TCP connection per line (measured 3 to 6 ms overhead, so not the main cost).
  A persistent Windows named pipe or shared-memory PCM ring buffer removes connection setup and can get under 0.5 ms. Worth doing
  after the first-audio latency below, because model time dominates.
- Where the time really goes (from a tester's earlier logs): bridge + HTTP 3 to 6 ms; Qwen first audio 174 to 224 ms uncontended;
  WoW uncapped frames starve the GPU and drop Qwen to 0.56x to 0.63x realtime. Fixes that matter more than the protocol:
  cap WoW foreground FPS, higher-priority CUDA stream (done), smaller `chunk_frames` (done), a lighter model (LuxTTS).
- Piper-class speed for a cloned voice: LuxTTS gets to about 300 ms a line on an RTX 3070 Ti today. Next candidates to evaluate
  with the same reference clip: ONNX int8 paths (CPU, 0 VRAM), distilled flow-matching models, anything that exposes ONNX.

## 9. Open items from your chat that were never actioned

- Analyse the tester's RTX 5060 Ti 16 GB log zip (about 4 s latency) and report numbers per stage (method: `docs/RUST_PLAN.md` section 4).
- Add player-name pronunciation and name editing checks to the new True Kafka TTS window (greeting uses the saved name).
- DONE (README, Setup Guide, READ ME FIRST): unify "Alpha" wording: channel name is **Alpha**, version is **0.x.y**, release tag stays `kit-v0.x.y`.
- DONE (as the design): Tutorial / Setup Guide and README updated for the single-app model, Models tab and HF search.

## 10. Verification checklist before the next release

Status: the automated items pass in CI on Linux and Windows. The three Live items are still to do on a Windows PC.

- `pytest server/tests install/tests` green (needs `torch` for `test_consistency.py`, so run in the install venv).
- `install/tests/ui_checks.ps1` renders every screen with zero `ui-warn:*`.
- `install/tests/installer_checks.ps1`, `tools/tests/get_kafka_test.ps1`, bridge `cargo test`.
- Live: start app, Quit, confirm no Kafka/Python process remains; start again, confirm one tray icon, one window, one server.
- Live: right-click tray shows hover highlight in dark and light Windows mode.
- Live: swap 1.7B -> 0.6B -> LuxTTS, confirm only one worker PID and VRAM drops to that model's size.
- Hygiene: pure ASCII `.ps1`, LF endings, no personal paths, author `TJX <TJX@Ngage.com>`, no co-author trailer.

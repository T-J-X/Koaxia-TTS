# True Kafka TTS: what still needs finishing (Alpha, toward 0.13.0)

## Start here (for whoever picks this up)

- Branch: `main` carries the PowerShell kit (Alpha 0.12.3, the one-app build, released; the 0.12 work below was merged from
  `fe8886b`, kit `0.12.2`). Phase 2, the Rust app that ships as **Alpha 0.13.0** (`kit-v0.13.0`), is built on the phase branch
  (draft PR #12) from cluster PRs: see `docs/PHASE2_PLAN.md` and the owner's `docs/PHASE2_DECISIONS.md`. Nothing goes to `main`
  and PR #12 is not merged until section 10 passes with the owner's live checks. `main` is live for the one-line installer
  (`get-kafka.ps1` fetches `download-ui.ps1` and its art from it); the kit itself only changes for players when `kit.yml` is run.
- Status (latest pass): sections 1 to 7 are written and covered by tests (in the PowerShell app; phase 2 ports them to
  `True Kafka TTS.exe`). The updater, the clean reinstall and the exe in the kit are C6 (section 0). What is left needs the
  owner's Windows PC (the live checks in section 10) or the tester's log zip (section 9).
- Work order that unblocks the most: the phase 2 clusters (C1 to C8 in `docs/PHASE2_PLAN.md`) -> section 10's automated items green
  on the phase branch -> the owner's live checks (section 10) -> the release. Sections 8 and 9 (transport, log analysis) after.
- Tests: `AGENTS.md` lists the commands (Rust app: `cargo test -p kafka_app_core --locked`, the clippy runs, `node tools/shot_app.js
  --state all --tab all`; Python: `python -m pytest server/tests install/tests tools/tests -q`). On an installed PC the
  torch-dependent tests need the installed venv; Program Files is read-only, so put pytest on `PYTHONPATH`:
  `uv pip install pytest --target <scratch dir> --python "<install dir>\venv\Scripts\python.exe"`, then with `PYTHONPATH=<scratch dir>` and
  `NUMBA_CACHE_DIR=%LOCALAPPDATA%\KafkaTTS\numba_cache` run `python -m pytest server\tests install\tests -q`.
  UI renders: `powershell -File install\tests\ui_checks.ps1`. Installer and one-liner: `install\tests\installer_checks.ps1`,
  `tools\tests\get_kafka_test.ps1`. Clean reinstall: `install\tests\reinstall_checks.ps1 -Exe "<path>\Koaxia TTS.exe"` (admin). The move from an earlier
  install folder (Koaxia TTS rename): `install\tests\migration_checks.ps1 -Engine ps -Exe "<path>\Koaxia TTS.exe"` (admin).
- Repo rules: commit as `TJX <TJX@Ngage.com>`, never add a `Co-Authored-By` trailer, no real names or `C:\Users\<name>` paths and no AI tool names in
  committed files. `.ps1` files stay pure ASCII with LF endings, and the `KIT:BEGIN..KIT:END` block must stay identical in all three screens
  (`install/tests/test_ui_design.py` enforces this). The full list is in `AGENTS.md`.
- Machine notes: scratch files go outside the repo; the model worker needs `NUMBA_CACHE_DIR` set or it hangs importing `librosa`.
- Release flow when ready: `gh workflow run kit.yml -f version=v0.13.0 -f channel=alpha` (release tag `kit-v0.13.0`, shown as
  Alpha 0.13.0). The owner runs it, and only after section 10's live checks pass.

Sections 1 to 9 began as a snapshot of the 0.12 redesign (base `kit-v0.12.2`, `fe8886b`), started by a multi-agent run
that stopped part way through. They are kept as the record of what was decided and done; section 0 says where each part
lives now. Phase 2 (the Rust app) is tracked cluster by cluster in `docs/PHASE2_PLAN.md`.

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
| Unified single app (the window is the app, the tray is its icon) | DONE (tests), live check pending; 0.13.0: `True Kafka TTS.exe` (C2) | 0.12.3: `helper-ui.ps1` (`APP:` block); 0.13.0: `app/shell/src/host.rs`, `app/shell/tests/lifecycle/`; `install/tests/test_app_lifecycle.py` |
| Tray right-click highlight | DONE (0.12.3: a kit WPF menu; 0.13.0: a glass WebView2 menu), live dark/light check pending | `app/ui/tray.html`, `app/core/src/tray.rs` (was `helper-ui.ps1` `New-TrayMenu`) |
| Quit shuts the server down fully | DONE (tests), live check pending: Quit stops the server, and `app-quit.flag` keeps WoW or a task from starting it until the app opens | `app/shell/src/host.rs`, `common.ps1`, `server/kafkatts/launch.py` |
| Duplicate processes in Task Manager | DONE (tests), live check pending: the base interpreter is started with `__PYVENV_LAUNCHER__` | `server/kafkatts/launch.py`, `common.ps1` `Start-KafkaServerDirect` |
| Web pages could drive the local server | DONE (tests): loopback Host only, browsers may only read `/health`, POST bodies must be JSON | `server/kafkatts/guard.py`, `server/tests/test_guard.py` |
| Hero sheen consistency | DONE (tests): one `KSheen*` definition in the `KIT:` block, timers stop when hidden | `helper-ui.ps1`, `installer-ui.ps1`, `download-ui.ps1` |
| Concept art (penthouse, balcony) as hero scenes | DONE: all seven scenes replaced with the new rainy art; threads, focus and the exam heartbeat placed and tested | `install/assets/`, `HeroSpec` in the three screens |
| Rust-first transport (named pipe / shared memory) | Spec written (`docs/RUST_PLAN.md` section 3), code **TODO** | `bridge/src/client.rs` uses TCP today |
| Pinned-RAM fast VRAM swap | Plan written (`docs/RUST_PLAN.md` section 6, measure first), code **TODO** | `models.py`, `backends.py` |
| A tester's RTX 5060 Ti 16 GB latency logs (about 4 s) | **TODO** (zip was never analysed; likely cause and method in `docs/RUST_PLAN.md` section 4) | the tester's log zip (not in the repo) |
| PowerShell version / wrapper-replacement plan | DONE (writing) | `docs/RUST_PLAN.md` |
| Phase 2: the app in Rust (Tauri 2, WebView2), `True Kafka TTS.exe` | IN PROGRESS: clusters C1 to C8 in `docs/PHASE2_PLAN.md`, status in `docs/PHASE2_DECISIONS.md`; it replaces `helper-ui.ps1` (still shipped as a fallback, started by nothing) | `app/` |
| C6: updater in the app | DONE (tests), live check pending: GitHub Releases at start, every 30 min while visible and by hand; Alpha/Stable channel; Download update runs `get-kafka.ps1` | `app/core/src/update.rs`, `app/ui/js/update.js` |
| C6: clean reinstall (0.13.0) | DONE (tests, Windows CI over a simulated 0.12.2 install), live check pending: earlier kits found by task name, process command line and shortcut name and removed; models, settings, lexicon and logs kept | `common.ps1` `Remove-EarlierKits`, `install/tests/test_clean_reinstall.py`, `install/tests/reinstall_checks.ps1` |
| C6: the exe in the kit and the install | DONE (tests): copied from the kit's `app\` and signed on the PC, Start menu entry, logon task `KafkaTTS Tray` (`--minimized`), server task with no trigger, WebView2 Runtime offered when missing | `tools/kit.py` (`APP_EXE`), `common.ps1` `Install-AppExe`, `New-AppShortcut`, `Register-StudioTrayTask`, `Install-WebView2Runtime` |

## 1. Version numbering and updater (finish and verify)

- A release tag `kit-v0.12.2` must show as **Alpha 0.12.2**. Legacy tags `kit-v9`..`kit-v11` must still sort below it.
- The "installed version" must come from the install folder's `kit-version.txt` first. `%LOCALAPPDATA%\KafkaKit\installed.txt`
  is only a download-cache note and went stale (UI showed V9 with v11 installed). Confirm `Get-InstalledKitTag`-style logic
  in `common.ps1` and `installed_kit_version()` in `kafka_tray.py` agree (the tray already prefers `kit-version.txt`).
- Both the app window and the tray must call the same rule. Add a test that feeds `kit-v0.12.2`, `kit-v11`, `v0.12.0 (abc1234)`.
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

User decision: **True Kafka TTS is one app**. Its window is the main window; the tray is the ordinary Windows tray icon.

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

## 10. Verification checklist before the next release (Alpha 0.13.0)

Nothing goes to `main`, PR #12 is not merged and `kit.yml` is not run until every item here passes.

Automated (CI on Linux and Windows; must be green on the phase branch):

- `python -m pytest server/tests install/tests tools/tests -q` green (`test_consistency.py` needs `torch`, so run it in the install venv).
- `app.yml` linux job: `cargo test -p kafka_app_core`, clippy (Linux and the windows-gnu cross check), the cross build, and
  `node tools/shot_app.js` with no console error.
- `app.yml` windows job: MSVC release build, every test and clippy, the smoke start, the speak mode, the lifecycle test (one app,
  show and exit events, Quit, the job), and `install/tests/reinstall_checks.ps1`: a clean reinstall over a simulated 0.12.2 install
  with the real exe (one app process, two tasks with the new definitions and no 5-minute trigger, the old shortcuts gone, models,
  settings and lexicon kept, a whole venv is kept and a half-made one removed, a junction in the old code is not followed, uninstall removes the exe, its shortcut and both tasks).
- `kit-tools.yml` (`tools/tests`, `get_kafka_test.ps1`), and `tools/kit.py verify` in `kit.yml` checks that the kit carries
  `app/Koaxia TTS.exe`.
- `install/tests/ui_checks.ps1` renders every screen with zero `ui-warn:*`; `install/tests/installer_checks.ps1`; bridge `cargo test`.
- Hygiene: pure ASCII `.ps1`, LF endings, no personal paths, author `TJX <TJX@Ngage.com>`, no co-author trailer.

**OWNER'S LIVE CHECKS** (open; on the owner's Windows PC with an RTX GPU, on an alpha kit built from the phase branch):

- [ ] 1. Update from an installed 0.12.2, 0.12.3 or 0.13.x (in `C:\Program Files\KafkaTTS`) with the update banner or
  `get-kafka.ps1`. After the install: Task Manager shows exactly one `Koaxia TTS.exe` (from `C:\Program Files\Koaxia TTS`), no
  `True Kafka TTS.exe`, no `powershell` running `helper-ui.ps1`, no `pythonw` running `kafka_tray.py`. Task Scheduler shows exactly
  two KafkaTTS tasks: "KafkaTTS Server" with no triggers, and "KafkaTTS Tray" at logon running `Koaxia TTS.exe --minimized`; no
  5-minute trigger anywhere. The Start menu has one Koaxia TTS folder with the app and the guide, and no "Kafka voice" folder or old
  names ("Kafka voice tray", "True Kafka Voice Studio", "True Kafka TTS"). `C:\Program Files\KafkaTTS` is gone. The voice models
  are still there (no new 4.5 GB download, no Python rebuild), `lexicon.txt` edits are kept, and the player's name is kept.
- [ ] 2. WoW speaks with the Kafka voice after the update (`/sp`, Spoken Players Kafka).
- [ ] 3. Sign out and in: one tray icon, the app hidden in the tray, the server starts.
- [ ] 4. Quit from the tray: no `Koaxia TTS.exe` and no python process left; a WoW line uses the backup voice; opening the app
  starts the voice again.
- [ ] 5. Check for updates from the tray and from the top bar button: on the newest kit the banner says Up to date. Switching to
  Stable and back works and is remembered after a restart of the app.
- [ ] 6. (Optional) On a PC or VM without WebView2, the installer offers the runtime, and the app opens after it.
- [ ] 7. Free VRAM, and swap 1.7B -> 0.6B -> LuxTTS: only one worker PID, and VRAM drops to that model's size.
- [ ] 8. Right-click the tray: the menu shows its hover highlight in dark and light Windows mode.
- [ ] 9. Uninstall removes the exe, the Start menu entry and both tasks.
- [ ] 10. The window: rounded corners, the thin cyan hairline and a soft shadow, beside a screenshot of the 0.12 window; clicks on
  the transparent margin do nothing; dragging and the window buttons work; the tray menu is rounded too.
- [ ] 11. Voice tab: a test line speaks in the Kafka voice; Stop and Esc stop it mid-line; the meter, the equaliser and the threads
  move with her voice. Alt+F4 (and X) while she speaks hides the window and stops the line.
- [ ] 12. The hero runs smoothly at the monitor's refresh rate (120 or 144 fps on a fast screen), at rest and while she speaks, with the
  GPU near idle when nothing moves; minimised or in the tray, Task Manager shows no GPU or CPU use from the app.
- [ ] 13. The live readout's CPU and GPU numbers match Task Manager's within a few points; after Free VRAM it says no model is
  loaded.
- [ ] 14. The taskbar and Alt+Tab icon takes the state's ring colour (blue-violet ready, amber loading or backup, red offline).
- [ ] 15. Started at logon (in the tray), the tray's Check for updates opens the window with the update banner checking.
- [ ] 16. In the app, Ctrl+R, Ctrl+P and Ctrl+F do nothing and F5 still refreshes; a right-click shows no browser menu, but in the name,
  message and search fields it still offers Cut, Copy and Paste.
- [ ] 17. WoW tab, with WoW and Spoken Players installed: step 01 says INSTALLED and names the game versions with the addon. Rename
  `Interface\AddOns\SpokenPlayers` and press F5: ADDON MISSING (amber); rename it back and press F5: INSTALLED. Step 03's voice
  tag matches the name WoW lists in `/sp`.
- [ ] 18. WoW tab: Copy /sp then paste in WoW chat gives `/sp` (the button reads COPIED /sp for about 2 s); ADDON PAGE / CURSEFORGE
  opens the Spoken Players page in the default browser; Edit lexicon opens `server\lexicon.txt` in Notepad, and a saved edit
  applies to the next spoken line.
- [ ] 19. Health tab after the install: "All 6 checks passed". Create `HKCU\Software\Wine` and press F5: row 6 fails with its reason
  and "5 of 6 checks passed. Run Kafka Doctor."; delete the key, F5: all pass. The pipeline line shows the installed port.
- [ ] 20. Health tab tools: Kafka Doctor and Voice console open their consoles and run; Open logs opens Explorer on
  `%LOCALAPPDATA%\KafkaTTS`; Simulate WoW speaks in the Kafka voice. The tray's Run Kafka Doctor and Test voice open the same.
- [ ] 21. Health tab: the ACTIVE tag follows the server (the GPU card, naming the loaded model, while Qwen is ready; Backup while it
  loads or Piper speaks; Auto-wake when it is stopped). Hidden in the tray with the Health tab open, no checks run until the
  window is shown and the tab opened again or F5 pressed.
- [ ] 22. Start an update while a line is being spoken: the line stops and the install is not held up by the app.
- [ ] 23. Models tab: Use LuxTTS, then speak a few lines (a test line and in WoW). She is still clearly Kafka with the short
  4.75 s reference clip (`refs\kafka_ref_short.wav`). If she sounds wrong, record your own 4 to 5 s clip under the same
  names. Then Use Qwen3-TTS 1.7B again.

When all of these pass and the owner says so: `gh workflow run kit.yml -f version=v0.13.0 -f channel=alpha` (the owner runs it).

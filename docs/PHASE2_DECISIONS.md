# Phase 2: decisions and status

The owner's decisions for the Rust app (Alpha 0.13.0), dated, and a short status per cluster. Every Phase 2
cluster checks its work against this file and `docs/PHASE2_PLAN.md`. Where the two disagree, the newer dated
decision here wins. New decisions go at the end of their section with the date, and are sent to every active
Phase 2 work session.

## Baseline (2026-12-11)

### Product

- **Name.** The app is "True Kafka TTS". Never "Voice Studio" in anything a user sees: window titles, captions,
  tooltips, tray tip, notifications, installer pages. (Internal names such as the AppUserModelID
  `TJX.TrueKafkaTTS.VoiceStudio` and `Stop-VoiceStudio` stay, per plan decision 6.)
- **One app.** The tray is built in, like Steam. No separate tray program.
- **Stack.** Phase 2 is a Rust host on Tauri 2 with WebView2. Phase 3 (ONNX in-process via the `ort` crate) is later.
- **No 21+ gate** unless the owner decides to add one.

### Look

An improved version of today's app, not a new design. The spec is the `HERO:BEGIN..HERO:END` and
`KIT:BEGIN..KIT:END` blocks in `install/helper-ui.ps1`.

- Window 1224x700. A frosted glass column 676 px wide on the left blurs a live copy of the stage. The hero is
  on the right, art UniformToFill and right-aligned.
- Layer stack: clean plate, her shadow, the back half of the threads, Kafka (art through the mask), a rim
  light, the front half of the threads, near motes.
- Mouse parallax depths in art px: Plate 4, Shade 6, Dust 7, Aura/Back/Fig/Front 11, Near 20.
- Slow camera drift towards Focus, a glitch cross-fade on a scene change, threads calm at rest that follow
  her voice.
- Motion stops when Windows animations are off, or the window is minimised or hidden.
- Improve smoothness (GPU stage at 60 fps), the glass and the edges.

### Art and threads

- Seven rainy scenes in `install/assets/kafka_hero_lace_*`, each with `_clean.jpg` (Kafka painted out) and
  `_mask.png` (her alpha outline).
- Threads fitted to each pose, as data per hero. `$HeroSpec` in `helper-ui.ps1` is the starting data,
  including threads round limbs and props such as the microphone.
- Tests equal to `install/tests/test_ui_design.py`: at least 30% of each far half beside her, the two ends of
  a far half not both inside her, at least 20% of the near half crossing her, no two scenes share a thread.
- Go further on the GPU: threads that hug her silhouette, and a helix on the runway.
- Exam heartbeat: a light runs down the stethoscope tube and pulses on the chestpiece.

### Security

- `server/kafkatts/guard.py` refuses browser origins except `GET /health`. The UI calls the local server only
  from the Rust side (plan decision 2).

### Lifecycle

- Quit leaves no app, server or worker process, and leaves `app-quit.flag` so a WoW line won't restart the
  server.
- Nothing restarts the app except logon and the Start menu.
- The server task has no triggers: on demand only, with no 5-minute repeat.
- Free VRAM and idle unload end the worker; the next line wakes it.

### Versions and installer

- Alpha 0.12.3 is the PowerShell one-app build, released.
- Alpha 0.13.0 is the Rust app. Its installer first removes everything earlier kits left, found by task name,
  process command line and shortcut name, never by old paths, then installs clean.
- It keeps the downloaded models, registry settings, `server\lexicon.txt` and the logs.

### Repo rules

- Commit as `TJX <TJX@Ngage.com>`, with no `Co-Authored-By` trailer.
- No real names, no `C:\Users\<name>` paths and no AI tool names in committed files.
- `.ps1` files are pure ASCII with LF endings. The KIT block stays identical in all three screens.
- Scratch files go outside the repo.
- Never push to `main`, and never run the `kit.yml` release workflow, without the owner's explicit OK.

### Working rules

- Every phase and cluster gets its own new work session. Never archive one.
- Sessions review their own work with review skills and agents rather than waiting for the owner.
- Never use reward-driven, self-scoring or evaluator-loop prompt optimisation.
- Run sessions on the model the owner set, at high effort.

## Owner decisions after the baseline

None yet.

## Rulings between clusters

Settled from the plan and this log, without the owner.

- 2026-12-11. One Windows registry helper in `app/core/src/win/`. C3 pushed `win/settings.rs` (PlayerName,
  TokenKey, voice name). C2 needs `QuitWithoutAsking`, `TrayHintShown` and the HKLM launch values: it adds
  them to the same module (or a shared low-level reader both use) rather than a second registry wrapper.

## Status

Last check: 2026-12-11 14:20 UTC.

| Cluster | State | PR | Open issues |
| :-- | :-- | :-- | :-- |
| C1 Scaffold and CI | Done, merged | #13 (merged) | The "Voice Studio" caption came in here; C3 fixes it |
| C2 Host lifecycle | Working, nothing pushed | - | Share the registry module with C3 |
| C3 Frame and Voice tab | Working | branch pushed, no PR | "Voice Studio" in `app/ui/index.html` lines 66 and 119, `app/ui/js/main.js` lines 24 and 87 |
| C7 Hero stage | Working, nothing pushed | - | - |
| C4 WoW and Health | Not started (needs C3) | - | - |
| C5 Models | Not started (needs C3) | - | - |
| C6 Updater and installer | Not started (needs C2) | - | - |
| C8 Parity audit | Not started (needs C2 to C6) | - | - |
| Phase branch | Draft into `main`, CI green at `4b8ee41` | #12 | Goes to `main` only after ALPHA_TODO section 10 and the owner's OK |

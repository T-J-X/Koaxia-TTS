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
- Cluster sessions merge their own green PRs into the phase branch. The merge orchestrator handles conflicts
  and refused merges. Nothing goes to `main` or merges #12 until ALPHA_TODO section 10 passes and the owner
  says so.

### Working rules

- Every phase and cluster gets its own new work session. Never archive one.
- Sessions review their own work with review skills and agents rather than waiting for the owner.
- Never use reward-driven, self-scoring or evaluator-loop prompt optimisation.
- Run sessions on the model the owner set, at high effort.
- 2026-12-11. Each cluster runs its review with the best agents and every review skill it has. The
  owner's list (SKILLS.md: the visual-review skills, design-critique, accessibility-review, rust-review,
  rust-skills, and the CLUSTER_PROMPT checklist) is not in the repo or the work containers yet. Until it is,
  each cluster runs, before it merges: `/code-review` at high effort, `/simplify`, `/security-review`, and
  separate review subagents for Rust (safety, error handling, clippy-clean), accessibility (keyboard, focus,
  contrast, reduced motion) and design (screenshots from `tools/shot_app.js` against the KIT and HERO
  spec). The PR says which reviews ran and what they changed.
- 2026-12-11. Clusters get the skills and agents their work needs for UI and UX design, speed and the TTS:
  - UI clusters (C3, C4, C5, C7): frontend-design, design-critique, accessibility-review, VectorLab motion,
    reduced-motion and keyboard checks, and a visual review of the `tools/shot_app.js` renders.
  - Speed (C2, C7, and C5's metrics): rust-performance and rust-concurrency, plus a review agent that
    measures (frame time, idle CPU, memory) instead of guessing.
  - TTS (C2, C3's speak mode, C5): a subagent briefed on `server/`, `bridge/` and the phase 1 parity tests.
  - Everyone: `/code-review` and a Rust review agent; `/security-review` for C2 and C6 at least.
  These plugins load only once the owner enables them. Until then the reviews in the entry above stand in.

## Owner decisions after the baseline

- **2026-12-11. Glass stays, controls go modern.** Keep the opaque frosted glass column as it is. Buttons,
  text and animations must look modern: clean buttons with clear hover, press and focus states, crisp
  readable type, short eased transitions (no bounce, no long fades). This refines "an improved version, not a
  new design": the layout, glass, palette and state colours stay; the controls on the glass are redone.
  Owner: C3 (frame and Voice tab) sets the controls in `kit.css`; C4 and C5 use them as they are.
- **2026-12-11. Lightweight.** The app must stay light. Working targets until measured otherwise: no new UI
  framework or bundler; nothing moves or polls while the window is hidden or minimised; one WebGL context;
  the stage may drop below 60 fps when nothing changes rather than burn GPU; idle CPU while hidden near zero.
  Every cluster; C8 measures it.
- **2026-12-11. Threads intertwine with her.** The threads must weave round the character: passing behind and
  in front of her body and limbs along their length, not rings floating beside her. This makes "threads that
  hug her silhouette" a requirement for C7, not a stretch goal. The four thread tests stay.
- **2026-12-11. Live CPU, GPU and loaded model.** The app shows CPU usage, GPU usage and which model is
  loaded (or that none is, after Free VRAM or idle unload). Placement (orchestrator's call, the owner can
  change it): a compact live readout in the frame, visible on every tab, with more detail on the Models tab.
  Read natively by the Rust host (CPU from system times, GPU utilisation and dedicated memory from the Windows
  GPU performance counters, so any vendor works), not by spawning `nvidia-smi`. The loaded model comes from
  the server through `core::server_api`. Poll about every 2 s, only while the window is visible. Owners:
  C3 puts an empty slot for it in the frame markup; C5 adds `core` metrics, the command and fills the slot
  and the Models tab detail.

## Rulings between clusters

Settled from the plan and this log, without the owner.

- 2026-12-11. One Windows registry helper in `app/core/src/win/`. C3 pushed `win/settings.rs` (PlayerName,
  TokenKey, voice name). C2 needs `QuitWithoutAsking`, `TrayHintShown` and the HKLM launch values: it adds
  them to the same module (or a shared low-level reader both use) rather than a second registry wrapper.

## Status

Last check: 2026-12-11 14:10 UTC.

| Cluster | State | PR | Open issues |
| :-- | :-- | :-- | :-- |
| C1 Scaffold and CI | Done, merged | #13 (merged) | The "Voice Studio" caption came in here; C3 fixes it |
| C2 Host lifecycle | Working, nothing pushed | - | Share the registry module with C3 |
| C3 Frame and Voice tab | Working | branch pushed, no PR | "Voice Studio" in `app/ui/index.html` lines 66 and 119, `app/ui/js/main.js` lines 24 and 87; modern controls and the stats slot (2026-12-11) |
| C7 Hero stage | Working, nothing pushed | - | Threads must intertwine with her (2026-12-11) |
| C4 WoW and Health | Not started (needs C3) | - | - |
| C5 Models | Not started (needs C3) | - | Owns the live CPU, GPU and model readout (2026-12-11) |
| C6 Updater and installer | Not started (needs C2) | - | - |
| C8 Parity audit | Not started (needs C2 to C6) | - | - |
| Phase branch | Draft into `main`, CI green at `4b8ee41` | #12 | Goes to `main` only after ALPHA_TODO section 10 and the owner's OK |

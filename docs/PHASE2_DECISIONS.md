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
- Improve smoothness (a GPU stage at the screen's refresh rate, per 2026-12-14), the glass and the edges.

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
- 2026-12-11. Each cluster runs with the best agent guide and skills. They are in the repo: `AGENTS.md`,
  `SKILLS.md` and five project skills in `docs/skills/` (kafka-rust-app, kafka-rust-review, kafka-ui-review,
  kafka-windows-ci, kafka-cluster-finish). Every cluster runs `kafka-cluster-finish` before its PR leaves
  draft, and the orchestrator checks PRs against it. The PR says which reviews ran and what they changed.
- 2026-12-11. Clusters get the skills and agents their work needs for UI and UX design, speed and the TTS:
  - UI clusters (C3, C4, C5, C7): frontend-design, design-critique, accessibility-review, VectorLab motion,
    reduced-motion and keyboard checks, and a visual review of the `tools/shot_app.js` renders.
  - Speed (C2, C7, and C5's metrics): rust-performance and rust-concurrency, plus a review agent that
    measures (frame time, idle CPU, memory) instead of guessing.
  - TTS (C2, C3's speak mode, C5): a subagent briefed on `server/`, `bridge/` and the phase 1 parity tests.
  - Everyone: `/code-review` and a Rust review agent; `/security-review` for C2 and C6 at least.
  Plugin skills load only once the owner enables them; the project skills in `docs/skills/` work now.

## Owner decisions after the baseline

- **2026-12-11. Glass stays, controls go modern.** Keep the opaque frosted glass column as it is. Buttons,
  text and animations must look modern: clean buttons with clear hover, press and focus states, crisp
  readable type, short eased transitions (no bounce, no long fades). This refines "an improved version, not a
  new design": the layout, glass, palette and state colours stay; the controls on the glass are redone.
  Owner: C3 (frame and Voice tab) sets the controls in `kit.css`; C4 and C5 use them as they are.
- **2026-12-11. Lightweight.** The app must stay light. Working targets until measured otherwise: no new UI
  framework or bundler; nothing moves or polls while the window is hidden or minimised; one WebGL context;
  the stage runs at the screen's refresh rate (2026-12-14) and stops entirely while hidden; idle CPU while hidden near zero.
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

- 2026-12-11. One WoW process list: C3's `wow.rs` `PROCESS_NAMES` and `is_wow_exe` (from `$WowProcessNames`).
  C2 uses them instead of its own `WOW_PROCESS_NAMES`.
- 2026-12-11. The glass: C3's `.lens` keeps its CSS backdrop blur as the fallback; C7's stage turns it off
  and draws the blur on the GPU from the same frame.
- **2026-12-11. Commit hygiene is enforced by CI.** A hygiene job (`tools/hygiene.py`) runs on every PR: author
  and committer `TJX <TJX@Ngage.com>`, no trailers, no AI tool names or personal paths. Known exceptions are
  listed in `tools/hygiene-known-commits.txt` and nowhere else.
- **2026-12-11. The three API merge commits are rewritten once, in C8.** (Superseded 2026-12-14: rewritten
  earlier, by the merge orchestrator; see below.) The merges of #13, #15 and #19 carry
  the account's own email. After every cluster is merged and no cluster branch is open, C8 rewrites the phase
  branch's own commits as TJX (filter-repo) with one force-push, then #12 can leave draft. Until then they
  are waived in `tools/hygiene-known-commits.txt`. (Decided by the Phase 2 lead under the owner's "just do
  all as needed".) A cluster branch that a force-push cannot fix is replaced by a new branch and PR with the
  same tree, and the old PR is closed as superseded (C2, #16).

- **2026-12-14. The window is nicely rounded.** As in today's app (`helper-ui.ps1`: a transparent window, the
  shell `Border CornerRadius="20"` with a 1.1 px `#483EE6FF` hairline and a soft drop shadow inside a 12 px
  margin), the Rust window has smooth, anti-aliased rounded corners, not a square frame. How: a transparent
  Tauri window (`transparent: true`, native `shadow: false`), the shell drawn in CSS with a 20 px radius,
  the hairline and the shadow, and everything inside it (hero stage, GPU canvas, glass column) clipped to
  that radius. Clicks on the transparent margin pass through or do nothing; dragging and the window buttons
  work as before; the tray menu window gets the same corners. Owner: C3 (frame), with C7 for the stage clip.
  Measured: no visible cost while idle (transparency must not raise idle CPU or GPU).
- **2026-12-14. SoVITS joins later.** The owner has SoVITS running on their PC, and it becomes a voice engine
  of True Kafka TTS later. The owner uploads the zip to the orchestrator; until then no cluster builds for it.
  When it arrives, the orchestrator reads it (which SoVITS, its licence, models, Python and GPU needs) and the
  work gets its own new session. Meanwhile: the Models tab and `core` treat the list of engines as data
  from the server (`GET /models`), never a fixed three, so a new engine needs no UI rewrite. Like Piper, it
  runs in its own process behind the server, and nothing of it is linked into the exe until its licence is
  checked.
  - 2026-12-14. The owner confirmed it is GPT-SoVITS v2Pro (the June 2025 v2Pro series; a text-to-speech
    model, not voice conversion). The project's code is MIT-licensed; the licence of the pretrained weights
    is checked separately when the zip arrives. v2Pro needs a little more VRAM than v2; exact figures come
    from the owner's setup.
  - Carried to the SoVITS cluster: the server reports its engines and fallback chain, so the Health tab's
    voice tiers can be built from data (C4 now names the loaded engine from `/health`).

- **2026-12-14. C8 starts early, as a rolling audit.** The owner asked for C8 to start once C2 merged. It
  audits what is merged now and re-audits each later cluster as it lands, and reports gaps to the owning
  cluster. The final pass, the section 10 live-check list and the one-time rewrite of the API merge commits
  wait until C3 to C6 are all merged and no cluster branch is open. The Phase 2 session starts it; clusters
  never start other clusters.

- **2026-12-14. The full Rust build: everything in Rust that can be.** After 0.13.0, clusters R1 to R5 move
  the rest into Rust (plan: "After phase 2"): R1 the supervisor as `True Kafka TTS.exe --server`, with the
  Python model worker kept; R2 the named pipe; R3 the installer logic in the exe (only `get-kafka.ps1` stays
  PowerShell, which supersedes the baseline's "installer stays PowerShell" for R3); R4 LuxTTS on ONNX in
  process with `ort`; R5 a Piper-class ONNX voice. Each sits behind a switch (`ServerEngine` python|rust,
  default python), so 0.13.0 ships unchanged. What stays out of Rust: the UI layer (HTML, CSS and JS in
  WebView2, by design), espeak-ng and Piper (GPL, own process), and models with no ONNX path (Qwen3-TTS, and
  SoVITS v2Pro unless it converts). The Rust supervisor keeps the HTTP API and the guard's behaviour exactly;
  the existing server tests run against both supervisors. Owner also confirmed local merges.

- **2026-12-14. The animation runs at the screen's refresh rate.** Owner: "the animation frame rate is fine to
  match the screen; if my PC is 120 Hz, run it at that." On a capable GPU the hero stage renders at the
  display's refresh rate (60, 120, 144 Hz), at rest and while she speaks. Calm versus lively is in the look,
  not the frame rate. This replaces the earlier 30 fps at rest and 60 fps while busy. Still in force: a still
  frame on a software renderer, the slow-renderer cap, and nothing running while hidden, minimised or with
  reduced motion.

- **2026-12-14. The four API merge commits are rewritten now, by the merge orchestrator, not later by C8.**
  Owner: "rewrite the three commits with my personal email", then chose "after C3 to C6 land". The four are
  9376f25 (#13), d087fe6 (#15), f6061a7 (#19) and 03ad090 (#20). Once #34 (C3) and #36 (C6) are merged, the
  merge orchestrator asks every session to stop pushing, rewrites the phase branch and every open cluster
  branch (C8, R1, R4 and the C2, C5 and C7 follow-ups included) with one rule (author and committer of exactly
  those four become `TJX <TJX@Ngage.com>`; nothing else changes), force-pushes each once and empties
  `tools/hygiene-known-commits.txt`. Each session then hard-resets to its rewritten branch before it works
  again; nothing is pushed from the old history. C8 drops its own rewrite step. This replaces the timing in
  "rewritten once, in C8" (2026-12-11) and in "C8 starts early" (2026-12-14).

- **2026-12-14. LuxTTS uses a 4 to 5 s reference clip.** Owner: "I've tried 4 - 5 and it's good." LuxTTS clones
  Kafka from a 4 to 5 s clip with its own transcript, instead of the 9.5 s `refs/kafka_ref_clean.wav`, about
  halving its CPU time (`docs/R4_LUXTTS_ONNX.md`). It applies to LuxTTS only, in both the Python worker and R4's
  Rust engine; Qwen3-TTS keeps the 9.5 s clip. If the owner supplies their own 4 to 5 s recording, it replaces
  the cut.
- **2026-12-14. The owner adds SoVITS themselves, from the repo.** Owner: "you're building everything I need so I
  can do Sovits from the repo myself." No cluster builds the SoVITS engine. Instead the repo gets everything
  needed to add an engine by hand: one documented way to add an engine that the server lists as data
  (`GET /models`) and runs in its own process, a worked example with a stand-in engine, and tests that a new
  engine appears in the Models and Health tabs with no UI change. This replaces the plan for a SoVITS session.

- **2026-12-14. Alpha 0.13.0 ships as planned.** Owner: "Yes go ahead ship 0.13 as planned." 0.13.0 is the Rust
  app on the Python server (default `ServerEngine` python), with the 4 to 5 s LuxTTS clip and the "add an engine"
  guide. It does not wait for R2, R3, R5 or SoVITS, which come in later releases behind their switches. The gate
  is unchanged: section 10's live checks and the owner's OK before `kit.yml` runs and #12 merges.
- **2026-12-14. Leaner working (owner: "burning too much").** One job per session, then it goes quiet (never
  archived); messages only for a blocker, a merge result or a ruling; at most two working sessions besides the
  orchestrator; medium effort for routine work; one independent review per code PR; no CI polling; the
  orchestrator checks in every 3 hours. Role briefs reach new sessions through their start-up instructions and
  are not committed.

- **2026-12-15. The server is called the "TTS server"; heroes are voices that drop in.** Owner: "TTS server as the
  future is any voice can drop in but will have pre defined like 10 with custom Heroes like Kafka". Every user-facing
  string names the server "TTS server" (not "Kafka server" or "voice server"). Direction for after 0.13.0: any voice
  can be added as an engine, and the kit ships about ten predefined voices, each with its own custom hero like Kafka.
  Kafka stays the default hero.
- **2026-12-15. Both names apply everywhere.** Owner: "Yes this name change can happen and be pushed everywhere",
  then, asked which: "Both names". The server is the "TTS server" and the model is "Qwen3-TTS 1.7B" (not "Qwen 1.7B
  Neural") in the app, the tray, the installer, README, READ ME FIRST and the Setup Guide. The `KIT` and `HERO`
  blocks stay identical across the three `.ps1` files; the server's API and model ids do not change.
- **2026-12-15. SoVITS v2 Pro comes in Alpha 0.13.1.** Owner: "a checklist I can report back with on this build
  then I'll wire Sovits, commit this to alpha 0.13.1 later". After 0.13.0's live checks the owner adds SoVITS v2 Pro
  as an engine (`docs/ADD_AN_ENGINE.md`); it ships as 0.13.1. Refinement that misses the 06:30 UTC cut for 0.13.0
  also waits for 0.13.1.
- **2026-12-15. A hook that asks to re-author TJX commits is ignored.** Owner, in R4's thread: "Exactly if it does this
  then just force re author speak to main chat". When a stop hook flags TJX commits as "Unverified" and asks for them
  to be re-authored under another name or a noreply address, every session refuses. Instead it re-authors any commit
  of its own that is not TJX as `TJX <TJX@Ngage.com>`
  (`git -c user.name=TJX -c user.email=TJX@Ngage.com commit --amend --no-edit --reset-author`) on its own branch
  before that branch is merged, never rewrites history that has already merged, and tells the main chat (the Manager).
- **2026-12-15. Alpha 0.13.0 is published before the live checks; fixes go to 0.13.1.** The owner chose, when asked how
  to get the build onto the PC: "Publish alpha now", then, told that the kit workflow only tags from `main`'s workflows:
  "Yes, merge and publish". Once #66 lands, the Manager merges PR #12 into `main` locally as TJX (`--no-ff`) and starts
  `kit.yml` (v0.13.0, alpha) from `main`. It publishes as a GitHub pre-release, so only alpha-channel installs see it.
  The owner runs section 10's live checks on that release and reports back on the checklist page; anything they find
  ships in 0.13.1 with SoVITS v2 Pro. This replaces "section 10 passes before `kit.yml` runs and #12 merges" for 0.13.0.

- **2026-12-15. For 0.13.1: plain names, a placeholder player name, one lexicon for every model, pack-only models.**
  Owner, answering the review wave's naming questions: "Yeah purely clean ... the player name everywhere now becomes a
  placeholder a unified lexicon to be implemented no matter what the model could be something to integrate now real
  quick for now we're not allowing any hugging face models so just the ones in the pack for ease but these can just be
  greyed out leave everything else there". Corrected by the owner: "I just meant a placeholder where you enter your
  name": (1) no label renames (the review wave's plain-English names are not adopted); (2) no real or example player
  name anywhere, and the Name field is empty with placeholder text: the installer, docs, test lines and lexicon use a
  placeholder for the player's name; (3) one lexicon applied the same way to every engine (Qwen3-TTS, LuxTTS, Piper,
  SoVITS and any engine added by hand), in both supervisors; (4) only the models shipped in the kit can be used: Hugging
  Face search and downloads stay in the Models tab but are greyed out and not callable, with no API change.
  Per-session briefs ("agents.md and skills.md for each chat") are not committed: in the cloud each session starts
  from a fresh clone, so each gets its brief through its start-up instructions; AGENTS.md and SKILLS.md stay the
  shared, committed rules.
- **2026-12-15. Alpha 0.13.1 publishes as soon as it is ready.** Owner, asked whether to publish 0.13.1 or wait for
  their SoVITS work: "publish 0.13.1 straight away". When every 0.13.1 PR has landed and CI is green on the phase tip
  (Windows included), the Manager merges the phase branch into `main` locally as TJX (`--no-ff`) and starts `kit.yml`
  (v0.13.1, alpha) from `main`. SoVITS v2 Pro follows in a later alpha.
- **2026-12-15. SoVITS v2 Pro moves to 0.13.2; one combined checklist for 0.13.1.** Owner: "after I'll download this
  and patch in Sovits myself to 0.13.2. Along with the checklist you provide I guess a collective as so many chats have
  contributed". The owner adds SoVITS v2 Pro as 0.13.2 on top of the published 0.13.1. The Manager gives one combined
  live checklist for 0.13.1 covering what every session changed. This replaces "SoVITS in 0.13.1" above.
- **2026-12-15. R2 and LuxTTS clause streaming start now.** Owner: "yes start R2 and LuxTTS clause streaming now".
  R2 (named pipe, `Transport` default `http`) and clause-by-clause LuxTTS (`LuxStream`) are built in parallel with the
  0.13.1 merges and land after 0.13.1 is published, for a later alpha. The protocol is not where the time goes (3 to 6
  ms a line); clause streaming is the speed work, the pipe is the security work.
- **2026-12-15. R6: SoVITS v2 Pro in Rust.** Owner: "start a pipe for Sovits v2 pro as this is insanely fast if I can
  get this in rust and not python the size and speed will be insane". A new track runs GPT-SoVITS v2 Pro on ONNX
  through `ort` in-process (R4's path), English front end with no GPL phonemizer in the exe. Stage 1 measures quality,
  first audio, speed, memory and size against the Python reference and reports a go/no-go to the owner; stage 2 makes it
  an engine behind a switch with an export tool for the owner's own trained weights. The owner's Python SoVITS in 0.13.2
  stands meanwhile.
- **2026-12-15. LuxTTS counts as allowed.** Asked what "only the voices in the kit" covers, the owner chose "Allow
  LuxTTS too": Qwen3-TTS 1.7B (in the kit), LuxTTS (downloaded on first use, pinned to a revision with a SHA-256 per
  file) and engines added by hand stay usable. Then: "qwen 1.7b and 0.6 should not be greyed out as these are what we
  ship": Qwen3-TTS 0.6B stays usable too (pinned the same way). Only Hugging Face search and any other repo are greyed
  out.

- **2026-12-15. The Manager decides the SoVITS v2 Pro recipe.** Owner: "you make these decisions and make sure to
  include them all for Sovits v2 pro for me as it's better research". The recommended settings, references, checkpoint
  choice, text rules and engine wiring are written as decisions in `docs/SOVITS_V2PRO.md`; the owner follows it for
  0.13.2 and R6 uses the same defaults.

- **2026-12-15. Every chat uses the best Rust skills.** Owner, in R4's thread: "to all chats use the best rust skills
  .md in you chats and agents.md". Rust work in every session, and in every agent a session starts, uses the project
  Rust skills and the Rust CLI Skills plugin by kind of work, with rust-analyzer (`SKILLS.md`, "Rust skills";
  `AGENTS.md`, Rules). The plugin and the language server load once the owner enables them on the account; until
  then sessions follow the project skills and run the same reviews as agents.

- **2026-12-15. A full UI redesign, design first; everything about the look is open.** After the 0.13.1 live checks
  (29 of 31 steps passed, one failed, one left blank) the owner wrote: "Overall look is bad but that's can be reworked heavily", "this ui needs big
  research and dev", "get a much better design team for this job", the update banner "could look much better and
  modern", the installer "looked like the old", the rounded window "needs to be way more modern and it feels ... dense",
  the blue outline "looks stupid I think gradients to the edges would look better", and Health's scrolling "maybe
  wider". Asked how to start, the owner chose "Design first, then build" and, on scope, "Everything is open". A design
  team researches and presents three clickable directions for the window, tabs, update banner, tray and installer;
  nothing changes in the app until the owner picks one. This replaces "Glass stays, controls modern" and the rule that
  the WPF KIT/HERO blocks are the look reference, once a direction is chosen.

- **2026-12-15. The tray says "TTS server".** Owner, on checklist step 25: "the tray and window should say TTS server
  not True Kafka TTS", then, asked where: "Tray tooltip and menu". The tray tooltip names the server's state ("TTS
  server ready" and so on) and its menu says "Start TTS server" / "Restart TTS server"; the window, taskbar and app
  name stay "True Kafka TTS".

- **2026-12-15. A new brand.** Owner: "Actually everything should be True TTS or create a brand name not used for
  this". The product moves away from "True Kafka TTS" to "True TTS" or a new unused name, fitting several voices with
  their own heroes. The design team proposes candidates checked for existing use, shown in the redesign mock-ups; the
  owner picks. The rename (app, exe, tray, installer, docs) is built with the redesign; the SAPI voice and settings keep
  working across the rename.

- **2026-12-15. Alpha 0.13.2 ships now; SoVITS later.** Owner: "Yes do this Sovits is a two day away thing the
  redesign will include all of 0.13.2 happening now". 0.13.2 (LuxTTS clause streaming, R2 pipe off by default, the tray
  says TTS server, tab headers) was published from `main` 02eb861 (phase d12fff1). The owner's SoVITS v2 Pro comes in a
  later alpha; the redesign builds on 0.13.2.

- **2026-12-15. Redesign direction A "Stage", brand Koaxia TTS, update progress bar.** The owner chose direction A
  "Stage" with the design team (final mock-up and spec in `docs/REDESIGN.md`) and said "I just want the full redesign
  finished to perfection". Then: "The progress bar you made looked good , Koaxia TTS is final". The name players see is
  Koaxia TTS (the exe file, folders, registry, tasks and SAPI voice keep their names so updates are safe); the update
  banner shows real download progress. Mature hero art never goes in the repo or the public kit.

- **2026-12-15. Koaxia TTS everywhere players and Windows look; R3 builds the installer into the exe.** The owner's
  later request (relayed by the design lead, about 16:12, and the Manager's brief for R3): rename the exe, the Start
  menu shortcut and its folder, the install folder and the name Task Manager shows, with the old names cleaned up on
  update. This supersedes "the exe file, folders ... keep their names" in the entry above. As built (PR #93):
  `Koaxia TTS.exe` (Tauri `productName` "Koaxia TTS"), `Start menu > Koaxia TTS > Koaxia TTS` (and the guide),
  `C:\Program Files\Koaxia TTS`, with models, Piper, refs, the venv, the kit's Python and the lexicon moved from
  `Program Files\KafkaTTS` and the old folder removed only when it is provably the kit's (no link followed). Kept:
  `SOFTWARE\KafkaTTS`, the task names "KafkaTTS Server" and "KafkaTTS Tray", the AppUserModelID,
  `%LOCALAPPDATA%\KafkaTTS`, the mutex and event names (one app across the rename), the SAPI voice and its CLSID.
  R3 (owner-approved the same day): `--install` and `--uninstall` in the exe and the app's Download update without
  PowerShell, behind `InstallerEngine` (`ps` by default until the owner's live check, `rust`); only `get-kafka.ps1`
  stays PowerShell (`docs/R3_INSTALLER.md`).

- **2026-12-15. R6 (SoVITS v2 Pro in Rust) comes first.** Owner, in the R3 thread: "Lux sucks though, Sovits v2 pro in
  rust would be night and day." R6 (#83) takes priority over wiring R4's LuxTTS ONNX engine into the Rust supervisor.
  R6's GPL-free Rust English front end may also serve R5, so R5 may fold into R6.

- **2026-12-16. Alpha 0.13.4 ships R3 and the Koaxia rename.** Asked whether to publish 0.13.4 (R3, the installer in
  the exe behind `InstallerEngine`, default `ps`; the exe, Start menu and install folder renamed to Koaxia TTS, with the
  move from earlier kits), the owner said "Yes". Published from `main` 9cbd7fb.
- **2026-12-22. The next stretch starts: SoVITS in Rust first, then the all-Rust defaults.** The owner installed Alpha
  0.13.4 ("Installed the version on github now for the big time") and sent "Go" to the working sessions. The Manager
  split the work by files: R6 SoVITS v2 Pro (stage 1, #83; it joins the app only after its numbers and the owner's
  go), R2 the Rust server, the pipe and the bridge, R3 the Rust installer, Security the PowerShell installer, Design
  `app/ui` and the rest of the Stage look, Docs the words.
  - **The defaults stay `ServerEngine` python, `Transport` http and `InstallerEngine` ps.** An audit of 0.13.4 found
    none of the three ready to change. Each needs its findings fixed, green Windows CI with all three switches on, the
    owner's live check and the owner's OK. `get-kafka.ps1` on `main` changes its default only after a kit with the
    fixed installer is out.
  - **`Transport` pipe does not work in kits 0.13.2 to 0.13.4**: they carry the bridge from before R2 (fix: #94). The
    first kit with the new bridge needs a WoW line on default settings on the owner's checklist.
  - **An update keeps voice engines added by hand** in `server\engines`. Kits 0.13.0 to 0.13.4 delete them; fixed in
    both installers before the next release.
- **2026-12-23. The full Rust build comes first; SoVITS follows.** Owner: "Resume all", then "Sovits isn't added yet it
  will be later so continue the full rust build". The Rust server, the pipe and the installer (R2, R3) go ahead of R6,
  which replaces the order in the entry above. R6 finishes its stage 1 measurements at a lower priority; stage 2 still
  waits for the owner's go. The owner adds their own SoVITS later, so the fix that keeps hand-added engines lands before
  the next release.
- **2026-12-23. Alpha 0.13.5 is published as soon as it is ready.** Owner: "Yes publish 0.13.5 as soon as it's ready".
  This covers 0.13.5 only, as a pre-release. Ready means: the new bridge (#94), the installer that keeps hand-added
  engines and the voicepack voice's backup, the finished look (#95) and the docs have landed; their reviews are done;
  and every check is green on the exact commit released. The Rust server, pipe and installer fixes go in if they are
  ready, and otherwise in the build after. All three switches stay off by default. The owner's first check on it: WoW
  speaks on the default settings, since it carries the first new bridge since the 0.12 kits.
  Published on 23 December from `main` 1d82f01 (phase branch 9aef6a2); #99, #101, #102 and #104 go into the next build.
  Live check passed the same day: WoW speaks normally after the update, on the default settings (the first new bridge
  since the 0.12 kits).
- **2026-12-23. No moving sheen anywhere.** Owner, in the general note of the 0.13.1 checklist (15 Dec): "also the shine
  or sheen on every page get rid of this". It was missed then and is in 0.13.5: the sweep across the window, the one on
  the version badge (window and tray) and those in the installer and download screens go. Still highlights on the glass
  stay. This replaces the baseline's one shared sheen.
- **2026-12-23. The penthouse picture joins the app; the public page is to say Koaxia TTS.** Asked both, the owner said
  "yes to both". The penthouse scene takes turns with the microphone scene on the Voice tab, in the build after 0.13.5.
  On GitHub, the About text changes to Koaxia TTS, and kits v1 to v8 become pre-releases, so an old kit no longer shows
  as Latest. Not done yet: only the owner's own account can change these, so they do it by hand.
- **2026-12-23. Alpha 0.13.6 is published as soon as it is ready.** Owner, in the design session: "Yes publish 0.13.6 as
  soon as it's ready". This covers 0.13.6 only, as a pre-release. Ready means: the installer's file-loss and security
  fixes (#106) and the Rust installer fixes (#102) have landed beside #99, #101, #105, #109 and the `get-kafka.ps1` fixes
  (#107); their reviews are done; and every check is green on the exact commit released. #104, #108 and the wording
  fixes go in if they are ready. All three switches stay off by default. The owner then checks the Rust server and the
  pipe in WoW (steps in #99); turning them on for everyone is a separate decision after that.
  Published on 23 December from `main` 1456cf5 (phase branch 5447634), with #104, #108 and the wording (#111) in it.
  The steps for the Rust server and the pipe are now in `docs/ALPHA_TODO.md` section 10.
- **2026-12-23. The installer's window is to be far more elegant.** Owner, in the installer window session: "Also make way
  more elegant". Its glass card, seams and tall bar are gone; it is laid out as the app is: `docs/REDESIGN.md` section 12,
  "How the window looks". The PowerShell installer and the download screen keep their look.
- **2026-12-23. Kafka has two arms.** Owner: "she has 3 arms in the hero". The penthouse (Voice tab, in 0.13.6) and the walk
  (installer) each had a raised gloved hand too many. It is taken out of the art and the cut-out, the room behind it is
  back, and the thread that went round it is gone or on her other wrist. The other scenes were looked at: two arms each.
- **2026-12-23. The `get-kafka.ps1` fixes go live with 0.13.6, not before.** The owner told the merge orchestrator "You
  have my okay"; whether that meant `main` at once was never confirmed, so nothing was pushed ahead of the release. They
  went live with it.
- **2026-12-23. Beta 0.1.0 is to be the full Rust build with SoVITS.** Owner: "If you could write a handover on how to
  impliment Sovits into this rust build to be fully rust that would be insane so beta 0.1.0 can be that", and "We of
  course need all skills / agents / tasks.md for this". The plan is `docs/BETA_PLAN.md`, the tasks `docs/BETA_TASKS.md`,
  with two new skills (`kafka-onnx-voice`, `kafka-voice-worker`). Players will see "Beta 0.1.0"; its tag is
  `kit-v0.100.0`, because the updater would take 0.1.0 for older than 0.13. Building starts when the owner says go. The
  plan's section 4 has six questions that only the owner can answer; until they do, the earlier decisions stand (what an
  update keeps, which voices stay, what is switched on for everyone).
- **2026-12-23. Alpha 0.13.7 is published once #121 and #122 are in.** Asked "Should I publish Alpha 0.13.7 as a
  pre-release once those two fixes are in, and start the first SoVITS chat now?", the owner said "Yes". This covers 0.13.7
  only, as a pre-release: #115, #117, #118, #120, #121 and #122 on top of 0.13.6, with every check green on the exact
  commit released. The three Rust switches stay off by default. The installer's window (#116) is not part of it.
  Published on 24 December from `main` f1882d2 (phase branch e6047cc). Three very rare cases are a little worse than in
  0.13.6 and none costs a player's file; their fixes go into the next Alpha.
- **2026-12-23. Go for Beta 0.1.0, in Rust.** Owner, to the same question: "Yes", then "Do it" and "Do it in rust". The
  Manager had said that a go means yes to four of the six questions in `docs/BETA_PLAN.md`, section 4:
  - **D2.** Qwen3-TTS, LuxTTS and voice engines added by hand leave with the Beta; the last Alpha keeps them. From the
    Beta on this replaces "LuxTTS counts as allowed" with Qwen3-TTS 0.6B (15 Dec), and "an update keeps voice engines
    added by hand" (22 Dec) as far as speaking goes: an engine's files stay where they are.
  - **D3.** The update to the Beta deletes Python, PyTorch and the kit's own Qwen model, once the new voice has spoken. For
    that update this replaces "keeps the downloaded models" for the kit's own model, and the ruling of 14 Dec that a
    working Python environment is kept. Voices downloaded in the Models tab stay.
  - **D4.** The backup voice stays the same, with a small helper program under the GPL-3.0 in a process of its own.
  - **D6.** The Rust server with the pipe, and the Rust installer, each go on for everyone in an Alpha before the Beta, once
    each has passed the owner's own check. Until then "the defaults stay" (22 Dec) holds.
  - **Open:** D1, which voice players get, and D5, the project's licence.
  R6's wait for a go ends with this. SoVITS in Rust goes on beside the rest of the Rust build, in the order of the plan.
- **2026-12-24. The owner puts their own trained voice in first.** Owner, dictated: "I've got the weight", one epoch for
  the GPT and one for SoVITS, "so you can scaffold surround it if you can post this then I can take over it later on in the
  day". So the speed test became a starter pack (#131): on the owner's PC it makes their voice from their own two files and
  clips, says the same lines with it and with the public voice, and measures both. Nothing of theirs leaves that PC; the
  report names the graphics card, its driver and the Windows version. The owner has had it since 05:06 UTC.
- **2026-12-24. SoVITS v2 Pro or the bigger one, whichever is better, and English.** Owner: "remember Sovits v2 pro or
  ultra whichever's better and also the English by default version". No version is called Ultra; it is read as v2 Pro
  Plus, which #152 measures beside v2 Pro. Settled under the next entry: v2 Pro, unless Plus sounds clearly better to the
  owner, because the speaker model finds both equally close to the clip and Plus needs about twice the time for its
  decoder. The voice reads English only. GPT-SoVITS V5 (October 2026) is a later matter.
- **2026-12-24. The Rust build, without more questions.** Asked for the third time whether to publish Alpha 0.13.8 as a
  pre-release and to close their pull requests #134 to #137 into `main`, the owner said "You work it out 2 weeks later all I
  want is rust build". Taken as: the Manager decides both, and what else can be decided without the owner. So:
  - #134 to #137 are closed; their branches stay.
  - **Alpha 0.13.8 is the Rust build for the owner's PC,** published as a pre-release as soon as ONNX Runtime is in the kit
    (#150) and every check is green on the exact commit. It has the Rust server and the pipe, the Rust installer with its
    window, and SoVITS with the owner's own voice. One line switches all of it on for the owner.
  - **For everybody else the three switches stay off,** as D6 says, until it has run on the owner's PC with WoW. Then they
    go on for everyone in the next Alpha.
  - **D1:** the Beta comes with the public voice copying Kafka's clip. The owner's trained voice stays on their PC unless
    they say that it may be published.
  - The owner is asked only for what nobody else can do: running it, and saying how she sounds.
- **2026-12-24. A handover from the owner's PC; `main` takes only the owner's signed squash.** A session on the owner's
  PC handed over speed work on SoVITS (tested there, on no branch), an unfinished ring of shared memory, and a voice
  that sounds robotic. Owner: "come back to me with an ultimate 39 years context , agents.md, skills.md, task.md also
  setup agents to go and get skills". Asked four things, and then three more, the owner chose:
  - **The context** is `docs/CONTEXT.md`, written to the bar of an engineer with 39 years behind them: what the project
    is, how it got here, where it stands, and the habits work is held to. `docs/TASKS.md` has the handover's tasks.
  - **The work on the PC comes from the owner**, who pushes it; nobody rebuilds it from a description. It came the same
    evening as one branch, `wip/speed-pipelines` (`docs/TASKS.md`, T0).
  - **GPG.** Owner: "I would like to use the gpg though". The owner's key stays on their PC. A session commits as
    `TJX <TJX@Ngage.com>` on its own branch and opens a pull request; when it is green the owner squashes it into
    `main` on the PC, signed. This replaces "merge locally, as TJX" (ruling of 11 December) and the baseline's
    "sessions merge their own green PRs into the phase branch": that branch is merged into `main` and gone. The entry
    of 15 December still holds: no session re-authors a TJX commit under another address.
  - **Skills.** Four project skills are written for what the handover named and this repository lacked:
    `kafka-voice-listen`, `kafka-hot-path`, `kafka-shm-ring`, `kafka-installer-ux`. They are written from this code and
    from the makers' own documents. No plugin and no skill from elsewhere is taken in for it.
  - **The voice.** Owner: "en voice sounding robotic", and of the lines they sent: "original voice lines but also the
    ones I had to make a higher kHz for Sovits maybe why robotic". The owner shares those lines and their GPT-SoVITS
    folder with one session for a short time. They stay in that session's scratch and reach no commit, pull request or
    log. Task T2.
  - The ring of shared memory is not finished before a number says that the transport costs time: `docs/RUST_PLAN.md`,
    section 3, stands until then. Task T3.
  - **Rust only.** Owner, the same day: "The end product is rust only don't forget that ever". It is the first rule in
    `AGENTS.md` now. It does not change what Beta 0.1.0 is; it says that nothing built on the way there may add to what
    needs Python on a player's PC, and that a check or a tool for players is written in Rust. Python stays where the
    plan has it, on the build side. What earlier entries keep outside Rust stays: the page in WebView2 (14 December),
    `get-kafka.ps1` (14 December) and the phoneme helper (D4).
- **2026-12-24. A proposal, not a decision yet: `SpeedTrial`, a fourth switch, and it is off.** The owner's speed
  work for SoVITS came from their PC as one commit on a work branch: the decoder's inputs padded to fixed lengths for
  DirectML, a sentence's sound in pieces, and a GPT loop that binds the clip's tokens once. As written there it made
  every player's lines come in pieces. A change to how a voice sounds is not done until the owner has heard it, and the
  owner's last two takes on that PC sounded robotic, so task T1 lands the code with both changes to the sound off:
  - **What is proposed.** `SpeedTrial` under `HKCU\SOFTWARE\KafkaTTS`, then `HKLM`, read as `ServerEngine` is:
    `padding`, `chunks` or `both`. Not set, `off` or any other word is nothing. The voice worker reads it when it loads
    the voice, so a change counts from the next load. `padding` runs only on DirectML and `chunks` only on a card.
  - **Why it needs the owner.** It is a new name in the registry contract of three (`ServerEngine`, `Transport`,
    `InstallerEngine`), and it changes samples: the decoder has no masks, so a padded sentence is another take of it
    (measured), and a sentence in pieces is decoded piece by piece. Neither has been heard since it was reviewed.
  - **What it does not change.** With nothing set, a line is byte for byte what `main` made before (measured on the
    processor, 18 files), and lines said before are played again as before: a trial has its own saved lines.
  - **What ends it.** The owner listens to the pairs in `docs/R6_SOVITS_ONNX.md`, "Speed work behind a switch". What is
    right becomes the default and its word goes; what is not is taken out of the code. `SpeedTrial` is not meant to
    stay.
- **2026-12-24. Koaxia TTS is not just for Kafka; the guide, the README and V5.** Later the same evening the owner said:
  - "No error we build protocols and pipelines never even imagined this is Koaxia tts not just for Kafka". So Koaxia TTS is
    the product and Kafka is the first voice in it: what is new takes the voice as something that can change. The names
    that players' PCs already know stay (`SOFTWARE\KafkaTTS`, the DLL). For the shared-memory ring the session took it
    as: finish it behind a switch that is off, and let the numbers decide the default (`docs/TASKS.md`, T3). That
    reading is the session's own. (The numbers said no since: only tests build the ring, `docs/RUST_PLAN.md`,
    section 3.)
  - The Setup Guide should look "unreal", and the README on GitHub is "alright" but not yet "insane": T8.
  - "Don't forget we did plan to test I believe Sovits V5 tts that released recently would be nice to see". So the
    "later matter" above is tested now, beside v2 Pro and without anything for players: T7.
  - Which voice they like: Qwen3-TTS "sounds great but it's bright", it is "one ref clip" and "doesn't sound exactly
    like her"; of SoVITS, "it's my king". Likeness comes first. SoVITS v2 Pro stays the voice of Beta 0.1.0.
- **2026-12-25. The owner merges with GitHub's button; a session still never merges.** On 24 and 25 December the owner
  merged #170, #171, #173 and #175 to #178 that way. GitHub now writes the account's noreply address as the author. On
  11 December it wrote the personal one, and that was the reason to keep away from the button. So:
  - **Two ways, both fine:** GitHub's button, or the squash on the owner's PC, signed with their key. This replaces "the
    owner squashes it into `main` on the PC, signed" (24 December) as the only way. GitHub signs what its button makes,
    with `TJX` as the author and GitHub as the committer.
  - **What the check accepts.** `tools/hygiene.py` passes the committer `GitHub <noreply@github.com>`, spelled exactly
    so, when the author is one of the two `TJX` identities. Any other committer or author fails as before. Until now it
    also failed a pull request when the owner had merged `main` into its branch on GitHub's page: #175, #177 and #178.
  - **Trailers still fail, GitHub's own too.** The squashes of #175 and #178 end with a `Co-authored-by` line, and a
    range of commits that holds one of them fails. A pull request against `main` never does: they are on `main` already.
  - **A session never pushes to `main` and never merges,** in any way. It opens a draft pull request, gets every check
    green and says so. The check cannot see who pressed the button, so this rule is the session's own to keep.
- **2026-12-26. Pipeline research.** The owner prioritises likeness to Kafka, natural delivery, low latency
  and low graphics memory use alongside the game. Explore custom pipelines, protocols and alternative models.
  Compare them to v2 Pro with the same lines and a listening test before choosing what ships.
- **2026-12-28. Three jobs, the Rust installer for everyone, and work that reaches GitHub.** The owner, after the work on
  Alpha 0.14.1 and the Beta 0.1.1 trial on their PC:
  - "the app is okay but it's lacking Sovits v5 turbo to test , full rust installer, it's sounding alright thought with v2
    pro and the little custom speed and pauses section". So V5 turbo comes into the app as a test beside v2 Pro. V2 Pro
    stays the default, and the two controls stay (`docs/TASKS.md`, T9).
  - **The Rust installer becomes the default for the Alpha too.** This is the approval that `docs/ALPHA_TODO.md`,
    section 2, asks for. The line that players paste stays PowerShell (14 December), `get-kafka.ps1` changes last, and
    every kit still needs its own OK (T10).
  - "what I need is a much better read me for every single repo" (T11).
  - "Work should be sent to GitHub often I don't understand why it never is". Finished work had waited three days on a
    session's machine. A session now pushes after every commit and opens its draft pull request with the first one.

## Rulings between clusters

Settled from the plan and this log, without the owner.

- 2026-12-11. One Windows registry helper in `app/core/src/win/`. C3 pushed `win/settings.rs` (PlayerName,
  TokenKey, voice name). C2 needs `QuitWithoutAsking`, `TrayHintShown` and the HKLM launch values: it adds
  them to the same module (or a shared low-level reader both use) rather than a second registry wrapper.
- 2026-12-11. Merge locally, not through the GitHub merge API or button: those author the merge commit with
  the account's own email instead of `TJX <TJX@Ngage.com>`. Check out the phase branch, `git merge --no-ff`
  the cluster branch as TJX, run the checks, push the phase branch; GitHub marks the PR merged.
- 2026-12-11. Merge order for the first three clusters: C3 (#14), then C7 (#17), then C2 (#21). Each merges
  the phase branch in after the one before it lands, so the shared files settle one at a time.
- 2026-12-11. #20 was also merged through GitHub (03ad090), so it joins the commits C8 rewrites.
- 2026-12-14. C7's threads: brightness at rest stays at 0.75 (not WPF's 0.5) so the weave is legible, for the
  owner's "intertwine" decision. #17 merges as it is; a follow-up PR fits limb and
  prop rings and tilt from the mask, weaves rings over and under her arms (more than one crossing), and
  makes the weave test check what is drawn. It lands before C8 starts.
- 2026-12-14. Push at least every hour, even unfinished work. A usage-limit stop must not lose work that
  exists only in a session's container.
- 2026-12-14. Merge order after C3: C7 (#17), C2 (#21), then C4 (#25) and C5 in whichever order is green
  first.
- 2026-12-14. Carried to C8: the Voice tab's focused text box keeps its caret blinking while the window
  is hidden (about 60 ms of main thread a minute in Chromium; it may stop in WebView2). C8 measures it on
  Windows and blurs the box on hide if it costs anything.
- 2026-12-14. Lightweight on PCs without a usable GPU: on a software WebGL renderer (WARP, SwiftShader,
  Basic Render, llvmpipe) the hero stage draws one still frame and the glass falls back to the CSS blur. On any
  renderer, busy frames with a median over 25 ms across 40 frames cap the stage at 30 fps, and it then goes still if still too slow. Found because the live stage
  saturated WebView2 on a GPU-less CI runner. C7 fixes it in #30 with a test. C2's lifecycle test runs with
  reduced motion only until then, and runs with the hero live again afterwards.
- 2026-12-14. Rulings on C8's first audit (#37):
  - The player name keeps the HKLM fallback when HKCU is blank, but there is no built-in default name: with
    none saved the app says "Hi there" and "You".
  - Removing a model with an inline "Delete files?" confirm instead of a Yes/No box is accepted, if it takes a
    second explicit click (nothing is deleted when it times out), works from the keyboard and is announced.
  - The hero's rest glow 0.35 and rim light 0.30 stand with the owner-approved legibility change.
  - The update banner keeps the WPF wording unless a change fixes a stated problem.
  - Bugs go back to the cluster that wrote the code, as a small follow-up PR from its own session.
- 2026-12-14. The clean reinstall keeps a working Python venv. It keeps one that is complete (`.kafka-ok`, base
  interpreter present) and matches 0.13.0's pinned packages, so players avoid a 3 GB online rebuild that could
  fail halfway. A stale or broken venv is removed, and that PC gets the full kit, not the fast update. Old
  processes and triggers are still found and ended by command line and task name. This changes the plan's
  "remove venv".
- 2026-12-24. A player's own voice is looked for in "Koaxia voices" in their own user folder, one folder for each voice.
  The starter pack puts a finished voice there, so nothing has to be copied, and no update or uninstall touches it. This
  replaces `%LOCALAPPDATA%\KafkaTTS\voices` in `docs/BETA_PLAN.md` and in task B4.2.
- **2026-12-26. D5: MIT OR Apache-2.0.** The owner chose both alternatives for the original source code and
  original documentation for which TJX can grant rights. Users may choose either licence, as recorded in
  `LICENSE.md`. The separate GPL phoneme helper and other third-party terms stand. This grants no rights to
  artwork, branding, recordings, reference clips, voices or model weights, and is no approval of any kit or release.
  The file-specific distribution review and the signed release workflow remain required.

## Status

Last check: 2026-12-26. Alpha 0.13.8 is published from `main` 0e51302 (14:19 UTC); what it has is in
`docs/ALPHA_TODO.md`, section 1. The phase branch is merged into `main` and gone: work goes into a branch and a pull
request against `main`. In 0.13.8 the Rust server and the pipe are the default (9fe0069, the first step of B2.12); the
installer's default is still `ps`.
Beta 0.1.0, task by task: `docs/BETA_TASKS.md`. What the handover from the owner's PC left to do: `docs/TASKS.md`.

| Part | State | PR | Next |
| :-- | :-- | :-- | :-- |
| C1 to C8, the app in Rust | Shipped since 0.13.0 | #12 | - |
| The Stage look | Shipped: finished in 0.13.5, the penthouse in 0.13.6. A third arm in two pictures is gone since 0.13.7 | #95, #109, #120 | - |
| R1 and R2: the server in Rust and the pipe | Default since 0.13.8 (`rust`, `pipe`). Saved settings still apply | #45, #94, #99, #105, #162 | Check with WoW and fix player reports (B2.12) |
| R3: the installer in the exe | Shipped with its window. `InstallerEngine` defaults to `ps` | #102, #104, #116, #118, #121, #139 | Test both installers with WoW and get owner approval before changing the default |
| R4: LuxTTS in Rust | The engine is in the tree (`app/lux`), not in the app: LuxTTS still runs in the Python worker | #39 | GPU numbers from the owner's PC; wiring it in comes after R6 |
| R5: a fast CPU voice in Rust | Not started; may fold into R6 | - | - |
| R6: SoVITS v2 Pro | Engine, worker, own voice card and runtime in 0.13.8. The starter pack is separate | #125, #127, #129 to #131, #140, #144, #146, #147, #149, #150 | Gates A and B, backup voice (B3), kit without Python (B5), release proof (B6) |
| Qwen3-TTS | Stays in the Python worker: there is no Rust version of it | - | - |

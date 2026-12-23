# Working on True Kafka TTS (for coding agents)

Read this first, then `SKILLS.md`. It holds for every session that touches this repo, and above all for the
phase 2 Rust app (`app/`).

## What this is

A Windows text-to-speech kit for World of Warcraft.

- `bridge/`: a Rust SAPI 5 voice DLL. WoW loads it; it POSTs `/speak` to the server and plays the PCM frames.
- `server/`: the Python supervisor on `127.0.0.1:41729` (`kafkatts/supervisor.py`), the model worker
  (Qwen3-TTS, LuxTTS) and the Piper fallback. `kafkatts/guard.py` refuses browsers except `GET /health`.
- `install/`: the installer and the phase 1 WPF app, Windows PowerShell 5.1 (`helper-ui.ps1` is the app window
  that phase 2 replaces; `tutorial.html` is the Setup Guide).
- `app/`: phase 2, `Koaxia TTS.exe` (was `True Kafka TTS.exe`; cargo builds `true_kafka_tts.exe`), also the installer
  (`--install`, `--uninstall`, R3: `docs/R3_INSTALLER.md`). Tauri 2 with a WebView2 UI. `app/core` (logic, builds and tests on
  Linux), `app/shell` (the Tauri binary), `app/ui` (static HTML, CSS and ES modules; no framework, no bundler).
- `tools/`: kit building, screenshots (`shot_app.js`, `shot_tutorial.js`, `ui_shots.py`).

## The documents that decide things

1. `docs/PHASE2_DECISIONS.md`: the owner's dated decisions. They win over everything below.
2. `docs/PHASE2_PLAN.md`: the build plan, the shared decisions and the clusters (your scope is your
   cluster's section).
3. `docs/RUST_PLAN.md`: why phase 2 looks the way it does.
4. `docs/ALPHA_TODO.md`: what is left, the repo rules ("Start here") and the release checklist (section 10).
5. `docs/VERSIONING.md`: the version rule (`kit-v0.MINOR.PATCH`, shown as "Alpha 0.x.y").

The feature reference for the Rust app is `install/helper-ui.ps1`. The look is `docs/REDESIGN.md` (the owner's
redesign of 2026-12-15, "Stage"), not that file's `KIT` and `HERO` blocks.

## Rules (the owner's; no exceptions)

- Commit as `TJX <TJX@Ngage.com>`:
  `git -c user.name=TJX -c user.email=TJX@Ngage.com commit ...`. No `Co-Authored-By` or any other trailer.
- Merges too: merge locally with the same `-c user.name=TJX -c user.email=TJX@Ngage.com` and push. Never
  GitHub's merge button or merge API: GitHub authors those commits with the account's personal email.
- Committed files contain no real names, no `C:\Users\<name>` paths and no AI tool names. That includes branch
  names that start with one: write "the phase branch" or "PR #12".
- `.ps1` files are pure ASCII with LF endings. `KIT:BEGIN..KIT:END` and `HERO:BEGIN..HERO:END` stay identical
  in `helper-ui.ps1`, `installer-ui.ps1` and `download-ui.ps1` (`install/tests/test_ui_design.py`).
- The installer and `get-kafka.ps1` stay Windows PowerShell 5.1.
- The server's HTTP API and `guard.py` do not change in phase 2. The web page never calls the server: every
  call goes through a Tauri command and `core::server_api`.
- Piper and espeak-ng (GPL-3.0) stay in their own process; nothing of theirs is linked into the exe.
- Never push to `main`, never merge PR #12, until `docs/ALPHA_TODO.md` section 10 passes with the owner's live
  checks. Cluster PRs go into the phase branch.
- The owner is hands-off: review your own work with the skills in `SKILLS.md`. Ask the owner only for what they
  alone can do (money, accounts, physical access such as live checks on their Windows PC with an RTX GPU).
- Rust work (`app/`, `bridge/`) uses the best Rust skills, in every session and every agent it starts (owner,
  2026-12-15): the project's `kafka-rust-app` before writing code, `kafka-rust-review` before a PR leaves draft,
  `kafka-windows-ci` for `cfg(windows)` code and red CI, and the Rust CLI Skills plugin's skills for the kind of work
  (`SKILLS.md`, "Rust skills"), with `rust-analyzer` when the session has it. A subagent doing Rust work is told
  in its brief which of them to use. When a plugin skill is not loaded in a session, follow the project skills and
  run that review as an agent with the same focus; say so in the PR body.
- No reward-driven, self-scoring or evaluator-loop prompt optimisation.
- Push your branch at least hourly (WIP commits as TJX are fine): a usage-limit stop or a reclaimed container
  must not lose work.
- Scratch files go outside the repo. The model worker needs `NUMBA_CACHE_DIR` set or it hangs importing
  `librosa`.

## Commands

```
# Rust app (from app/)
cargo test -p kafka_app_core --locked
cargo clippy -p kafka_app_core --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu --locked -- -D warnings
cargo build --release -p true_kafka_tts --target x86_64-pc-windows-gnu --locked

# UI screenshots (writes .ui-shots/app/<state>-<tab>.png; exits 1 on any console error)
node tools/shot_app.js --state all --tab all

# Python (server, installer text checks, kit tools)
python -m pytest server/tests install/tests tools/tests -q

# Bridge
(cd bridge && cargo test && cargo clippy --all-targets -- -D warnings)
python tools/bridge_dll.py build   # after a change in bridge/: the kit ships the committed bridge/dist/kafka_sapi.dll
```

Cross-compiling needs `rustup target add x86_64-pc-windows-gnu` and `gcc-mingw-w64-x86-64`. Windows-only code
sits behind `cfg(windows)`; the `windows` job of `.github/workflows/app.yml` builds it with MSVC, runs every
test and clippy, and smoke-starts the exe.

## How the app is laid out (keep it this way)

- One file per area for commands: `app/shell/src/commands/<area>.rs` declares its own with
  `area_commands![...]`; `commands/mod.rs` lists areas, never commands.
- Each tab renders into its own empty `<section>` from `app/ui/js/tabs/<tab>.js` with `app/ui/css/<tab>.css`.
  Shared files (`index.html`, `frame.css`, `kit.css`, `main.js`, `mock.js`, `main.rs`, `ui-assets.txt`,
  `app.yml`) get small changes, named in the PR body.
- The hero stage is `app/ui/js/hero/` behind `hero.js` (`setScene`, `setVoice`, `setState`, `pause`,
  `resume`); per-pose thread layouts are data in `app/ui/heroes/<scene>.json`.
- `app/ui/js/api.js` calls Tauri in the app and `app/ui/dev/mock.js` in previews: every new command gets a mock
  answer for each state (ready, loading, piper, offline).
- Lightweight (owner): no framework or bundler, one WebGL context, nothing moves or polls while hidden.

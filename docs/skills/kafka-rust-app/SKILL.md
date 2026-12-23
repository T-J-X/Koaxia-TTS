---
name: kafka-rust-app
description: How to build, change and test the True Kafka TTS Rust app (app/: Tauri 2 host, WebView2 UI). Use before writing any code in app/, adding a Tauri command, a UI tab feature, a Windows API call, or a test for the app.
---

# Building the True Kafka TTS app (app/)

## Before you write code

1. Read `AGENTS.md`, `docs/PHASE2_DECISIONS.md` and your cluster's section of `docs/PHASE2_PLAN.md`.
2. Find the behaviour in `install/helper-ui.ps1` (and `install/common.ps1` for anything it calls). Port the
   behaviour, the names and the user-visible text; improve the look, not the meaning. Note the line numbers
   in your PR body so a reviewer can compare.
3. Decide where each piece goes:
   - Logic that can be tested without Windows or a window: `app/core/src/<area>.rs`, with unit tests in the
     same file or `app/core/tests/`.
   - Win32 calls (registry, processes, Job Object, events, WinVerifyTrust, PDH counters, audio meter):
     `app/core/src/win/`, behind `#[cfg(windows)]`, wrapped in small safe functions that return `Result`.
     Keep a pure function beside each one for the decision it feeds, and test that on Linux.
   - Tauri glue: `app/shell/src/commands/<area>.rs` (thin: parse args, call core, map errors to a short
     user-facing string), `host.rs`, `tray.rs`.
   - UI: `app/ui/js/tabs/<tab>.js`, `app/ui/css/<tab>.css`; shared look in `kit.css`.

## Adding a command

1. In `app/shell/src/commands/<area>.rs`: a `#[tauri::command]` fn, then add its name to that file's
   `area_commands![...]`. Do not edit `commands/mod.rs`.
2. Long or blocking work (HTTP, process start, file scans) runs off the main thread: `async` command with
   `tauri::async_runtime::spawn_blocking`, or a worker thread. Never block the UI thread.
3. Server calls go through `core::server_api` only (loopback Host, JSON content type, short timeouts, the route
   allowlist). Never `fetch()` the server from the page: the guard refuses it.
4. In `app/ui/dev/mock.js` add an answer for the command in every state (ready, loading, piper, offline), so
   `tools/shot_app.js` can render it.
5. If the command needs a new capability or permission, change `app/shell/capabilities/main.json` narrowly.

## UI rules

- Static files only: no framework, no bundler, no npm dependency at runtime. ES modules, plain CSS.
- The look is `docs/REDESIGN.md`; the owner's rules are its section 1 and the `kafka-ui-review` skill. Reuse `kit.css`
  tokens and components; do not invent new colours. State colours: blue ready, amber Piper or resting, red offline,
  grey checking, always with a word, never colour alone.
- Nothing animates or polls while the window is hidden or minimised (`app://visibility`,
  `visibilitychange`), or with `prefers-reduced-motion`. One WebGL context (the hero stage).
- Keyboard: every control reachable and visible on focus; the WPF shortcuts (Ctrl+1..4, F5, Enter, Up and
  Down history, Esc) keep working.
- New art goes in `install/assets` (the only copy in git) and is listed in `app/shell/ui-assets.txt`.

## Test and check (all must pass before a PR leaves draft)

```
cd app
cargo test -p kafka_app_core --locked
cargo clippy -p kafka_app_core --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu --locked -- -D warnings
cargo build --release -p true_kafka_tts --target x86_64-pc-windows-gnu --locked
cd .. && node tools/shot_app.js && python -m pytest install/tests -q
```

Format new files with `rustfmt --edition 2024 <file>`; do not reformat files other clusters are editing
(the tree is formatted in one go in C8).

Then let CI's `windows` job prove the MSVC build, the Windows tests and the smoke start
(see the `kafka-windows-ci` skill). Write the test first when you port a rule from PowerShell: take its
inputs and outputs from the `.ps1` and from the Python tests in `install/tests`.

---
name: kafka-rust-app
description: How to build, change and test the Koaxia TTS Rust app (app/, a Tauri 2 host with a WebView2 UI). Use before writing any code in app/, adding a Tauri command, a UI tab feature, a Windows API call, or a test for the app.
---

# Building the Koaxia TTS app (app/)

## Before you write code

1. Read `AGENTS.md`, `docs/PHASE2_DECISIONS.md` and, for a beta task, its entry in `docs/BETA_TASKS.md`
   (`docs/BETA_PLAN.md` says why it is there). `docs/PHASE2_PLAN.md` is the record of how the app was built.
2. If `install/helper-ui.ps1` (or `install/common.ps1`) has the behaviour, port it: what it does, its names and the
   text people see. Note the line numbers in your PR body so a reviewer can compare.
3. Decide where each piece goes:
   - Logic that can be tested without Windows or a window: `app/core/src/<area>.rs`, with unit tests in the
     same file or `app/core/tests/`.
   - Win32 calls (registry, processes, Job Object, events, WinVerifyTrust, PDH counters, audio meter):
     `app/core/src/win/`, behind `#[cfg(windows)]`, wrapped in small safe functions that return `Result`.
     Keep a pure function beside each one for the decision it feeds, and test that on Linux.
     `app/lux` and `app/sovits` do not depend on core: there a Windows call sits behind `#[cfg(windows)]` in the
     file that needs it (`app/lux/src/card.rs`, `engine.rs`), each `unsafe` block small and with a `// SAFETY:`
     comment.
   - Tauri glue: `app/shell/src/commands/<area>.rs` (thin: parse args, call core, map errors to a short
     user-facing string), `host.rs`, `tray.rs`.
   - UI: `app/ui/js/tabs/<tab>.js`, `app/ui/css/<tab>.css`; shared look in `kit.css`.
   - The server in Rust (`--server`): `app/core/src/server/`, a port of `server/kafkatts/supervisor.py` and what
     it uses. Its answers match Python's byte for byte where they can (`pyjson.rs`). `server/tests` run against
     both servers, and skip the Rust one unless `kafka_supervisor` is built with `--features test-hooks`. For a
     process that speaks, use the `kafka-voice-worker` skill.
   - The installer in the exe (`docs/R3_INSTALLER.md` lists each step, its Rust function and its test): rules in
     `app/core/src/install/`, Windows work in `app/core/src/win/install/`, its window in `app/shell/src/setup.rs`
     and `commands/setup.rs` (its own `generate_handler!` list, `capabilities/setup.json`), previews in
     `app/ui/dev/mock_setup.js`, shots by `tools/shot_installer.js`.
   - The voices on ONNX (`app/lux`, `app/sovits`): the `kafka-onnx-voice` skill.
   - The bridge (`bridge/`, its own workspace): the `kafka-bridge` skill.

## Adding a command

1. In `app/shell/src/commands/<area>.rs`: a `#[tauri::command]` fn, then add its name to that file's
   `area_commands![...]`. Do not edit `commands/mod.rs`.
2. Long or blocking work (HTTP, process start, file scans) runs off the main thread: `async` command with
   `tauri::async_runtime::spawn_blocking`, or a worker thread. Never block the UI thread.
3. Server calls go through `core::server_api` only (loopback Host, JSON content type, short timeouts, the route
   allowlist). Never `fetch()` the server from the page: the guard refuses it. Take the client from
   `HostState::client()` (`app/shell/src/host.rs`), never `Client::new`: with `Transport` `pipe` it uses the
   server's pipe, and TCP then answers only `GET /health`.
4. In `app/ui/dev/mock.js` add an answer for the command in every state (ready, loading, piper, offline), so
   `tools/shot_app.js` can render it.
5. If the command needs a new capability or permission, change its window's file in `app/shell/capabilities/`
   (`main.json`, `tray.json`, `setup.json`) narrowly.

## Adding a crate, a binary or a folder

1. A crate under `app/`: add it to `members` in `app/Cargo.toml` and commit `app/Cargo.lock` (CI builds `--locked`).
2. `app.yml` then checks its format, cross-lints it and, on Windows, tests and lints it. No Linux job tests it: add
   `cargo test -p <name> --locked` and `cargo clippy -p <name> --all-targets --locked -- -D warnings`, as `lux.yml`.
3. A feature is built only where a step names it (`test-hooks`). A parity test with no weights skips and passes.
4. GPL code, or a panic rule other than the app's (`panic = "abort"`): a top-level folder with its own `Cargo.lock`,
   as `bridge/`. Only `hygiene.yml` runs for it: add a workflow (`paths`, format, test, clippy), a `.gitignore` line.
5. A program players get: build it in `kit.yml`, carry it in `tools/make_kit.sh`, add it to `REQUIRED` in
   `tools/kit.py` and `$KitFileNames` in `install/common.ps1` (or an uninstall leaves it); both installers copy it.
6. Such a program, or a mode of the exe: rows in `install/tests/process_vectors.txt` (skill `kafka-voice-worker`).
7. Say where it is: `AGENTS.md` ("What this is"; a folder also in its Rust rule), `SKILLS.md`, the skill that owns it.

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
cargo fmt --all
cargo test -p kafka_app_core --locked
cargo clippy -p kafka_app_core --all-targets --locked -- -D warnings
cargo test -p kafka_app_core --locked --features test-hooks
cargo clippy -p kafka_app_core --all-targets --locked --features test-hooks -- -D warnings
cargo build -p kafka_app_core --locked --features test-hooks --bin kafka_supervisor
cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu --locked -- -D warnings
cargo build --release -p true_kafka_tts --target x86_64-pc-windows-gnu --locked
cd .. && node tools/shot_app.js && node tools/shot_installer.js && python -m pytest server/tests install/tests tools/tests -q
```

CI fails on any file `cargo fmt` would change, in `app/` and `bridge/`. Nothing in the tree pins the Rust version:
CI uses its runner's current stable. Run `rustup update stable` first, or a lint that is new there fails only in CI.

A test stand-in (`KAFKA_APP_TEST_*`, `KAFKA_TTS_TEST_*`) is read only behind the `test-hooks` feature: CI fails a
release exe with those names in it.

For `app/lux` or `app/sovits` also `cargo test -p kafka_lux --locked` and `cargo test -p kafka_sovits --locked`,
with clippy for each (`cargo clippy -p kafka_lux --all-targets --locked -- -D warnings`). Their `parity` tests pass
without comparing anything when the folders named at the top of the test file are not set; a real run also needs
`ORT_DYLIB_PATH` (skill `kafka-onnx-voice`).

Then let CI's `windows` job prove the MSVC build, the Windows tests and the smoke start
(see the `kafka-windows-ci` skill). Write the test first when you port a rule from PowerShell: take its
inputs and outputs from the `.ps1` and from the Python tests in `install/tests`.

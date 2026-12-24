---
name: kafka-rust-review
description: Review checklist for Rust changes in the Koaxia TTS app and bridge (app/core, app/shell, app/lux, app/sovits, bridge/). Use when reviewing your own Rust diff before a PR leaves draft, or when asked for a Rust review.
---

# Rust review for Koaxia TTS

Review the diff against the base (`git diff origin/<base>...HEAD -- app bridge`). Read each changed function
whole, not only the hunk. Report findings as: file:line, what goes wrong, a concrete input or sequence that
triggers it, and the fix. Fix what you find before the PR leaves draft; for a large finding, also add a test
that fails without the fix.

## Correctness

- Every ported behaviour matches its source, or says where and why it differs: `install/helper-ui.ps1` and
  `install/common.ps1` for the app; `install/install.ps1`, `install/uninstall.ps1` and `get-kafka.ps1` for the
  installer (`docs/R3_INSTALLER.md`); `server/kafkatts/*.py` for `app/core/src/server` (skill `kafka-voice-worker`).
  Same inputs, outputs and edge cases (empty, missing registry value, missing file, server down). Name what it
  mirrors in a doc comment.
- No `unwrap()`, `expect()` or indexing that can panic on input from outside: the server's JSON, the registry,
  files, command lines, the page's arguments. A panic in a command or the tray handler takes the app down.
- The exe is built with `panic = "abort"`: a panic in any thread ends the app, the server, the worker or the
  installer. The bridge is built with `panic = "unwind"` and runs inside WoW: the entry points that do the work
  (`SetObjectToken`, `Speak`, the proxy site's write, `fallback::speak`) wrap it in `catch_unwind` and answer
  `E_FAIL`. A new entry point that can panic does the same.
- Errors reach the user as a short sentence and reach `app.log` with detail; nothing is silently dropped unless
  the WPF app dropped it too, with a comment saying so.
- Time: use `Instant` for intervals and inject the clock into policies (`supervise.rs`) so tests control it.
- Strings: Windows paths and command lines quoted correctly; UTF-16 conversions null-terminated; no lossy
  conversion of a path the user can see.

## Windows and unsafe

- Every `unsafe` block is small and has a `// SAFETY:` comment. In `app/core` it lives in `src/win/`; outside it
  only calls that change the environment (`server/voice_worker.rs`, tests). `app/lux` keeps its own in `card.rs`
  and `engine.rs`. `bridge/src` has it throughout; its older files lack the comment, and what is added there gets
  it.
- Handles are owned by a type that closes them on `Drop` (mutex, events, Job Object, process, registry key,
  PDH query). No handle leaks on early return.
- The Job Object is created with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` and the child is assigned before it can
  start grandchildren (start suspended, assign, resume), or the race is documented and tested.
- Child processes: `CREATE_NO_WINDOW`, explicit working directory, explicit environment changes
  (`__PYVENV_LAUNCHER__`), no shell unless the PowerShell did the same.
- Registry: 64-bit view for HKLM voice tokens; HKCU for the player's settings; read errors are "not set", not
  a crash.
- Named objects keep the phase 1 names (`Local\KafkaTTS-App`, `-Show`, `-Exit`).
- The app never runs elevated and never writes to Program Files. Only `--install`, `--uninstall` and `--update` do
  (`docs/R3_INSTALLER.md`). Three things are started as administrator through `win/elevate.rs`, and Windows asks
  first: the updater (`win/install/fetch.rs`), the installer from its `--setup` window (`win/setup.rs`), and
  Windows' own Notepad for Edit lexicon, only on the registered install folder's `lexicon.txt`. Anything else
  elevated needs a security review.
- Code under `app/core/src/win/install/` runs as administrator. Python, pip, curl and the setups it starts go
  through `python::hardened`; the player's files are read and removed only through the helpers in `sys.rs` that
  never follow a link; nothing is believed from a folder the player can change. Compare with
  `docs/R3_INSTALLER.md`, "Safety checks kept, and the deferred security items fixed".

## Concurrency and the UI thread

- No blocking call (HTTP, process wait, file scan, sleep) on the main thread or in a sync command.
- Shared state behind a `Mutex` is never held across an await or a blocking call; no lock order cycles.
- Pollers stop when the window is hidden and restart when shown; timers do not pile up on repeated show/hide.

## Security

- The page cannot reach the server directly; `server_api` keeps the route allowlist, `Host: 127.0.0.1`,
  JSON content type, no `Origin`, and timeouts. New routes are added to the allowlist only if the HTTP API
  already has them.
- Links and files opened from the page go through the allowlist (`open_link`), never a raw path or URL from
  the page.
- CSP and capabilities stay narrow; a new permission is justified in the PR body.
- The named pipe (`app/core/src/win/pipe.rs`, `bridge/src/pipe.rs`): the server's descriptor allows this user's SID
  alone, the first instance has `FILE_FLAG_FIRST_PIPE_INSTANCE`, remote clients are refused; a client opens at
  `SECURITY_IDENTIFICATION` and checks the server's user before it sends a byte. `owner.rs` and `PIPE_PREFIX` exist
  in both crates: a change to one goes into the other.

## Hygiene

- `cargo fmt --all -- --check` passes in `app/` and in `bridge/`; clippy with `-D warnings` for both targets, and
  `cargo clippy -p kafka_app_core --all-targets --locked --features test-hooks -- -D warnings`; no new `#[allow]`
  without a reason. `KAFKA_APP_TEST_*` and `KAFKA_TTS_TEST_*` are read only behind `test-hooks`: CI fails a release
  exe that holds the names.
- No new dependency without a reason in the PR body; prefer the `windows` crate and std. Check its licence
  (no GPL in the exe) and that `Cargo.lock` is committed.
- Tests: logic tested on Linux; Windows-only behaviour tested in the CI `windows` job.
- No AI tool names, real names or personal paths in code, comments or test data.

---
name: kafka-rust-review
description: Review checklist for Rust changes in the Koaxia TTS app and bridge (app/core, app/shell, bridge/). Use when reviewing your own Rust diff before a PR leaves draft, or when asked for a Rust review.
---

# Rust review for Koaxia TTS

Review the diff against the base (`git diff origin/<base>...HEAD -- app bridge`). Read each changed function
whole, not only the hunk. Report findings as: file:line, what goes wrong, a concrete input or sequence that
triggers it, and the fix. Fix what you find before the PR leaves draft; for a large finding, also add a test
that fails without the fix.

## Correctness

- Every behaviour ported from `install/helper-ui.ps1` or `install/common.ps1` matches it: same inputs, same
  outputs, same edge cases (empty, missing registry value, missing file, server down). Name the PowerShell
  function it mirrors in a doc comment.
- No `unwrap()`, `expect()` or indexing that can panic on input from outside: the server's JSON, the registry,
  files, command lines, the page's arguments. A panic in a command or the tray handler takes the app down.
- Errors reach the user as a short sentence and reach `app.log` with detail; nothing is silently dropped unless
  the WPF app dropped it too, with a comment saying so.
- Time: use `Instant` for intervals and inject the clock into policies (`supervise.rs`) so tests control it.
- Strings: Windows paths and command lines quoted correctly; UTF-16 conversions null-terminated; no lossy
  conversion of a path the user can see.

## Windows and unsafe

- Every `unsafe` block is small, has a `// SAFETY:` comment, and lives in `app/core/src/win/`.
- Handles are owned by a type that closes them on `Drop` (mutex, events, Job Object, process, registry key,
  PDH query). No handle leaks on early return.
- The Job Object is created with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` and the child is assigned before it can
  start grandchildren (start suspended, assign, resume), or the race is documented and tested.
- Child processes: `CREATE_NO_WINDOW`, explicit working directory, explicit environment changes
  (`__PYVENV_LAUNCHER__`), no shell unless the PowerShell did the same.
- Registry: 64-bit view for HKLM voice tokens; HKCU for the player's settings; read errors are "not set", not
  a crash.
- Named objects keep the phase 1 names (`Local\KafkaTTS-App`, `-Show`, `-Exit`).
- The app never runs elevated and never writes to Program Files. Only `--install` and `--uninstall` do
  (`docs/R3_INSTALLER.md`). The app starts two things as administrator, and Windows asks first: an update's installer,
  and Windows' own Notepad for Edit lexicon (`win/elevate.rs`), only on the registered install folder's `lexicon.txt`.
  Anything else elevated needs a security review.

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

## Hygiene

- `cargo fmt --all -- --check` passes, clippy with `-D warnings` for both targets, no new `#[allow]` without a reason.
- No new dependency without a reason in the PR body; prefer the `windows` crate and std. Check its licence
  (no GPL in the exe) and that `Cargo.lock` is committed.
- Tests: logic tested on Linux; Windows-only behaviour tested in the CI `windows` job.
- No AI tool names, real names or personal paths in code, comments or test data.

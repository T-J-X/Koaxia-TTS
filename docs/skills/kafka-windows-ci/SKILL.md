---
name: kafka-windows-ci
description: Prove Windows-only behaviour of the Koaxia TTS app from a Linux machine using GitHub Actions (app.yml windows job), read its logs and artifacts, and fix red CI. Use when code is behind cfg(windows), when a CI job fails, or when you need the built exe or the screenshots from CI.
---

# Windows behaviour through CI

The work machine is Linux. Windows-only code is checked locally by cross-compiling, and proven by the
`windows` job of `.github/workflows/app.yml`, and by `bridge-windows` in `bridge.yml`, `screens` in `ui.yml`,
`windows` in `lux.yml`, `pickers`, `windows`, `server` and `starter-pack` in `sovits.yml`, and `joiner-windows` in
`kit-tools.yml`. Three jobs are named `windows`: the run id in `details_url` tells them apart.

## Locally first

```
rustup target add x86_64-pc-windows-gnu      # once
sudo apt-get install -y gcc-mingw-w64-x86-64  # once
cd app
cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu --locked -- -D warnings
cargo build --release -p true_kafka_tts --target x86_64-pc-windows-gnu --locked
```

This catches type and API errors in `cfg(windows)` code. It does not run it.

For `bridge/` (its own workspace): `cd bridge && cargo clippy --release --target x86_64-pc-windows-gnu -- -D warnings`.
After a change in `bridge/src`, run `python tools/bridge_dll.py build` and commit `bridge/dist`: the Windows
end-to-end steps load that committed DLL, and `bridge-linux` fails when it is not built from the source beside it.

## Tests that run on Windows

- Put a Windows behaviour test where the `windows` job runs it: `cargo test --workspace` (unit and
  integration tests behind `#[cfg(windows)]`), or a step in `app.yml` that starts the exe.
- Drive the exe with test-only switches and environment variables (the port, the registry values, a stub
  server), never an installed kit. The stub server is a tiny Python script named `kafka_server.py` so that
  command-line matching works as it would for the real one.
- Test variables (`KAFKA_APP_TEST_*`, `KAFKA_TTS_TEST_*`) are read only under `#[cfg(feature = "test-hooks")]`; CI
  fails when the exe players get holds their names. Steps that use them go after the "Test build" step of `app.yml`.
  Locally: `cargo clippy -p kafka_app_core --all-targets --locked --features test-hooks -- -D warnings`; hooks
  inside `win` are compiled with the feature only in Windows CI.
- Assert outcomes the owner's live checks care about: one instance, the show and exit events, Quit leaves
  `app-quit.flag` and no server process, killing the exe kills its children (Job Object), no Visual C++
  runtime DLL needed.

## When the checks run

Once for every push to an open pull request; a newer push ends the runs of the commit it replaces, so push as often as
you like and look at the newest commit only. Since 24 December the long ones are started by hand: `sovits.yml` and
`lux.yml` never start by themselves, and `bridge.yml` only on a pull request. `app.yml`, `ui.yml` and `kit-tools.yml`
run on a pull request and on a push to `main`, each only when its `paths` are touched; `hygiene.yml` runs on every
pull request and needs one. A branch without a pull request gets no checks. So a change to `app/sovits`, `app/lux` or
an export tool is not checked until you start its workflow on your branch, and a change to the pipe or the bridge's
source needs `sovits.yml` for its `server` job. To start one:

```
gh api -X POST repos/T-J-X/Koaxia-TTS/actions/workflows/app.yml/dispatches -f ref=<branch>
```

## Reading CI from here (REST only; `gh pr` and GraphQL are not available)

```
gh api "repos/T-J-X/Koaxia-TTS/commits/<sha>/check-runs?per_page=100" --jq '.check_runs[] | [.name,.status,.conclusion,.details_url] | @tsv'
gh api "repos/T-J-X/Koaxia-TTS/actions/runs?head_sha=<sha>&per_page=100" --jq '.workflow_runs[] | [.id,.name,.event,.status,.conclusion] | @tsv'
gh api "repos/T-J-X/Koaxia-TTS/actions/runs/<run_id>/jobs" --jq '.jobs[] | [.id,.name,.conclusion] | @tsv'
gh api "repos/T-J-X/Koaxia-TTS/actions/jobs/<job_id>/logs" | tail -200
gh api "repos/T-J-X/Koaxia-TTS/actions/runs/<run_id>/artifacts" --jq '.artifacts[] | [.name,.archive_download_url] | @tsv'
```

The list of artifacts always works; the zip behind `archive_download_url` comes from a storage host that the work
machine's network may refuse. Job logs are not affected: the WPF screens are printed into the log of `ui.yml` and
read back with `python3 tools/ui_shots.py --out <scratch folder>`.

A re-run of failed jobs, at most once, only to tell a flake from a real failure:
`gh api -X POST repos/T-J-X/Koaxia-TTS/actions/runs/<run_id>/rerun-failed-jobs`.

## Red CI

Find the root cause in the log and fix it. Never skip, disable or quarantine a test to get green, never push an
empty commit to restart CI. A failure is not yours only if it is red on the base branch too; then say so on
the PR and in your report.

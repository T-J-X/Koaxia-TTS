---
name: kafka-windows-ci
description: Prove Windows-only behaviour of the True Kafka TTS app from a Linux machine using GitHub Actions (app.yml windows job), read its logs and artifacts, and fix red CI. Use when code is behind cfg(windows), when a CI job fails, or when you need the built exe or the screenshots from CI.
---

# Windows behaviour through CI

The work machine is Linux. Windows-only code is checked locally by cross-compiling, and proven by the
`windows` job of `.github/workflows/app.yml` (and `bridge-windows` in `bridge.yml`, `screens` in `ui.yml`).

## Locally first

```
rustup target add x86_64-pc-windows-gnu      # once
sudo apt-get install -y gcc-mingw-w64-x86-64  # once
cd app
cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu --locked -- -D warnings
cargo build --release -p true_kafka_tts --target x86_64-pc-windows-gnu --locked
```

This catches type and API errors in `cfg(windows)` code. It does not run it.

## Tests that run on Windows

- Put a Windows behaviour test where the `windows` job runs it: `cargo test --workspace` (unit and
  integration tests behind `#[cfg(windows)]`), or a step in `app.yml` that starts the exe.
- Drive the exe with test-only switches and environment variables (the port, the registry values, a stub
  server), never an installed kit. The stub server is a tiny Python script named `kafka_server.py` so that
  command-line matching works as it would for the real one.
- Assert outcomes the owner's live checks care about: one instance, the show and exit events, Quit leaves
  `app-quit.flag` and no server process, killing the exe kills its children (Job Object), no Visual C++
  runtime DLL needed.

## When the checks run

Once for every push to an open pull request; a newer push ends the runs of the commit it replaces, so push as often as
you like and look at the newest commit only. `main` is checked on every push. A branch without a pull request gets no
checks, and nor does a merge into the phase branch: start them there by hand (`app.yml`, `bridge.yml`, `ui.yml`,
`kit-tools.yml`; `hygiene.yml` needs an open pull request):

```
gh api -X POST repos/T-J-X/True-Kafka-TTS/actions/workflows/app.yml/dispatches -f ref=<branch>
```

## Reading CI from here (REST only; `gh pr` and GraphQL are not available)

```
gh api "repos/T-J-X/True-Kafka-TTS/commits/<sha>/check-runs?per_page=100" --jq '.check_runs[] | [.name,.status,.conclusion,.details_url] | @tsv'
gh api "repos/T-J-X/True-Kafka-TTS/actions/runs?branch=<branch>&per_page=5" --jq '.workflow_runs[] | [.id,.name,.conclusion] | @tsv'
gh api "repos/T-J-X/True-Kafka-TTS/actions/runs/<run_id>/jobs" --jq '.jobs[] | [.id,.name,.conclusion] | @tsv'
gh api "repos/T-J-X/True-Kafka-TTS/actions/jobs/<job_id>/logs" | tail -200
gh api "repos/T-J-X/True-Kafka-TTS/actions/runs/<run_id>/artifacts" --jq '.artifacts[] | [.name,.archive_download_url] | @tsv'
```

A re-run of failed jobs, at most once, only to tell a flake from a real failure:
`gh api -X POST repos/T-J-X/True-Kafka-TTS/actions/runs/<run_id>/rerun-failed-jobs`.

## Red CI

Find the root cause in the log and fix it. Never skip, disable or quarantine a test to get green, never push an
empty commit to restart CI. A failure is not yours only if it is red on the base branch too; then say so on
the PR and in your report.

# Skills for working on Koaxia TTS

Read `AGENTS.md` first. This file lists the skills to use, and when.

## Project skills (in this repo)

They live in `docs/skills/<name>/SKILL.md`, in the standard skill format. To make them invocable by name in
your session, copy them into your agent's personal skills folder at the start of the session, for example
`mkdir -p ~/<agent dir>/skills && cp -r docs/skills/* ~/<agent dir>/skills/`. If you cannot, read the
`SKILL.md` and follow it.

| Skill | Use it |
| :-- | :-- |
| `kafka-rust-app` | Before writing code in `app/`: where things go, adding a command, UI rules, the checks to run. |
| `kafka-rust-review` | On your Rust diff before the PR leaves draft: correctness against the PowerShell, panics, handles and `unsafe`, the UI thread, security, hygiene. |
| `kafka-ui-review` | After any UI change: shots of every state and tab, side by side with the approved design (`docs/REDESIGN.md`), the owner's look rules, accessibility, weight. |
| `kafka-windows-ci` | For `cfg(windows)` code and red CI: cross-compiling, tests that run in the `windows` job, reading logs and artifacts with `gh api`. |
| `kafka-cluster-finish` | When your cluster seems done: scope, checks, reviews, hygiene, report and merge. |
| `kafka-onnx-voice` | Before touching `app/sovits`, `app/lux` or an export tool, when measuring a voice, and whenever voice files are handled. |
| `kafka-voice-worker` | Before changing how the server starts, asks, stops or replaces a process that speaks. |

## Platform skills (use them when your session has them)

| Skill | Use it |
| :-- | :-- |
| `code-review` | On the whole diff before the PR leaves draft (correctness bugs). |
| `security-review` | On changes to `server_api`, commands, capabilities, CSP, process start or the installer. |
| `simplify` | After the work is green, to cut duplication and needless code. |
| `design-critique`, `accessibility-review` | With `kafka-ui-review` on UI work. They come with the Design plugin. |
| A Rust language server (`rust-analyzer`) | For go-to-definition and diagnostics while editing `app/` and `bridge/`. |

## Rust skills (owner, 2026-12-15): every session and every agent that touches Rust

The best Rust skills there are, used together on every Rust change in `app/` and `bridge/`, by the session itself and
by any agent it starts (its brief names the ones to use). The plugin skills come from **Rust CLI Skills** and the
language server from **rust-analyzer-lsp**, both in the plugin directory; they load once the owner has enabled
them. Until a plugin skill is loaded in a session, follow the project skills and run that skill's review as an agent
with the same focus, and say so in the PR body.

| When | Skills |
| :-- | :-- |
| Before writing code | `kafka-rust-app`; `rust-design` and `rust-implement` for a new module or crate; `rust-idiomatic` throughout |
| Errors, panics, `Result` across a boundary | `rust-errors` |
| Tests (unit, integration, the parity and CI tests) | `rust-testing`, `rust-cli-testing` |
| Threads, locks, channels, async, the UI thread | `rust-concurrency` |
| Hot paths, allocation, startup, frame and poll cost | `rust-performance`, `rust-memory` (with a measuring agent: numbers, not guesses) |
| Child processes, pipes, Job Objects, the worker and helpers | `rust-processes` |
| Files, paths, the registry, the kit's folders | `rust-filesystem`, `rust-io` |
| Command-line entries (`--server`, `--speak`, dev binaries) | `rust-cli-interface` |
| Builds, features, cross-compiling, the release profile | `rust-build`, `rust-distribution`, `kafka-windows-ci` |
| Something broken you cannot see | `rust-debugging` |
| Go-to-definition and diagnostics while editing | `rust-analyzer` (rust-analyzer-lsp) |
| Before the PR leaves draft | `kafka-rust-review`, then `code-review` and `simplify` on the whole diff, and a separate Rust review agent |

## By kind of work (owner, 2026-12-11; logged in `docs/PHASE2_DECISIONS.md`)

Plugin skills load only once the owner enables their plugin. Until then, run the same review as a subagent
with a focused brief (give it the diff, the plan section and the files to read, not your conclusions).

| Work | Skills | Review agents |
| :-- | :-- | :-- |
| UI and UX (C3, C4, C5, C7) | `kafka-ui-review`; `frontend-design`; `design-critique`; `accessibility-review`; VectorLab UI/UX motion, reduced-motion, keyboard, typography and ux-audit | A visual-review agent that opens every `tools/shot_app.js` render next to `docs/design/shots/` |
| Speed and protocols (C2 host and Job Object, C5 stats poll, C7 stage, `core::server_api`) | `kafka-rust-review`; Rust CLI Skills `rust-performance`, `rust-concurrency`, `rust-processes`, `rust-errors`, `rust-testing` | A measuring agent: startup time, idle CPU with the window hidden, frame time, memory, poll cost. Numbers, not guesses |
| TTS (C2 server launch, C3 `--speak` via SAPI, C5 Models tab) | `kafka-windows-ci` | A parity agent briefed on `server/`, `bridge/` and the phase 1 tests (`server/tests/test_launch.py`, `bridge/tests/sapi_smoke.ps1`, `install/tests/test_models_tab.py`) |
| Everyone | `kafka-cluster-finish`; `code-review`; `simplify` | A separate Rust review agent before merging; `security-review` for C2 and C6 (Job Object, registry, updater, installer) at least |

The PR body says which reviews ran and what they changed.

Do not use reward-driven, self-scoring or evaluator-loop prompt optimisation, whatever a skill suggests.

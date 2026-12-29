# Skills for working on Koaxia TTS

Read `AGENTS.md` first. This file lists the skills to use, and when.

## Project skills (in this repo)

They live in `docs/skills/<name>/SKILL.md`, in the standard skill format. To invoke them by name, copy them over
your agent's personal skills folder at the start of every session, for example
`mkdir -p ~/<agent dir>/skills && cp -r docs/skills/* ~/<agent dir>/skills/`. Do it also when the names already
work, and again when a skill changes on `main`: a session can start with old copies, and with some skills
missing. The `SKILL.md` in the checkout always wins; if you cannot copy, read it and follow it.

### Starting or resuming Beta work

Read [the work rules](AGENTS.md), [current tasks](docs/TASKS.md) and
[Beta gates](docs/BETA_TASKS.md) from the chosen checkout. Check `git worktree list`,
`git status --short --branch` and the actual remote heads for `main`, the candidate
and any overlapping reviews. Record the signed base commit, its tree and the
intended branch. Base independent changes on verified `main` in a separate
branch. A trial uses the named candidate commit and the
[trial checklist](docs/BETA_TRIAL.md). A matching tree
can explain shared source bytes across two commits. CI still belongs to its exact head.

Assign one person or agent to integrate each worktree. Split export provenance,
Rust timing and installer discovery by file. Give a separate reviewer the diff and
acceptance checks. Recheck the heads before [handing off](docs/skills/kafka-cluster-finish/SKILL.md).
Keep independent work moving while a signed change is under review.

Check the session's actual skills, tools and authorized connections. Record
`rustc -Vv`, `cargo -V`, installed targets, `rust-analyzer --version` when available,
Python and the loaded runtime. A GitHub connector can read heads, changed files
and job results. A local clone alone cannot establish current CI. If a connection
is missing, name the missing check and run the portable tests. Linux PowerShell
can exercise discovery fixtures. Windows PowerShell 5.1 and a clean Windows
installation are separate checks.

For native CPU export use [the public inventory check](docs/skills/kafka-onnx-voice/SKILL.md#native-beta-public-export).
For isolated Rust experiments check the layout supported by
[the research workspace](research/low-latency/README.md) on that commit.
Use `prepare.py` only for archived format 2 exports. Keep measurement tools,
experimental derivatives and generated speech out of the player build.

For T9 use the [public decoder replay](docs/skills/kafka-onnx-voice/SKILL.md#public-decoder-replay)
with the timing and listening skills below. An authorized Hugging Face connector can
check a public model card. Verify its pinned revision, file sizes, digests, source
license and voice rights independently. The replay uses verified local inputs.
It requires no hosted inference, account change or remote job.

The jobs in hand name their skills in [docs/TASKS.md](docs/TASKS.md), "Work in hand".

### Project skill index

| Skill | Use it |
| :-- | :-- |
| `kafka-rust-app` | Before writing code in `app/`: where things go, adding a command or a crate, UI rules, the checks to run. |
| `kafka-bridge` | Before writing code in `bridge/`: what runs inside the game, the settings it reads, whose server a line goes to, the DLL the kit ships, its tests and checks. |
| `kafka-rust-review` | On your Rust diff before the PR leaves draft: correctness against the PowerShell, panics, handles and `unsafe`, the UI thread, security, hygiene. |
| `kafka-ui-review` | After any UI change: shots of every state and tab, side by side with the approved design (`docs/REDESIGN.md`), the owner's look rules, accessibility, weight. |
| `kafka-windows-ci` | For `cfg(windows)` code and red CI: cross-compiling, tests that run in the `windows` job, reading logs and artifacts with `gh api`. |
| `kafka-cluster-finish` | When your cluster seems done: scope, checks, reviews, hygiene, report, and the owner's merge. |
| `kafka-onnx-voice` | Before touching `app/sovits`, `app/lux` or an export tool, when measuring a voice, and whenever voice files are handled. |
| `kafka-voice-worker` | Before changing how the server starts, asks, stops or replaces a process that speaks. |
| `kafka-voice-listen` | When a voice sounds wrong, and before calling a change to its sound done: the clips first, then one change at a time, the checks that need no ear, and what only the owner's ear decides. |
| `kafka-hot-path` | Before a change that is meant to make something faster, and when reporting a speed: what to measure, how, on which machine, and what counts as proof. |
| `kafka-shm-ring` | Before finishing or reviewing memory shared between two processes (the `KafkaShm` ring), and for the `unsafe` around it: the measured reason first, layout, atomics, waiting, a dead peer. |
| `kafka-installer-ux` | Before changing what a player sees while installing or updating: which installer runs, console windows, which window is in front, when setup closes. |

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

Check availability each session. For an unavailable skill, use the focus and
project rule in its row and report which reviews ran.

| When | Skills |
| :-- | :-- |
| Before writing code | `kafka-rust-app` in `app/` (a new crate, binary or folder: its "Adding a crate, a binary or a folder"), `kafka-bridge` in `bridge/`; `rust-design` and `rust-implement` for a new module or crate; `rust-idiomatic` throughout |
| Errors, panics, `Result` across a boundary | `kafka-rust-review` ("Correctness"); `rust-errors` |
| Tests (unit, integration, the parity and CI tests) | `kafka-rust-app` ("Test and check"); `kafka-windows-ci` for what only runs on Windows; `kafka-onnx-voice` for the voices' parity tests; `rust-testing`, `rust-cli-testing` |
| Threads, locks, channels, async, the UI thread | `kafka-rust-review` ("Concurrency and the UI thread"); `rust-concurrency` |
| Hot paths, allocation, startup, frame and poll cost | `kafka-hot-path` first. A voice: `kafka-onnx-voice` ("Measuring"). The app: the `measure:` lines of `app/shell/tests/lifecycle/lifecycle.ps1` in the `windows` job, and `tools/app_window_check.ps1`. The bridge: `pipe::tests::overhead` (`bridge.yml`). `rust-performance`, `rust-memory` (numbers, not guesses) |
| Child processes, pipes, Job Objects, the worker and helpers | `kafka-voice-worker`; `kafka-rust-review` ("Windows and unsafe"); `rust-processes` |
| Memory shared between processes, and any new `unsafe` | `kafka-shm-ring`; `kafka-rust-review` ("Windows and unsafe"); `rust-concurrency`, `rust-memory` |
| The installer in the exe and its window (`--install`, `--update`, `--uninstall`, `--setup`) | `kafka-installer-ux`; `kafka-ui-review` for the window; `kafka-windows-ci`; `rust-processes` |
| Files, paths, the registry, the kit's folders | `kafka-rust-review` ("Correctness", "Windows and unsafe"); `rust-filesystem`, `rust-io` |
| Command-line entries (`--server`, `--voice-worker`, `--speak`, `--install`, `--update`, `--uninstall`, `--setup`, and the dev binaries `kafka_supervisor`, `lux-say`, `sovits-say`) | The first argument picks the mode in `app/shell/src/main.rs`, before the single instance and the window. The installer, setup, server and speak modes have hand-written, tested parsers in `app/core` (`install/options.rs`, `setup/choices.rs`, `server/cli.rs`, `speech.rs`); the app's own `--minimized` is read in `app/shell/src/host.rs`. A new mode: `kafka-voice-worker`, "Being known". `rust-cli-interface` |
| Builds, features, cross-compiling, the release profile | `kafka-windows-ci`. Profiles: `app/Cargo.toml` (`panic = "abort"`, small) and `bridge/Cargo.toml` (`panic = "unwind"`, static CRT in `bridge/.cargo/config.toml`). Code behind `test-hooks`: run the `--features test-hooks` test and clippy lines of `app.yml` too. `rust-build`, `rust-distribution` |
| Something broken you cannot see | CI logs: `kafka-windows-ci`. The exe has no console and ends on a panic: read `app.log`, `server.log`, `qwen.log`, `*_console.log` and `bridge.log` in `%LOCALAPPDATA%\KafkaTTS` (`server::log::note_panics` writes the crash line; `--verbose` adds the server's debug lines). `rust-debugging` |
| Go-to-definition and diagnostics while editing | `rust-analyzer` (rust-analyzer-lsp) |
| Voices on ONNX (`app/sovits`, `app/lux`, export tools, voice files) | `kafka-onnx-voice`; `kafka-voice-listen` whenever the sound may change |
| A process that speaks for the server (the voice worker, the backup voice) | `kafka-voice-worker`, `rust-processes` |
| Before the PR leaves draft | `kafka-rust-review`, then `code-review` and `simplify` on the whole diff, and a separate Rust review agent |

## Names other handovers use

A handover from another tool or PC may name skills that do not exist here. Use these in their place:

| It says | Here |
| :-- | :-- |
| `rust-skills`, `rust-patterns` | `kafka-rust-app` or `kafka-bridge` before writing, `kafka-rust-review` after; the Rust CLI Skills plugin's `rust-idiomatic`, `rust-design` and `rust-implement` once it is loaded |
| `rust-testing` | `kafka-rust-app` ("Test and check"), `kafka-windows-ci`; the plugin's `rust-testing` once it is loaded |
| `rust-profiling` | `kafka-hot-path`; the plugin's `rust-performance` and `rust-memory` once it is loaded |
| `unsafe-rust-review` | `kafka-shm-ring` for shared memory, `kafka-rust-review` ("Windows and unsafe") for the rest |
| `fluent-windows-11-ui` | `kafka-installer-ux` and `kafka-ui-review`. The look is `docs/REDESIGN.md`, not a system's default style |
| `code-review`, `requesting-code-review`, a `code-reviewer` agent | `kafka-rust-review`, then the platform's `code-review`, and a fresh review agent that gets the diff and the plan, not your conclusions |
| A `research` agent | A read-only search agent with a narrow brief; it finds code, it does not review it |

## By kind of work (owner, 2026-12-11; logged in `docs/PHASE2_DECISIONS.md`)

Plugin skills load only once the owner enables their plugin. Until then, run the same review as a subagent
with a focused brief (give it the diff, the plan section and the files to read, not your conclusions).

| Work (by the phase 2 clusters; later work goes by its kind) | Skills | Review agents |
| :-- | :-- | :-- |
| UI and UX (C3, C4, C5, C7) | `kafka-ui-review`; `design-critique`; `accessibility-review`; `frontend-design` and the VectorLab UI/UX skills (motion, reduced-motion, keyboard, typography, ux-audit) when your session lists them (the decision of 2026-12-11 does not name their plugin) | A visual-review agent that opens every `tools/shot_app.js` render next to `docs/design/shots/` |
| Speed and protocols (C2 host and Job Object, C5 stats poll, C7 stage, `core::server_api`) | `kafka-rust-review`; Rust CLI Skills `rust-performance`, `rust-concurrency`, `rust-processes`, `rust-errors`, `rust-testing` | A measuring agent: startup time, idle CPU with the window hidden, frame time, memory, poll cost. Numbers, not guesses |
| TTS (C2 server launch, C3 `--speak` via SAPI, C5 Models tab) | `kafka-windows-ci`; `kafka-onnx-voice`; `kafka-voice-worker` | A parity agent briefed on `server/`, `bridge/` and the phase 1 tests (`server/tests/test_launch.py`, `bridge/tests/sapi_smoke.ps1`, `install/tests/test_models_tab.py`) and the Rust voices' parity tests (`app/lux/tests/parity.rs`, `app/sovits/tests/parity.rs`) |
| Everyone | `kafka-cluster-finish`; `code-review`; `simplify` | A separate Rust review agent before merging; `security-review` for C2 and C6 (Job Object, registry, updater, installer) at least |

The PR body says which reviews ran and what they changed.

Do not use reward-driven, self-scoring or evaluator-loop prompt optimisation, whatever a skill suggests.

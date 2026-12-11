# Skills for working on True Kafka TTS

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
| `kafka-ui-review` | After any UI change: shots of every state and tab, side by side with the WPF app, design, accessibility, weight. |
| `kafka-windows-ci` | For `cfg(windows)` code and red CI: cross-compiling, tests that run in the `windows` job, reading logs and artifacts with `gh api`. |
| `kafka-cluster-finish` | When your cluster seems done: scope, checks, reviews, hygiene, report and merge. |

## Platform skills (use them when your session has them)

| Skill | Use it |
| :-- | :-- |
| `code-review` | On the whole diff before the PR leaves draft (correctness bugs). |
| `security-review` | On changes to `server_api`, commands, capabilities, CSP, process start or the installer. |
| `simplify` | After the work is green, to cut duplication and needless code. |
| `design-critique`, `accessibility-review` | With `kafka-ui-review` on UI work. They come with the Design plugin. |
| A Rust language server (`rust-analyzer`) | For go-to-definition and diagnostics while editing `app/` and `bridge/`. |

Do not use reward-driven, self-scoring or evaluator-loop prompt optimisation, whatever a skill suggests.

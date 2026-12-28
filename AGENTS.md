# Working on Koaxia TTS (for coding agents)

Read this first, then `docs/CONTEXT.md` (the whole picture: what this is, how it got here, where it stands, the bar
work is held to), `SKILLS.md` and `docs/TASKS.md`. It holds for every session that touches this repo, and above all
for the Rust app (`app/`).

Read both from the checkout, after you fetch and check out the branch you work on: the copy a session was shown
when it started can be older, and lack rules that are below. In a brief for an agent you start, quote the rules it
needs; do not rely on the copy it is shown.

## What this is

Koaxia TTS (formerly True Kafka TTS up to Alpha 0.13.3) is a Windows text-to-speech kit for
World of Warcraft.

- `bridge/`: a Rust SAPI 5 voice DLL. WoW loads it; it sends each line to the server and plays the PCM frames.
- `server/`: the Python supervisor on `127.0.0.1:41729` (`kafkatts/supervisor.py`), the model worker
  (Qwen3-TTS, LuxTTS), the Piper fallback, and voice engines added by hand (`engines/`, `docs/ADD_AN_ENGINE.md`).
  `kafkatts/guard.py` refuses browsers except `GET /health`.
- `install/`: the installer (Windows PowerShell 5.1), the Setup Guide (`tutorial.html`), and the old WPF window
  (`helper-ui.ps1`: still shipped as a fallback, started by nothing).
- `app/`: `Koaxia TTS.exe` (cargo builds `true_kafka_tts.exe`): the window and tray, the server in Rust (`--server`)
  with its voice worker (`--voice-worker`), and the installer in the exe (`--install`, `--update`, `--uninstall`, its
  window `--setup`: `docs/R3_INSTALLER.md`). Tauri 2 with a WebView2 UI.
  `app/core` (logic, builds and tests on Linux), `app/shell` (the Tauri binary), `app/ui` (static HTML, CSS and ES
  modules; no framework, no bundler), `app/lux` (LuxTTS on ONNX, `docs/R4_LUXTTS_ONNX.md`), `app/sovits`
  (GPT-SoVITS v2 Pro on ONNX, `docs/R6_SOVITS_ONNX.md`).
- `tools/`: kit building, screenshots (`shot_app.js`, `shot_installer.js`, `shot_tutorial.js`, `ui_shots.py`).

What players run is chosen by settings under `SOFTWARE\KafkaTTS` (HKCU first, then HKLM): `ServerEngine` `rust` or
`python`, `Transport` `pipe` or `http` (the pipe only with the Rust server) and `InstallerEngine` `ps` or `rust`. The
first value of each is the default. For the server and the pipe that is the Rust one since task B2.12 (the owner's
decision D6); a player who saved `python` or `http` keeps it. The installer's stays `ps` until the owner says
otherwise.

## The documents that decide things

1. `docs/PHASE2_DECISIONS.md`: the owner's dated decisions. They win over everything below.
2. `docs/REDESIGN.md`: the look (the owner's "Stage" redesign), with renders in `docs/design/shots/`.
3. `docs/ALPHA_TODO.md`: what is left, and the release checklist (section 10).
4. `docs/PHASE2_PLAN.md`: the build plan, the shared decisions and the clusters.
5. `docs/VERSIONING.md`: the version rule (`kit-v0.MINOR.PATCH`, shown as "Alpha 0.x.y", or "Beta 0.X.Y" for a MINOR of X times 100) and the release flow.
6. `docs/RUST_PLAN.md`: why the Rust app and server look the way they do.
7. `docs/BETA_PLAN.md` and `docs/BETA_TASKS.md`: what Beta 0.1.0 is (SoVITS in Rust, no Python), its order, gates and
   tasks.
8. `docs/TASKS.md`: the work in hand, what came out of the handover from the owner's PC (24 December), and how a
   pull request gets into `main`.
9. `docs/CONTEXT.md`: the whole picture for a session that starts from a clone. It decides nothing.

What a feature must do comes from `install/helper-ui.ps1`, which the app was ported from. How everything looks, the
installer's screens too, comes from `docs/REDESIGN.md`. The `KIT` and `HERO` blocks in the `.ps1` screens are shared
code now, not the look to copy.

## Rules (the owner's; no exceptions)

- **The end product is Rust only** (owner, 2026-12-24: "The end product is rust only don't forget that ever"). What a
  player installs and runs is `Koaxia TTS.exe` and the voice bridge: no Python, and nothing that needs one. Beta 0.1.0
  is that kit (`docs/BETA_PLAN.md`). So anything a player's PC would run is written in Rust: a feature, a fix, a check
  on a clip, a tool. Python is for the build side alone (exporting a voice, building a kit, the tests, measuring), and
  a script used to find something out stays in scratch. Never add a Python file that a kit would need, and never make
  the Rust code wait on one. What the decisions log already keeps outside Rust stays as decided there: the page in
  WebView2, the one line players paste (`get-kafka.ps1`) with the small `install.ps1` that older updaters ask for, and
  the phoneme helper, which is GPL code in a program of its own.
- Commit as `TJX <TJX@Ngage.com>`:
  `git -c user.name=TJX -c user.email=TJX@Ngage.com commit ...`. No `Co-Authored-By` or any other trailer.
  On the owner's own PC commits are GPG-signed as `TJX` with the account's GitHub noreply address. `tools/hygiene.py`
  passes these two identities and no other. Never re-author one into the other, and never rewrite a signed commit.
- Never push to `main`, and never merge a pull request in any way: not with GitHub's button, not through the merge
  API, not by hand. Work goes into your own branch and a draft pull request against `main`. When every check is green
  on its head, say so, and the owner merges it (owner, 2026-12-25). In practice they press GitHub's button: GitHub
  signs that commit, with `TJX` as its author and GitHub as its committer, the one exception `tools/hygiene.py` makes
  to the two identities above. Or they squash it on their PC, signed with their key: `docs/TASKS.md` has the lines to
  paste. Both are fine. A session has no key of the owner's and asks for none. GitHub's button closes the pull
  request; after a squash made on the PC, close it with the squash's id.
- Committed files contain no real names, no `C:\Users\<name>` paths and no AI tool names. That includes branch
  names that start with one: write "the work branch".
- `.ps1` files are pure ASCII with LF endings. `KIT:BEGIN..KIT:END` and `HERO:BEGIN..HERO:END` stay identical
  in `helper-ui.ps1`, `installer-ui.ps1` and `download-ui.ps1` (`install/tests/test_ui_design.py`).
- The installer and `get-kafka.ps1` stay Windows PowerShell 5.1.
- The server's HTTP API and `guard.py` do not change. The web page never calls the server: every call goes through a
  Tauri command and `core::server_api`.
- Piper and espeak-ng (GPL-3.0) stay in their own process; nothing of theirs is linked into the exe.
- No kit is published without the owner's OK for that release (`docs/ALPHA_TODO.md` section 10 has the checks before
  it). `get-kafka.ps1` on `main` is read by every player's one-line install: a change to it is live when it lands.
- The owner is hands-off: review your own work with the skills in `SKILLS.md`. Ask the owner only for what they
  alone can do (money, accounts, physical access such as live checks on their Windows PC with an RTX GPU).
- Rust work (`app/`, `bridge/`) uses the best Rust skills, in every session and every agent it starts (owner,
  2026-12-15): the project's `kafka-rust-app` before writing code in `app/` and `kafka-bridge` in `bridge/`,
  `kafka-rust-review` before a PR leaves draft, `kafka-windows-ci` for `cfg(windows)` code and red CI,
  `kafka-onnx-voice` for `app/sovits`, `app/lux` and the export tools, `kafka-voice-worker` for whatever starts,
  asks, stops or replaces a process that speaks, `kafka-hot-path` before a change that is meant to be faster,
  `kafka-shm-ring` for memory shared between processes and the `unsafe` around it, `kafka-installer-ux` for the
  installer and its window, and the Rust CLI Skills plugin's skills for the kind of work
  (`SKILLS.md`, "Rust skills"), with `rust-analyzer` when the session has it. A subagent doing Rust work is told in
  its brief which of them to use. When a plugin skill is not loaded in a session, follow the project skills and run
  that review as an agent with the same focus; say so in the PR body.
- A change to how a voice sounds is not done until the owner has heard it. A session that cannot listen says "not
  heard", names the takes to compare and what differs between them, and leaves the verdict open
  (`kafka-voice-listen`). Trained weights, clips and takes stay on the owner's PC or in scratch outside the checkout.
- No reward-driven, self-scoring or evaluator-loop prompt optimisation.
- Push after every commit, as a step of its own: `git push -u origin <your branch>` (owner, 2026-12-28: "Work should be
  sent to GitHub often"). Open the draft pull request with the first commit. A usage-limit stop or a reclaimed container
  loses whatever is not pushed. Leave a pushed commit as it is and add a new one, so that no push has to be forced.
- One session leads: it hands out the jobs in `docs/TASKS.md`, "Work in hand", and tells the owner which pull request is
  ready. Each job has its own session, branch and pull request. The releases belong to the work on the owner's PC, and a
  session stays out of them unless its job says otherwise.
- Scratch files go outside the repo. The model worker needs `NUMBA_CACHE_DIR` set or it hangs importing
  `librosa`.

## On the owner's Windows PC

A session in the cloud runs Linux and bash. A session on the owner's PC follows these as well:

- Ask the owner for every path: the checkout, the scratch and target folder, the voice files, the tools. None of them
  is written into a committed file.
- Nothing is built or written on the system drive. Set `CARGO_TARGET_DIR` to the scratch folder the owner names, on
  their second drive, and `CARGO_BUILD_JOBS=4`. Scratch renders and temporary files go there too.
- The shell is Windows PowerShell 5.1: no `&&` and no `||`. Separate commands with `;` and check `$LASTEXITCODE`.
- Commit there GPG-signed, as the rules above say. Tested work that is not ready for `main` goes to a `wip/` branch
  the same day (`docs/TASKS.md`, T0): work that exists on one PC only is one disk failure from gone.
- That PC is the only place with a real graphics card, WoW and the owner's ear. Say exactly what was run there and
  what was heard, so that a session elsewhere does not have to guess.

## Linux cloud setup

- From the root, `bash .agents/setup.sh` prepares the CPU tests with Python 3.12 and venv. For screenshots
  add `bash .agents/setup.sh browser`. Run `source .agents/activate.sh` in each Bash shell. Worktrees share
  `koaxia` under `XDG_CACHE_HOME` (default `~/.cache`). Supply SoX for audio conversion and MinGW for Windows builds.
- Run `bash .agents/setup.sh refs` to fetch `origin/*` and `kit-v*` tags even in single-branch clones.
  A conflicting tag stops the fetch. Check `git worktree list` and `git branch -a` before starting a task.
  Resume in its worktree, or use `git worktree add --no-track -b "$branch" "$folder" refs/remotes/origin/main`
  with a new branch and scratch folder outside the checkout.

## Commands

```
# Rust app (from app/)
cargo test -p kafka_app_core --locked
cargo clippy -p kafka_app_core --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu --locked -- -D warnings
cargo build --release -p true_kafka_tts --target x86_64-pc-windows-gnu --locked
# Also, as CI runs them: code behind the test-hooks feature, and the two voice crates when you touch them
cargo test -p kafka_app_core --locked --features test-hooks
cargo clippy -p kafka_app_core --all-targets --locked --features test-hooks -- -D warnings
cargo test -p kafka_lux --locked && cargo clippy -p kafka_lux --all-targets --locked -- -D warnings
cargo test -p kafka_sovits --locked && cargo clippy -p kafka_sovits --all-targets --locked -- -D warnings

# UI screenshots (writes .ui-shots/app/<state>-<tab>.png; exits 1 on any console error)
node tools/shot_app.js --state all --tab all
node tools/shot_installer.js   # the installer's window

# Python (server, installer text checks, kit tools)
python -m pytest server/tests install/tests tools/tests -q

# Bridge (its own workspace)
(cd bridge && cargo fmt --all -- --check && cargo test && cargo clippy --all-targets -- -D warnings)
(cd bridge && cargo clippy --release --target x86_64-pc-windows-gnu -- -D warnings)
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

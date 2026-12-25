# Koaxia TTS: the whole picture

Written on 2026-12-24 and brought up to date on 2026-12-25, for a session that starts with nothing but a clone. Read
`AGENTS.md` first, then this, then `SKILLS.md`, then `docs/TASKS.md`. It tells you what the project is, how it got here,
where it stands, and how work is expected to be done. It decides nothing: the owner's dated decisions in
`docs/PHASE2_DECISIONS.md` win over every other document, this one included. Where a document and the code disagree
about what *is*, the code is right and the document is behind.

## 1. The bar

Work here as an engineer would who has done this for 39 years. That is not a title. It is a set of habits, and each
one below is held by something in the tree.

| Habit | What it means here | Held by |
| :-- | :-- | :-- |
| The product is Rust only | Whatever runs on a player's PC is Rust. Python builds, exports, tests and measures, and never ships. A script that found something out stays in scratch; what it taught goes into Rust | `AGENTS.md`, the first rule (owner, 24 December); `docs/BETA_PLAN.md`, section 1 |
| Read before you write | A ported behaviour names the `.ps1` or Python it mirrors. A new idea is checked against the decisions log first | `docs/skills/kafka-rust-review/SKILL.md`, "Correctness" |
| Measure, then change | A speed claim has a number from before and after, same machine, same lines. A number is measured, read in the code, or an estimate, and says which | `docs/RUST_PLAN.md` (its three tags), `docs/skills/kafka-hot-path/SKILL.md` |
| Heard, not assumed | A voice change is done when the owner has heard it. A session that cannot listen says "not heard" | `docs/skills/kafka-voice-listen/SKILL.md` |
| The same output, proven | The Rust voice is held to PyTorch token by token and sample by sample. A graph over its limit is not shipped | `app/sovits/tests/parity.rs`, `tools/export_sovits_onnx.py --verify` |
| Errors are values | `Result` across every boundary. The release exe ends on a panic, so a panic is a crash for a player | `app/Cargo.toml` (`panic = "abort"`), `kafka-rust-review` |
| `unsafe` is small and argued | One operation in a block, a `// SAFETY:` comment that names the invariant, and in `app/core` only under `src/win/` | `kafka-rust-review`, "Windows and unsafe"; `docs/skills/kafka-shm-ring/SKILL.md` |
| A process that can hang is not trusted | The voice runs in a process of its own, in a kill-on-close job, with time limits, and the backup voice takes the line | `docs/skills/kafka-voice-worker/SKILL.md` |
| Nothing moves that nobody sees | No polling, no animation, no work while the window is hidden | `docs/skills/kafka-ui-review/SKILL.md`, "Check the weight" |
| Two programs never disagree in silence | A rule that lives in several programs has one shared table of cases that all their tests read | `server/tests/switch_vectors.txt`, `app/core/tests/version_vectors.json` |
| Private stays private | Trained weights, clips and takes never enter a commit, a PR, a log or a kit | `tools/hygiene.py`, `docs/skills/kafka-onnx-voice/SKILL.md` |
| The exact commit | A release is the commit every check was green on. Nothing is published without the owner's OK for it | `docs/ALPHA_TODO.md`, section 10 |
| Say what you did not do | A report names what was skipped, what was not measured and what was not heard | `docs/skills/kafka-cluster-finish/SKILL.md` |

When a shortcut and one of these habits pull apart, the habit wins. When a handover and the tree pull apart, section 6
says which wins.

## 2. What it is

A Windows text-to-speech kit for World of Warcraft. WoW speaks chat lines through a SAPI 5 voice; this kit is that
voice. **Koaxia TTS is the product, and Kafka is the first voice in it**, not the only one it is for (owner, 24
December: "this is Koaxia tts not just for Kafka"). So a new feature takes the voice as something that can change: its
name, its files, its picture. What still says Kafka by name (the registry key, the DLL) stays for the kits that are out.

```
WoW -> voice bridge (Rust DLL) -> named pipe -> Koaxia TTS.exe --server          word list, routing, deadlines
                                                  |- Koaxia TTS.exe --voice-worker   SoVITS, graphics card or processor
                                                  '- the backup voice                Piper's model, processor only
Koaxia TTS.exe                         window and tray (Tauri 2, a WebView2 page)
Koaxia TTS.exe --install / --update    the installer, with its own window (--setup)
```

- **Deadlines.** The server gives the main voice 4.8 s to make its first sound; then the backup voice says the line.
  The bridge gives up at 6 s. Every speed number is read against these two.
- **Three settings** under `SOFTWARE\KafkaTTS` (HKCU first, then HKLM) choose what runs: `ServerEngine` (`rust` or
  `python`), `Transport` (`pipe` or `http`), `InstallerEngine` (`ps` or `rust`). The first of each is the default.
- **The end product is Rust only** (owner, 24 December). Python is still in the Alphas: the old server, the model
  worker for Qwen3-TTS and LuxTTS, the backup voice. Beta 0.1.0 is the kit without it (`docs/BETA_PLAN.md`), and
  nothing new may lean on it. Python stays on the build side: exporting a voice, building a kit, the tests.
- **GPL code stays apart.** Piper and espeak-ng run in their own process. Nothing of theirs is linked into the exe.
- **The server's HTTP API and the guard do not change.** The page never calls the server; every call goes through a
  Tauri command and `core::server_api`.

## 3. How it got here

| When | What |
| :-- | :-- |
| Up to Alpha 0.12.3 | "True Kafka TTS": PowerShell windows, a Python server, a Python tray |
| 15 December, Alpha 0.13.0 | The app in Rust (clusters C1 to C8), still on the Python server |
| 15 December | The owner picks the "Stage" redesign and the name Koaxia TTS (`docs/REDESIGN.md`) |
| 15 to 16 December, 0.13.1 to 0.13.4 | Fixes, LuxTTS by clause, the pipe (R2) and the installer in the exe (R3) behind switches, the rename |
| 23 December, 0.13.5 and 0.13.6 | The new bridge, the finished look, installer fixes |
| 23 December | The owner asks for Beta 0.1.0: SoVITS, all in Rust, no Python. Answers D2, D3, D4 and D6 |
| 24 December, 0.13.7 | Rules for keeping a player's files in both installers |
| 24 December, 0.13.8 | The Rust build: the Rust server and the pipe for everyone, SoVITS speaks in the app, ONNX Runtime in the kit, the installer's own window |
| 24 and 25 December, `main` | In no kit yet: the new README and Setup Guide, SoVITS's speed work (off), GPT-SoVITS V5 measured |

R1 to R6 are the tracks that moved the rest into Rust: R1 the server, R2 the pipe, R3 the installer, R4 LuxTTS on ONNX
(built, not used by the app), R5 a fast processor voice (not started), R6 GPT-SoVITS v2 Pro on ONNX, which became
Beta 0.1.0.

## 4. Where it stands on 2026-12-25

- **Alpha 0.13.8 is the last release**, a pre-release of 24 December, published from `main` 0e51302. The phase branch
  was merged into `main` and is gone.
- **What `main` has since then, in no kit yet:** this page, `docs/TASKS.md` and four skills (#170), the README (#173)
  and the Setup Guide (#175), SoVITS's speed work, switched off (#177), GPT-SoVITS V5 measured beside v2 Pro (#178,
  #179), and what was written to decide about the shared-memory ring (#171, #176; T3 says what came of it).
  `docs/TASKS.md` says where each of its tasks stands.
- **The Rust server and the pipe are the default since 0.13.8** (commit 9fe0069, the first step of task B2.12): with
  nothing saved, a player gets `rust` and `pipe`; a saved `python` or `http` is kept. `server/tests/switch_vectors.txt`
  is the table. The installer's default is still `ps`. Alpha 0.14.0 is to be the one in which all three are Rust for
  everyone (`docs/ALPHA_TODO.md`, section 2).
- **Beta 0.1.0, by `docs/BETA_TASKS.md`.** Done: the engine, two fixed-shape graphs for cards, half precision, the voice
  worker, the text rules, the phrase cache, the own voice as a card, the runtime in the kit, the name. Open: B1.10
  (choose the device by a test line, with the owner's numbers), B2.12 (its "done when": what players report), B4.4 (the
  two controls for speed and pause: the voice worker's side is in), all of phase 3 (B3, B5.2, B5.4 to B5.10, B4.6, B4.7)
  and phase 4 (B6).
- **Gates.** A (fast enough on the owner's card, and is it her?) is open. B (the owner's own voice in WoW, on an Alpha)
  can be tried on 0.13.8. C and D are far.
- **The owner's own tasks** are O2 to O6 in `docs/BETA_TASKS.md`, and the live checks in `docs/ALPHA_TODO.md`
  section 10. Still waiting for the owner (`docs/ALPHA_TODO.md` section 5): a licence for the repository (D5), release
  signing, a trademark search, the plugins for Rust skills.
- **CI.** The long workflows (`sovits`, `lux`) start by hand only, `bridge` on pull requests or by hand. `hygiene` runs
  on every pull request. `app`, `ui` and `kit tools` run for their own paths, on `main` too, but there `app` has no
  Windows job.

## 5. What came from the owner's PC

A session on the owner's Windows PC handed over on 24 December. Its code came in one commit on the branch
`wip/speed-pipelines`, which is not merged as it is. The first three rows are in `main` since #177, reworked, with the
padding and the pieces off for everyone: `docs/R6_SOVITS_ONNX.md`, "Speed work behind a switch". Every number in the
last column is **as reported from that PC, not reproduced in CI**.

| Work | What reading and trying it here showed | Reported |
| :-- | :-- | :-- |
| The decoder's inputs padded to fixed lengths, so DirectML builds its program once; a warm-up for each length | **It changes the sound.** The decoder has no masks, so the filling is read as phonemes. A design with masks holds (`docs/TASKS.md`, T1) | The crate's tests and clippy pass |
| Sound sent in pieces of 24 tokens and then 48, joined with 20 ms crossfades | **The pieces do not meet in phase.** Joining them inside the decoder does (T1) | On an RTX 3070 Ti, half precision, DirectML: first sound after 0.16 to 0.17 s, 0.12 to 0.13 s of work for a second of speech, 713 MB of memory, 676 MB of graphics memory |
| The GPT's loop with fewer allocations, and a callback for each token | A clone for each token is still there (`kafka-hot-path`) | |
| `KafkaShm`: a ring of shared memory for the sound | Measured beside today's link and taken out: it could win 1 to 3 ms of a first sound (T3) | |
| The owner's trained voice with seven clips | Stays on that PC. What was found out about it: T2 | **The last two takes sounded robotic to the owner** |

- The fixed lengths are what task B1.10 asks for, and the numbers are evidence for gate A. They count once they are
  taken again by `sovits-say` from a commit, with a decoder that gives the same sound.
- `docs/RUST_PLAN.md` section 3 says: do not build a shared-memory ring, the sound is 48 KB a second. Its numbers of
  24 and 25 December say the same, so T3 is closed. The ring's code is on `t3-shm-decision` and `wip/speed-pipelines`.

## 6. Where that handover and this repository disagree

| About | The handover says | What holds |
| :-- | :-- | :-- |
| Who commits | The GitHub noreply address, GPG-signed | Both are right, each in its place. On the owner's PC: that identity, signed. In a session without the owner's key: `TJX <TJX@Ngage.com>`. `tools/hygiene.py` passes both and nothing else, but for GitHub as the committer of what the owner merges there |
| `main` | "Push a signed commit to `origin/main`" | A session never pushes to `main` and never merges. It pushes its branch and opens a draft pull request. The owner merges it: with GitHub's button, which signs the commit, or by a squash on their PC, signed with their key (owner, 25 December) |
| The shell | Windows PowerShell 5.1, no `&&` | True on the owner's PC, and for every `.ps1` in the tree. A cloud session runs Linux and bash |
| Paths and disks | Ask for every path; nothing on the system drive | True on the owner's PC (`AGENTS.md`, "On the owner's Windows PC"). No such path is ever committed |
| Skills | `rust-skills`, `rust-patterns`, `rust-profiling`, `unsafe-rust-review`, `fluent-windows-11-ui` | None of those exist here. `SKILLS.md` has a table of what to use for each |
| The installer's default | "defaults to PowerShell unless set to `rust`" | Right: `InstallerEngine` is `ps` until the owner says otherwise. The values are `ps` and `rust` |
| The next release | "Once 0.13.8+ is live" | 0.13.8 is published |

## 7. Traps that have cost time before

- `sovits-say --provider auto` falls back to the processor without a word. Name the provider and read `device` in the
  report.
- DirectML builds a graph again when a shape changes, and also when a value it reads in processor memory changes. A
  first run of a new shape is a compile, not speed.
- The SoVITS decoder reads everything it is given: it has no masks. Filling its inputs up to a fixed length changes the
  sound unless the graph is told the real lengths (`docs/TASKS.md`, T1).
- "Steady" never means `top_k` 1: one line ran on for 23 seconds. The recipe's settings are fixed
  (`docs/SOVITS_V2PRO.md`).
- A clip does not need a higher sample rate. `Clip::prepare` in `app/sovits/src/voice.rs` resamples it, as upstream
  does. Raising the rate by another tool adds nothing above the old band. Training wants the best original there is: a
  voice trained on raised copies never saw what the originals have above it.
- The extra clips set more than the timbre: calm ones make a flat voice. Take ten to fifteen in the speaker's normal
  range, lively ones too (`docs/SOVITS_V2PRO.md`, section 5).
- A new model inherits nothing from the old one's failures only because the record is cleared when another model is
  picked. Keep that when you touch loading.
- The guards know a private voice by its file name. A voice under another name is nobody's but its owner's to look
  after. Never loosen a pattern.
- `get-kafka.ps1` is read from `main` by every player's one-line install. A change to it is live the moment it lands.
- An update is done by updaters that are already on players' PCs and cannot unlearn what they expect
  (`docs/BETA_PLAN.md`, section 6, B5).
- A plugin skill that is not loaded cannot be read. Follow the project skill and run the review as an agent.

## 8. Who can check what

| Where | Can | Cannot |
| :-- | :-- | :-- |
| A cloud session (Linux) | `app/core`, `app/lux`, `app/sovits` tests and clippy, the cross build for Windows, the Python tests, the screenshots, the voice on the processor, the parity tests | Run the exe, a graphics card, DirectML on a card, WoW, the installer, listen |
| Windows CI | Everything `cfg(windows)`, the exe starting and speaking, both installers, the voice on the processor and on DirectML's software renderer | A graphics card, WoW, listen |
| The owner's PC | A real card, the game running, a real consent prompt, the owner's trained voice | |
| The owner | How she sounds. Money, accounts, the merge into `main` | |

A task in `docs/TASKS.md` says which of these can finish it. If the answer is the owner's PC, the session's job ends
at a green pull request and an exact list of what to run and what to listen for.

## 9. Where to look

| For | Read |
| :-- | :-- |
| Rules, commands, layout | `AGENTS.md` |
| Which skill for which work | `SKILLS.md`, `docs/skills/` |
| What the owner decided, and when | `docs/PHASE2_DECISIONS.md` |
| What is next, from the handover | `docs/TASKS.md` |
| Beta 0.1.0: what, why, in which order | `docs/BETA_PLAN.md`, `docs/BETA_TASKS.md` |
| What is left of the Alpha, and the release checks | `docs/ALPHA_TODO.md` |
| The voice in Rust: how it works, what was measured | `docs/R6_SOVITS_ONNX.md`, `docs/SOVITS_V2PRO.md` |
| The installer in the exe | `docs/R3_INSTALLER.md` |
| The look | `docs/REDESIGN.md`, `docs/design/shots/` |
| Versions and releasing | `docs/VERSIONING.md` |
| Why the Rust build looks the way it does | `docs/RUST_PLAN.md` |

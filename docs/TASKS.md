# Current work and historical handover

## Current status — 28 December 2026

This dated checkpoint takes precedence over the historical handover below wherever it describes a different
next step. It records evidence, not permission to ship or relax any release gate.

- **Source integration:** main at 37bcf6763fd6a2ffcac2be1f7ea13422ab1be91f contains the Alpha and Beta
  integrations. Its app check exposed a duplicate Rust import; [PR #205](https://github.com/T-J-X/Koaxia-TTS/pull/205)
  is the one-file correction. Require the fresh checks before advancing the source baseline.
- **Alpha 0.14.1:** [the release](https://github.com/T-J-X/Koaxia-TTS/releases/tag/kit-v0.14.1) is a
  prerelease on the exact 36dd5998bcdf4a5b8377170fb690153dad8c59ea tag, with seven release assets
  (four kit parts, join script, kit manifest and checksums). The tag is independent of later main
  changes. Leave its identity and Alpha updater/security rules unchanged. For subsequent Alpha work use
  [ALPHA_TODO.md](ALPHA_TODO.md), including its exact-commit validation and owner-only live checks.
- **Beta 0.1.1 candidate:** continue the separate qualification described by
  [PR #201](https://github.com/T-J-X/Koaxia-TTS/pull/201), [BETA_TASKS.md](BETA_TASKS.md) and
  [BETA_PLAN.md](BETA_PLAN.md). The isolated deterministic export experiment in
  [PR #199](https://github.com/T-J-X/Koaxia-TTS/pull/199) established matching candidate output across
  AMD and Intel, not a finished Beta release. Require the exact current candidate's strict public voice
  inventory, full kit and Windows native lifecycle receipts, and remaining voice-quality/owner gates.
  kit-v0.100.1 is the internal qualification version, not permission to publish or expose it to Alpha
  updaters. Keep the approved legacy voice inventory separate from the deterministic candidate.
- **GitHub handoff:** continue from the current verified source in the existing project lanes, not old
  worktree diffs. Deliver small, validated source checkpoints with exact parent/tree, test evidence and
  owner-signing handoff; keep moving on independent work when GPG is unavailable. Preserve signed
  history and archived research; do not repeat already integrated work or push generated outputs.
  Read [AGENTS.md](../AGENTS.md) and the relevant skills before work. Never treat the old merge paste
  below as a current command sequence.
- **Historical decisions:** T3 records an old shared-memory experiment; the current worker transport
  direction is the checked socket in [RUST_PLAN.md](RUST_PLAN.md), section 3. Do not revive the removed
  experiment as part of routine release work. T5 is an old repository migration proposal, not an
  approved operation: keep the current repository and separate Alpha/Beta lanes unless the owner
  explicitly approves a future migration. Do not change tags, visibility, updater policy or release
  channels on the strength of historical notes.

## Work in hand, 28 December 2026

The owner asked for V5 turbo in the app, the full Rust installer, and better READMEs (`docs/PHASE2_DECISIONS.md`, the entry
of 28 December). Each job is one session with its own branch and draft pull request. The releases named above stay with the
work on the owner's PC.

### T9. GPT-SoVITS V5 turbo in the app, to test (`voice/v5-turbo`)

- [ ] Done
- **What:** a card "V5 turbo (test)" on the Models tab that speaks through the Rust engine on a graphics card. V2 Pro stays
  the default. Speed and pause work for both.
- **First:** a small pack that the owner pastes on their PC and that says how long V5's networks take on that card. No part
  of V5 has run on a graphics card yet (`docs/R6_SOVITS_ONNX.md`, "GPT-SoVITS V5 beside v2 Pro").
- **Then:** the export, the engine, the voice folder made on the owner's PC, and the licence text for the part that comes
  from F5-TTS.
- **Skills:** `kafka-onnx-voice`, `kafka-hot-path`, `kafka-voice-worker`, `kafka-voice-listen`, `kafka-rust-review`,
  `kafka-windows-ci`.
- **Done when:** the export matches the makers' code, the engine matches the export (`app/sovits/tests/parity.rs`), v2 Pro's
  takes are the same byte for byte, the card's time is known, and the owner has heard it.

#### T9 research checkpoint, 29 December 2026

Keep this experiment in a separate review from the app and release branches.
The [CPU screen and commands](../research/low-latency/v5/README.md#velvet-cpu-screen-29-december-2026)
used signed main `0b9eb9eee0e604c44aba82bfa87cbd2e24c9cf4f` as the base.
V2 Pro stays the control at speed 0.90 and a 0.3 s pause. Beta remains manual opt-in.

- [x] All 20 public files matched. Pro replay differed from Rust by at most two
  PCM16 counts. On six lines and three seeds, Turbo's decoder missed the 4.8 s
  deadline in 18/18 warm requests.
- [x] Compare whole and windowed Turbo waveform graphs in Rust. Both stayed below
  0.000049 peak error on the measured take. This covers only the final stage.
- [x] [Compare growing waveform windows](../research/low-latency/v5/README.md#growing-waveform-windows-on-cpu)
  with the masked control on one public clip. CPU cost fell in six of six
  process pairs. One warm take needed 390 ms of extra startup buffer to
  avoid three pauses.
- [x] [Trace the Turbo deadline](../research/low-latency/v5/README.md#waiting-for-the-next-turbo-window)
  on six public lines at seed 1234. The earliest first flow result took
  13.206 s. Each of the three next calls took longer than 5.25 s.
- [x] [Check the fixed opset 20 estimator](../research/low-latency/v5/README.md#a-fixed-shape-for-a-future-device-check)
  on CPU. All 48 velocity comparisons passed. Neither layout met the deadline.
- [x] [Separate padding from scheduling](../research/low-latency/v5/README.md#how-much-of-the-saving-comes-from-padding)
  on the other eight fragments. Keep the trim control to compare the
  largest extra startup buffer as well as first audio.
- [ ] Compare first and uninterrupted start on other seeds. Keep 443 of
  the 475 reference frames and append the last 32 predicted frames on
  rollover. Require four-step parity through the final block.
- [ ] Recheck the paced worker outliers and the longest V2 line. Keep each run's
  tail, continuous start, CPU and peak memory. Do not replace the checked socket.
- [ ] Before any app trial, qualify every flow step, confirm provider placement
  and contention on permitted hardware, review licenses and record blinded listening.

### T10. The Rust installer for everyone (`installer/rust-for-everyone`)

- [ ] Done
- **What:** one pasted line, and from then on `Koaxia TTS.exe` downloads, installs, updates and uninstalls in its own window.
  No PowerShell window appears.
- **Order:** `InstallerEngine` becomes `rust` by default. The first download moves into the exe's window. The standard voice
  that came back after an update from inside the app is reproduced and fixed. `get-kafka.ps1` changes last, in a pull
  request of its own, together with the kit that needs it.
- **Skills:** `kafka-installer-ux`, `kafka-rust-app`, `kafka-windows-ci`, `kafka-rust-review`, `kafka-ui-review`, and the
  platform's security review.
- **Done when:** `install/tests/reinstall_checks.ps1` and `install/tests/migration_checks.ps1` pass with `-Engine rust` and
  with none named, updates from 0.13.8 and 0.14.1 are tried, and the owner has made one real update without seeing a
  PowerShell window.

### T11. A README of this kind for every repository (`docs/readme` in each)

- [ ] Done
- **Here:** the install line first, one story in place of Alpha and Beta side by side, v2 Pro with the speed and pause
  controls, and new pictures for the three that show the older setup. T8 keeps the Setup Guide.
- **Skills:** `kafka-ui-review`, and the platform's design and accessibility reviews.
- **Done when:** each page was seen as GitHub shows it, light, dark and at phone width, every command in it was run on a clean
  clone, and a reader who had not seen the work got through it from the top.

## Historical handover — 24 December 2026

The following is retained for provenance, with explicit historical labels. It is not a new queue and
its older progress boxes are not current release sign-offs.


The tasks that came out of the handover from the owner's PC (`docs/CONTEXT.md`, section 5), made ready to do. Beta
0.1.0's own tasks are in `docs/BETA_TASKS.md` and are not repeated here: a task below says which of them it feeds.

A task is done when its "Done when" is true on the exact commit. Each task is one thread, with its own branch and
pull request. Tick it in the pull request that finishes it.

## The owner's part

**T0. Bring the work from the PC to GitHub.**

- [x] Done, 24 December. It came as one branch, `wip/speed-pipelines` (68d2837, one commit on `main` 0e51302): the
  SoVITS speed work in four files of `app/sovits` and `app/shell`, and the ring in `app/core/src/server/shm.rs`. The
  branch is not merged as it is. T1 and T3 take from it what holds.

**How a pull request gets into `main`.** When its session says that every check is green, the owner merges it with
GitHub's button; no session does. "Squash and merge" makes one commit, which GitHub signs. "Create a merge commit" brings
the branch's own commits along, and GitHub does not show those as verified.

**Historical merge paste (do not execute as current instructions).** When a thread says its pull request is green, this puts it into `main` as one commit, signed with
your key. It is for Windows PowerShell 5.1, in the repository's folder on the PC. Paste one line at a time, with the
branch and the title put in. If a line prints an error, stop and send what it printed.

```powershell
git fetch origin
git switch main
git pull --ff-only origin main
git merge --squash origin/<the branch>
git commit -S -m "<the pull request's title> (#<its number>)"
git push origin main
```

GitHub does not mark a pull request as merged after a squash made by hand. The thread that opened it closes it with
the commit's id.

## T1. Land the speed work

- [ ] Done
- **Progress:** #177 (2608bd5) put padding and chunks behind `SpeedTrial`, off by default. The original
  `wip/speed-pipelines` changes cannot be applied wholesale. The handover at 764459f reports that padding
  changed the sound and joins dipped in level. Compare the masked decoder and split export on
  `voice/real-lengths` (1982405, b8a0fe6) against the unpadded baseline before adopting either.
- **Feeds:** B1.10 and gate A (`docs/BETA_TASKS.md`).
- **What:** keep fixed shapes without changing real frames, stream without audible joins and check allocations
  in the GPT loop. Measure each change independently.
- **Files:** `app/sovits/src/{gpt,engine}.rs`, `app/sovits/src/bin/sovits_say.rs`, `app/shell/src/sovits.rs`,
  `app/sovits/tests/parity.rs`, `docs/R6_SOVITS_ONNX.md`.
- **Skills:** `kafka-onnx-voice`, `kafka-hot-path`, `kafka-voice-listen`, `kafka-rust-review`, `kafka-windows-ci`.
- **Questions the review has to answer:**
  - Padding: is what the decoder gives for a padded line the same as for the line alone, inside the written limits?
    Are the padded places masked wherever the decoder attends over the phonemes?
  - Chunks: the decoder was trained on whole sentences. Is a line in chunks the same sound as the line in one piece,
    away from the joins? What do the joins do to a held vowel?
  - Is chunking off wherever nobody asked for it, so that the parity test still compares like with like?
- **Done when:** parity passes on Linux and Windows with the padding on; a test compares a chunked line with the
  same line in one piece; `sovits-say` reports first sound and the time for a second of speech with and without
  each of the three changes; and `docs/R6_SOVITS_ONNX.md` has the owner's numbers, taken again from the merged commit.
- **Who can finish it:** a cloud session up to the green pull request (processor only). The card's numbers and the
  sound: the owner's PC.

## T2. The robotic voice

- [ ] Done
- **After:** nothing. Keep clips and takes private. Test the T1 changes separately.
- **What the owner hears:** the trained voice, made with seven clips, sounds robotic in English. The owner raised
  the sample rate of the original lines "for SoVITS" and suspects that.
- **Skill:** `kafka-voice-listen` has the order of suspects and the checks that need no ear. In short:
  1. **The clips.** A clip never needs a higher rate: `Clip::prepare` in `app/sovits/src/voice.rs` takes the common
     rates, 24 000 among them, and resamples by itself. Raising the rate elsewhere adds nothing above the old band,
     and a poor tool leaves mirror images there. Make the voice again from the original lines and compare.
  2. **Which clips set the timbre**, and how many: `voice.json` says (`"timbre"`).
  3. **The epochs** (`docs/SOVITS_V2PRO.md`, section 4).
  4. **Half precision against full**, on the same line with the same seed.
  5. **The padding and the chunks** of T1: each off, then on.
  6. **After the engine:** WoW's speech-rate setting stretches the sound in the server
     (`app/core/src/server/stretch.rs`). Compare `sovits-say`'s own file with what WoW plays, at the game's normal
     rate.
- **Progress:** both the unusual-rate message and starter pack recommend the original recordings.
  A 24 kHz input is already supported. That advice alone does not identify the cause of the robotic sound.
- **Rust only.** Scripts that measure a clip are for finding the cause and stay in scratch. If a check turns out to
  be worth having for every voice (a clip whose rate was raised, a clip that clips), it is written in Rust in
  `app/sovits`, where `Clip::prepare` already reads the clip, and it says what it found in words a player can act on.
- **Done when:** the cause is named with its number and its picture, the fix is in, and the owner has heard the
  line before and after and says it is her.
- **Who can finish it:** the clips, the numbers and the pictures: a cloud session, if the owner gives it the files.
  The verdict: the owner's ear.

## T3. `KafkaShm`: decide by a number, then finish or drop (historical)

- [ ] Done
- **Progress:** #171 defines the gate in `docs/RUST_PLAN.md` section 3. #176 (d8cb4c5) brought in the
  benchmark from #172 and a ring for comparison. Only Windows unit tests build the ring. Two Windows
  runners passed the gate with the checked socket kept open between lines. Section 3 has the numbers.
- **Next:** measure on the owner's PC with T1 chunks on, using the thresholds already agreed.
- **Scope:** the native voice worker to the server. Keep the HTTP API, guard and
  `app/core/src/server/frames.rs` contract. Leave the production path alone unless measurements justify a change.
- **Files:** `app/core/src/win/shm.rs`, `app/core/src/server/voice_worker/tests/link.rs`,
  `app/core/src/win/` and `app/core/src/server/{worker,voice_worker,supervisor}.rs`.
- **Skills:** `kafka-shm-ring`, `kafka-voice-worker`, `kafka-rust-review`, `kafka-windows-ci`, `kafka-hot-path`.
- **Done when:** either a note in `docs/RUST_PLAN.md` with the measured numbers and the ring out of production, or
  the ring in production, with its logic tested on Linux, two real processes on Windows CI, hostile header values refused, a
  dead peer survived, and the same numbers taken again showing what it won.
- **Who can finish it:** a cloud session for the code and its tests. The numbers: the owner's PC.

## T4. The installer: no PowerShell window, and the app in front

- [ ] Done
- **After:** nothing.
- **Progress:** draft #174. Verify both installer paths once the T3 timing check passes on Windows.
- **What the owner saw:** a PowerShell window during an update; and at the end of an install the app opened behind
  the setup window.
- **Where:** `InstallerEngine` is `ps` by default, so the app's Download update starts PowerShell
  (`app/shell/src/commands/update.rs`). The end of an install: `reopen_app` in `app/core/src/win/install/run.rs`,
  `Start-VoiceStudio` in `install/common.ps1`, and `DONE_FOR` in `app/shell/src/setup.rs`.
- **Skills:** `kafka-installer-ux`, `kafka-ui-review`, `kafka-rust-review`, `kafka-windows-ci`; the platform's
  security review, because it changes how a process is started.
- **Not part of it without the owner's word:** changing the default of `InstallerEngine`. The task may make that
  change ready, with what the decisions log asks for first.
- **Done when:** the Windows checks show setup gone or behind when the app opens, with either installer; no console
  window is shown by the app's own update; a running game never loses the foreground; and the steps only the owner
  can try are on the list in `docs/ALPHA_TODO.md`, section 10.
- **Who can finish it:** a cloud session with Windows CI. A real consent prompt and WoW: the owner's PC.

## T5. A fresh repository for Beta 0.1.0 (historical proposal)

- [ ] Done
- **After:** B6.6 is ready (`docs/BETA_TASKS.md`), and D5, the licence.
- **The idea:** this repository becomes a private archive, and a new public one of the same name starts with one
  signed commit.
- **Only the owner can:** rename and hide the old one, create the new one, make the signed first commit, set its
  Actions settings again, and give sessions access to it.
- **What breaks if it is done carelessly.** Every installed kit, and every line a player pastes, names this
  repository: `ONE_LINER` in `app/core/src/win/install/run.rs` reads `get-kafka.ps1` from its `main`, and the
  updaters fetch its releases. After a rename GitHub sends the old name on to the archive, but a new repository
  under the old name ends that. So on the day of the switch the new one needs `get-kafka.ps1` on `main`, and a
  release that the updaters of 0.13.x take (`docs/BETA_PLAN.md`, section 6, B5). Older kits, pull requests, the
  decisions log's numbers and the workflows' artifacts stay in the archive.
- **A session can prepare:** the tree for that one commit with every check green on it, a list of what the new
  repository has to hold on day one, and a rehearsal against a stand-in release (`tools/tests/mock_release.py`).
- **Done when:** a PC on 0.13.8 updates to the Beta from the new repository, by the app and by the pasted line.

## T6. Documents that are behind the code

- [x] Updated `docs/ALPHA_TODO.md` and the status table in `docs/PHASE2_DECISIONS.md` for the defaults
  shipped in 0.13.8 (9fe0069) and the move to pull requests against `main`.
- **Done when:** both say what the code does, and section 10's steps for the Rust build no longer ask the owner to
  switch on what is on already.

## T7. Compare GPT-SoVITS V5 and v2 Pro

- [ ] The processor comparison is in `docs/R6_SOVITS_ONNX.md` (#178 and 24daaa2 for #179).
  Record the owner's listening verdict on the paired takes. V2 Pro remains the Beta voice.

## T8. The Setup Guide and README

- [ ] The Stage README (#173) and Setup Guide (#175) landed. Check the screenshots and text tests against
  the release candidate, including narrow screens, reduced motion and the guide without scripts.

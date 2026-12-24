# What is next, from the handover of 24 December

The tasks that came out of the handover from the owner's PC (`docs/CONTEXT.md`, section 5), made ready to do. Beta
0.1.0's own tasks are in `docs/BETA_TASKS.md` and are not repeated here: a task below says which of them it feeds.

A task is done when its "Done when" is true on the exact commit. Each task is one thread, with its own branch and
pull request. Tick it in the pull request that finishes it.

## The owner's two pastes

Both are for Windows PowerShell 5.1, in the repository's folder on the PC. Paste one line at a time. If a line prints
an error, stop and send what it printed.

**T0. Bring the work from the PC to GitHub.** Two branches: what was tested, and what was not.

- [ ] Done

```powershell
git fetch origin
git status --short
git switch -c wip/sovits-speed
git add app/sovits/src/gpt.rs app/sovits/src/engine.rs app/sovits/src/bin/sovits_say.rs app/shell/src/sovits.rs
git commit -m "WIP: SoVITS speed work as tested on the RTX card"
git push -u origin wip/sovits-speed
git switch -c wip/kafka-shm
git add app/core app/Cargo.toml app/Cargo.lock
git commit -m "WIP: KafkaShm shared-memory ring, unfinished, never compiled"
git push -u origin wip/kafka-shm
git status --short
git switch main
```

The last `git status --short` shows what is still only on the PC. Voice files, clips and takes must be in that list
and stay there: they are never added. Nothing here touches `main`.

**The merge paste.** When a thread says its pull request is green, this puts it into `main` as one commit, signed with
your key. Put the branch and the title in.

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
- **After:** T0. **Feeds:** B1.10 and gate A (`docs/BETA_TASKS.md`).
- **What:** the decoder's inputs padded to fixed lengths with a warm-up for each, sound in chunks with crossfades,
  the GPT's loop without allocation. As it comes from `wip/sovits-speed`, reviewed, with tests that hold it.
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
- **After:** nothing for the clips. T0 for the three suspects that are only on the PC.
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
- **Candidate fix in the tree:** the refusal for an unusual rate says "save it at 32000, 44100 or 48000". Reword it
  so that nobody raises the rate of a clip that already has a common one, and say in the starter pack's words that
  the original recording is the best clip.
- **Rust only.** Scripts that measure a clip are for finding the cause and stay in scratch. If a check turns out to
  be worth having for every voice (a clip whose rate was raised, a clip that clips), it is written in Rust in
  `app/sovits`, where `Clip::prepare` already reads the clip, and it says what it found in words a player can act on.
- **Done when:** the cause is named with its number and its picture, the fix is in, and the owner has heard the
  line before and after and says it is her.
- **Who can finish it:** the clips, the numbers and the pictures: a cloud session, if the owner gives it the files.
  The verdict: the owner's ear.

## T3. `KafkaShm`: decide by a number, then finish or drop

- [ ] Done
- **After:** T0, T1.
- **First:** `docs/RUST_PLAN.md` section 3 says not to build a shared-memory ring: the sound is 48 KB a second, and
  the whole path cost 3 to 6 ms a line when it was measured. T1's chunks may have changed that: many small pieces
  are the one case the plan names. So measure the path with chunks on, piece by piece, on the owner's PC. If the
  transport is not where the time goes, the ring is not merged, and that is a good result.
- **The open question:** which link it replaces (the voice worker to the server, or the server to the bridge). The
  HTTP API and the guard do not change, and the frame format of `app/core/src/server/frames.rs` is the contract.
- **Files, if it goes on:** `shm.rs` from `wip/kafka-shm`, `app/core/src/win/`, `app/core/src/server/{worker,
  voice_worker,supervisor}.rs`.
- **Skills:** `kafka-shm-ring`, `kafka-voice-worker`, `kafka-rust-review`, `kafka-windows-ci`, `kafka-hot-path`.
- **Done when:** either a note in `docs/RUST_PLAN.md` with the measured numbers and the branch left as it is; or
  the ring in, with its logic tested on Linux, two real processes on Windows CI, hostile header values refused, a
  dead peer survived, and the same numbers taken again showing what it won.
- **Who can finish it:** a cloud session for the code and its tests. The numbers: the owner's PC.

## T4. The installer: no PowerShell window, and the app in front

- [ ] Done
- **After:** nothing.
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

## T5. A fresh repository for Beta 0.1.0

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

- [ ] Done
- **After:** nothing. Small.
- `docs/ALPHA_TODO.md` ("Start here" and section 2) and the status table of `docs/PHASE2_DECISIONS.md` say that work
  goes into the phase branch, and that `ServerEngine` and `Transport` default to `python` and `http`. Since 0.13.8
  there is no phase branch, and the defaults are `rust` and `pipe` (commit 9fe0069).
- **Done when:** both say what the code does, and section 10's steps for the Rust build no longer ask the owner to
  switch on what is on already.

# What is next, from the handover of 24 December

The tasks that came out of the handover from the owner's PC (`docs/CONTEXT.md`, section 5), made ready to do. Beta
0.1.0's own tasks are in `docs/BETA_TASKS.md` and are not repeated here: a task below says which of them it feeds. T7
and T8 came from the owner later the same day.

Where they stand on 25 December. The owner merges a green pull request with GitHub's button; the merge paste below is
the other way.

| Task | State | Pull requests |
| :-- | :-- | :-- |
| T0. The work from the PC | Done | |
| T1. The speed work | In `main`, with both changes to the sound off. Two designs that keep the sound are being built on the branch `voice/real-lengths` | #177 |
| T2. The robotic voice | The cause is found. The fix is being built with T1's, the owner has takes to listen to, and the verdict is open | |
| T3. The shared-memory ring | Closed: today's link costs too little for a ring to win anything | #171, #176. #172, an earlier measurement, is open and not needed any more |
| T4. The installer's windows | A draft | #174 |
| T5. A fresh repository | Not begun: it waits for B6.6 and D5 | |
| T6. Documents behind the code | Done | |
| T7. GPT-SoVITS V5 | Measured on a processor. The owner has the takes, and the verdict is open | #178, #179 |
| T8. The Setup Guide and the README | Done | #173, #175 |

A task is done when its "Done when" is true on the exact commit. Each task is one thread, with its own branch and
pull request. Tick it in the pull request that finishes it.

## The owner's part

**T0. Bring the work from the PC to GitHub.**

- [x] Done, 24 December. It came as one branch, `wip/speed-pipelines` (68d2837, one commit on `main` 0e51302): the
  SoVITS speed work in four files of `app/sovits` and `app/shell`, and the ring in `app/core/src/server/shm.rs`. The
  branch is not merged as it is. T1 takes from it what holds; the ring was measured and is out (T3).

**The merge.** When a thread says its pull request is green, you merge it; no thread does. There are two ways, and both
are fine.

- **GitHub's button,** on the pull request's page: "Squash and merge". It makes one commit on `main`, which GitHub
  signs, and it closes the pull request. "Create a merge commit" brings the branch's own commits into `main` as well,
  and GitHub does not show those as verified (#173).
- **The merge paste,** on your PC. It makes one commit, signed with your key. It is for Windows PowerShell 5.1, in the
  repository's folder. Paste one line at a time, with the branch and the title put in. If a line prints an error, stop
  and send what it printed.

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
- **Feeds:** B1.10 and gate A (`docs/BETA_TASKS.md`).
- **What:** the three parts of `wip/speed-pipelines` in `app/sovits`: fixed shapes for the decoder on DirectML, sound
  in pieces, and the GPT's loop. Off for every player until the owner has heard it.
- **In `main` since 24 December (#177):** all three, reworked. The first two change the sound, and are off unless
  `SpeedTrial` asks for them (`docs/R6_SOVITS_ONNX.md`, "Speed work behind a switch").
- **Files:** `app/sovits/src/{gpt,engine}.rs`, `app/sovits/src/bin/sovits_say.rs`, `app/shell/src/sovits.rs`,
  `tools/sovits_arch.py`, `tools/export_sovits_onnx.py`, `app/sovits/tests/parity.rs`, `docs/R6_SOVITS_ONNX.md`.
- **Skills:** `kafka-onnx-voice`, `kafka-hot-path`, `kafka-voice-listen`, `kafka-rust-review`, `kafka-windows-ci`.
- **What is wrong with it as it came** (measured on the processor on 24 December, with a trained voice and with the
  public one; not heard):
  - **The padding changes the sound.** The decoder's graph has no masks (`tools/sovits_arch.py`: "no padding, so there
    are no masks"), and the branch fills the phonemes up with id 0, which is "!". Of the real frames' attention over the
    phonemes, 41% lands on that filling, and 57% inside the text encoder. With the same tokens and the same noise the
    sound moves by 3.7 to 5.9 dB (log-mel distance); a whole new noise seed moves it by 3.9 to 4.2 dB. The noise was
    also drawn for the padded length, so the real frames got other noise than they would alone: put right with #177.
  - **The pieces do not meet in phase.** Nothing lines two pieces up before the fade: of 16 joins inside speech, 12
    had a correlation under 0.5, and the level dips by 2.4 dB in the middle one and 4.8 dB in the worst.
- **Two designs that hold**, tried in PyTorch with a trained voice. They are being built on `voice/real-lengths`, and
  `SpeedTrial` goes when they are in and the owner has heard them.
  - **A decoder that knows the real lengths.** The engine hands in masks for the phonemes, the content and the frames,
    and the place each frame reads its content from. Every shape stays fixed. Padded and alone then differ by -92 to
    -105 dB, and past the end there is exact silence.
  - **Pieces joined inside the decoder.** Cut it in two graphs: up to the latents, and the generator. The latents are
    committed piece by piece on the line's own grid of frames, with the line's own noise, and the generator runs on over
    them. It sees 10 frames either way: run in pieces with 10 frames of context it equals one go to -117 dB. There is
    no join left in the sound, and no crossfade. How much a piece's latents need to see of what was said before is a
    trade against time: with 6 tokens, as on the branch, they are nearly as far from the line decoded whole as another
    noise seed is (6.7 of 6.8 dB); with everything said so far and 8 tokens ahead, 3.8 dB.
- **Done when:** a test holds the padded decode to the one without padding, and pieces to one go; parity passes on
  Linux and Windows; `sovits-say` reports first sound and the time for a second of speech with each part on and off;
  `docs/R6_SOVITS_ONNX.md` has the owner's numbers, taken again from the merged commit; and nothing of it is on for a
  player before the owner has heard it.
- **Who can finish it:** a cloud session up to the green pull request (processor only). The card's numbers and the
  sound: the owner's PC.

## T2. The robotic voice

- [ ] Done
- **What the owner heard:** the trained voice, made with seven clips, sounded robotic in English. The owner had raised
  the sample rate of the original lines "for SoVITS" and suspected that.
- **The cause** (measured on a processor on 24 and 25 December, not heard):
  - **The speed work.** What the owner heard had both parts of T1 in it. Padding makes another take of a sentence, and
    the pieces do not meet in phase: the numbers are under T1.
  - **The clips.** The ones that set the timbre also set how lively the voice is, and calm ones make it flat
    (`docs/SOVITS_V2PRO.md`, section 5).
- **The fix:** T1's two designs, and a voice made again from ten to fifteen clips in the speaker's normal range.
- **The takes** are with the owner, outside the repository. The verdict is open.
- **Still to do in the tree:** the starter pack's words. It asks for two or three more clips: it is to ask for ten to
  fifteen, and to say that the original recording is the best clip. The refusal for an unusual rate says "save it at
  32000, 44100 or 48000": reword it so that nobody raises the rate of a clip that already has a common one.
- **Skill:** `kafka-voice-listen` has the suspects in their order and the checks that need no ear.
- **Rust only.** Scripts that measure a clip are for finding the cause and stay in scratch. If a check turns out to
  be worth having for every voice (a clip whose rate was raised, a clip that clips), it is written in Rust in
  `app/sovits`, where `Clip::prepare` already reads the clip, and it says what it found in words a player can act on.
- **Done when:** the cause is named with its number and its picture, the fix is in, and the owner has heard the
  line before and after and says it is her.
- **Who can finish it:** the fix and the takes: a cloud session. The verdict: the owner's ear.

## T3. `KafkaShm`: a number first

- [x] Done, 25 December. The number says no: today's link from the server to its voice worker costs too little for a
  ring to win anything a player hears. The task is closed and the ring is out of the app. That also ends the session's
  reading of 24 December (`docs/PHASE2_DECISIONS.md`), to finish it behind a switch whatever the link costs.
- **What came:** `app/core/src/server/shm.rs` on `wip/speed-pipelines`: a ring of shared memory for that link, in place
  of the connection each line makes. Nothing in the app ever called it.
- **The gate**, written before anything was measured: the ring is worth finishing only if today's link costs more than
  10 ms for 95 of 100 first sounds, a piece more than 20 ms for 99 of 100, or more than 10 ms of processor time for a
  second of speech.
- **Measured** on Windows in CI, in four runs of 1110 lines each: first sound after 1.1 to 1.6 ms in the middle and 2.1
  to 3.8 ms for 95 of 100; at the worst shape of a line, 1.7 to 5.0 ms for 99 of 100 pieces and 4.5 to 8.2 ms of
  processor time for a second of speech. A ring takes 0.03 to 0.6 ms to the first sound. On the owner's card that sound
  comes after about 160 ms, so a ring could win 1 to 3 ms of it. `docs/RUST_PLAN.md` section 3 has both links side by
  side, and where the time went.
- **What stays:** the measurement of today's link, as a stopwatch with the gate's numbers as its limits (`link_overhead`
  in the `windows` job of `app.yml`), and the skill `kafka-shm-ring` for the next memory two processes share.
- **Where the ring is:** on the branches `t3-shm-decision` and `wip/speed-pipelines`.
- **Not measured:** the owner's PC.

## T4. The installer: no PowerShell window, and the app in front

- [ ] Done
- **Where it stands:** a draft, #174. It has to be green on Windows before it goes to the owner.
- **What the owner saw:** a PowerShell window during an update; and at the end of an install the app opened behind
  the setup window.
- **Why:**
  - The window is there on purpose. `sys::run_update` in `app/shell/src/commands/update.rs` starts `get-kafka.ps1` with
    a new console whenever `InstallerEngine` is not `rust`, or the updater in the exe cannot be used. Hiding it alone
    would hang an update that stops: the script then waits for a key.
  - With the PowerShell installer the app is started while the installer's own window stays open on "Done"
    (`Start-VoiceStudio` in `install/common.ps1`). With the one in the exe, `reopen_app` runs before the window is told
    that the install is done, and the window then stays 4 more seconds (`DONE_FOR` in `app/shell/src/setup.rs`). Both
    windows are centred and the same size, and nothing hands the foreground on (`AllowSetForegroundWindow`).
  - Nothing looks whether a game is running before a window takes the foreground.
- **Skills:** `kafka-installer-ux`, `kafka-ui-review`, `kafka-rust-review`, `kafka-windows-ci`; the platform's
  security review, because it changes how a process is started.
- **Not part of it without the owner's word:** changing the default of `InstallerEngine`. The task may make that
  change ready, with what the decisions log asks for first.
- **Done when:** the Windows checks show setup gone or behind when the app opens, with either installer; no console
  window is shown by the app's own update, and a stopped update still says why; a running game never loses the
  foreground; and the steps only the owner can try are on the list in `docs/ALPHA_TODO.md`, section 10.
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

- [x] Done, 25 December. `docs/ALPHA_TODO.md` ("Start here", sections 1, 2 and 10) and the status table of
  `docs/PHASE2_DECISIONS.md` said that work goes into the phase branch, and that `ServerEngine` and `Transport` default
  to `python` and `http`. Since 0.13.8 there is no phase branch, and the defaults are `rust` and `pipe` (commit
  9fe0069).
- **Done when:** both say what the code does, and section 10's steps for the Rust build no longer ask the owner to
  switch on what is on already.

## T7. GPT-SoVITS V5 beside v2 Pro

- [ ] Done
- **Why:** owner, 24 December: "Don't forget we did plan to test I believe Sovits V5 tts that released recently would be
  nice to see". Until then it was "a later matter" (`docs/PHASE2_DECISIONS.md`). Its weights came out in October 2026.
- **Where it stands:** turbo and dev are measured beside v2 Pro on a processor (#178, #179: `docs/R6_SOVITS_ONNX.md`,
  "GPT-SoVITS V5 beside v2 Pro"), where V5 is far too slow for the game. The takes are with the owner. Left: the owner's
  ear, a number from a graphics card, and the next step.
- **What the owner listens for:** likeness. Of Qwen3-TTS from one clip: it "sounds great but it's bright" and "doesn't
  sound exactly like her"; of SoVITS: "it's my king".
- **What:** V5 in PyTorch, in scratch, on the same lines and the same clip as v2 Pro: likeness by the speaker model,
  brightness, the time, the memory, the licence of the weights, whether it can be trained on a speaker's clips, and what
  an ONNX export would need. No player gets anything from this task.
- **Skills:** `kafka-onnx-voice`, `kafka-voice-listen`, `kafka-hot-path`.
- **Done when:** `docs/R6_SOVITS_ONNX.md` says what V5 is and what was measured, takes of both are in the owner's hands,
  and the next step is named: stay, or a plan for V5 in Rust.
- **Who can finish it:** a cloud session for the comparison on the processor. Which one is her: the owner's ear.

## T8. The Setup Guide and the README

- [x] Done, 24 December: the README with #173, the Setup Guide with #175.
- **Why:** owner, 24 December: the guide page should look "unreal", and the one on GitHub is "alright" but not yet
  "insane"; and "this is Koaxia tts not just for Kafka".
- **What:** `install/tutorial.html` and `README.md`, in the Stage look. Koaxia TTS is the product, and Kafka is the
  first voice in it. Every claim is true for the kit a player gets on that day.
- **Skills:** `kafka-ui-review`, `kafka-installer-ux` for the words about installing; the design and accessibility
  reviews of `SKILLS.md`.
- **Done when:** both read well on a small and a wide screen, in light and dark where that applies, with reduced motion
  and without scripts; the screenshots are in the pull request; and the kit's text checks pass.
- **Who can finish it:** a cloud session.

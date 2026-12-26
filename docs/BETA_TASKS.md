# Beta 0.1.0: tasks

What Beta 0.1.0 is, and why each task is there: `docs/BETA_PLAN.md`. A task is done when its "Done when" is true on the
exact commit, not before. Tick it in the PR that finishes it. **After** names what must have landed first; D1 to D6 are
the owner's answers (plan, section 4).

[Beta trial checklist](BETA_TRIAL.md) covers the current candidate, the evidence needed from each
workflow and the separate live sound and upgrade tests.

## The owner's tasks

- [x] **O1. Say go**, and answer D2 to D6. Done on 23 December, except D5 (the licence). D1 was settled
  on 24 December in favour of the public voice.
- [ ] **O2. The starter pack** (B1.4): one paste. It asks for your GPT-SoVITS folder, your epochs and your clips, makes
  your voice, and lets you hear it beside the public one. Then the speed test: a few minutes of play when it asks for it.
  Send back the report.
- [ ] **O3. Export your trained voice**: part of O2 now (your change of 24 December). Another epoch, or a newer pack, is
  one key in the same window.
- [ ] **O4. Second speed test** (B1.10), with the new model files and with your own voice. Then gate A: is she fast
  enough, and is it her?
- [ ] **O5. Gate B:** put your voice folder in its place, pick it in the Models tab, and play.
- [ ] **O6. Gate D:** the checklist on the trial kit, then your OK for Beta 0.1.0.

Also needed on 0.13.8: try the default Rust server and pipe with WoW, and test the optional Rust installer
(`docs/ALPHA_TODO.md`, section 10).

## The Manager's task

- [x] **M1. Log it.** *After: O1. Before any chat starts.* A dated entry in `docs/PHASE2_DECISIONS.md` with the owner's
  words, their answers, and the older entries that each one replaces. Later answers get their own entries.
  - Done when: nothing in the log contradicts the plan.

## Phase 1: prove the voice (chat B1)

- [x] **B1.1 Guards first.** *After: M1.* Bring only the private-voice guards of PR #83 to the phase branch.
  - Files: `.gitignore`, `tools/hygiene.py`, `tools/kit.py`, `tools/make_kit.sh`, their tests.
  - Done when: a PR that adds a `voice.json` or an `.onnx` file fails CI.
- [x] **B1.2 Merge the engine.** *After: B1.1.* Bring PR #83 up to the phase branch and land it. Nothing uses it yet.
  - Done when: all checks are green with `app/sovits` in the workspace.
- [x] **B1.3 Measuring mode.** *After: B1.2.* `sovits-say` writes one JSON for each run: device and card, driver, ONNX
  Runtime version, load time, time for a token (middle and 95th percentile), start of line, decoder, first sound,
  time for a second of speech, peak memory and graphics memory; and it can repeat. DirectML asks for the fast card.
  CUDA gets sane options (convolution search, memory growth, limit).
  - Files: `app/sovits/src/{gpt,engine}.rs`, `app/sovits/src/bin/sovits_say.rs`, `app/lux/src/engine.rs`,
    `tools/sovits_table.py`.
  - Done when: CI prints every field on the processor, and the table tool reads it.
- [x] **B1.4 Test bundle.** *After: B1.3.* A zip and one line to paste: `sovits-say.exe`, ONNX Runtime 1.24.4 with
  `DirectML.dll`, ONNX Runtime 1.26 for CUDA (with the CUDA files of the kit's own PyTorch), the public voice, the
  lines, a script. It names each device, never `auto`. It runs idle, then asks for the game, then writes one report
  without names or paths in it. *Since 24 December a starter pack:* it also makes the owner's own voice from their
  weights and clips (O3), with a Python of its own, and says the lines with both voices.
  - Done when: it runs on a clean Windows runner for the processor. Then the owner runs it (O2).
- [x] **B1.5 The runtime that ships, in CI.** *After: B1.2.* The parity test and the speed run on ONNX Runtime 1.24.4's
  DirectML build, with the processor. CI has only used 1.32.
  - Done when: parity passes on Windows with that DLL.
- [x] **B1.6 Two graphs instead of one.** *After: B1.2. Does not wait for O2.* A start graph and a step graph with every
  shape fixed: cache of 512, 1024 or 2048 places, a write position, a mask; opset 17 to 20, standard operators only.
  Nothing that changes from step to step is a parameter of Slice, Range, Expand, Reshape, Tile, ConstantOfShape,
  Trilu or Unsqueeze.
  - Files: `tools/sovits_arch.py`, `tools/export_sovits_onnx.py`, its test.
  - Done when: `--verify` gives the same greedy tokens as PyTorch on the six lines, and refuses a step graph with a free
    shape or with a changing value in one of those places.
- [x] **B1.7 The engine's loop for it.** *After: B1.6.* Two sets of cache buffers on the device, bound once and swapped.
  A longer line takes a longer cache or is split. Old exports still work.
  - Files: `app/sovits/src/{gpt,config}.rs`, `app/sovits/tests/parity.rs`.
  - Done when: parity passes with both layouts on Linux and Windows, and the time for a token is reported for both.
- [x] **B1.8 Half precision.** *After: B1.6.* `--fp16`, logits in full precision, a drift check like the int8 one; the
  engine takes the cache's type from the graph.
  - Done when: the drift is inside a written limit, and the engine loads it. The owner's second test proves the sound.
- [x] **B1.9 Ready for live use.** *After: B1.2.* Stop at any token, a length limit from the text, a warm-up line, a
  seed that changes without a reload, and errors that tell "nothing to say", "stopped" and "card lost" apart.
  `onnx_status` accepts a folder with only the int8 model.
  - Done when: a test stops a line within one token and the next line starts at once; parity is unchanged.
- [ ] **B1.10 Choose the device by a test line.** *After: B1.7, B1.8.* Load, say a short line, check numbers and time,
  accept or go on; keep the reasons and the name of the chosen card. int8 on the processor, fp16 on a card. Then the
  second bundle for the owner (O4). It can also speak with a voice folder the owner names: its takes stay on that
  PC, and the report says only "own voice".
  - If a card is slow at lines of a new length: the decoder is still built again for each (`docs/R6_SOVITS_ONNX.md`),
    and needs a few fixed lengths as the GPT has.
  - Done when: a device that loads and then fails ends on the processor with its reason, and `docs/R6_SOVITS_ONNX.md`
    has the owner's numbers for idle, limited and unlimited game.
- [x] **B1.11 v2 Pro Plus beside v2 Pro.** *After: B1.4. The owner, 24 December: "Sovits v2 pro or ultra whichever's
  better".* The public Plus weights, pinned, through the same export and parity test; one table; the six lines by both.
  The starter pack lists the epochs of both versions.
  - Done when: parity passes with both on Linux and Windows, `docs/R6_SOVITS_ONNX.md` has the table, and the takes
    are there to hear. Nothing waits for it: the owner's trained weights are v2 Pro.
- [x] **B1.12 The pack makes a voice as GPT-SoVITS's own window does.** *After: B1.4.* With extra clips the timbre
  comes from those alone (`--timbre all` is the other way, and `voice.json` says which), and in "Listen" both voices
  say the long line a second time in one piece.
  - Done when: the pack's run on a clean Windows has both, and key 4 makes a voice of an older pack again that way.

**Gate A.** The limits in the plan, section 7, and the owner's ear. If no card passes, the owner decides here between
CUDA as a download and the processor. B2 goes on either way.

## Phase 2: she speaks in the app (chats B2 and B4, and one task of B5)

- [x] **B2.1 Shared frames.** *After: M1.* The frame writer, end frame and hang-up watch in
  `app/core/src/server/frames.rs`; the key's names shared.
  - Done when: every server test passes unchanged, and no empty or odd frame can be made.
- [x] **B2.2 The worker's server, with a stub voice.** *After: B2.1.* `app/core/src/server/voice_worker.rs` behind a
  trait; the test program `kafka_supervisor` gets the same mode.
  - Done when, on Linux with the real supervisor: a line is said, a hang-up stops it, a wrong key gets 403, and ending
    the server ends the worker.
- [x] **B2.3 Loading and failing.** *After: B2.2.* `restarts.txt`, the waits, the limits, `last-load.txt`, the watch on
  the parent, resting and waking. Picking another model clears the old one's record.
  - Done when: the matching cases of `server/tests/test_httpd.py` pass in Rust, and a record written by one language
    reads the same in the other.
- [x] **B2.4 The program follows the model.** *After: B2.2.* In `cli.rs`, used by both places that build the command
  line; the new id in the catalogue's checks and among the ids that hand-added engines cannot take. SoVITS is in the
  Rust server's list only. The two tests that hold both lists equal (`server/tests/test_hardware_hf.py`,
  `app/core/src/server/models/tests.rs`) allow exactly this difference.
  - Done when: switching Python, Rust, Python changes the program and keeps the other options, and both servers' tests
    are green.
- [x] **B2.5 Text rules in Rust.** *After: M1.* Initials, plain punctuation, one sentence at a time, and a voice's own
  word list, for this voice only.
  - Done when: Rust and Python give the same answer on shared cases ("LGD", Roman numerals, "3:30").
- [x] **B2.6 Sound out.** *After: B2.1.* 16-bit, frames; WoW's speed setting by a port of
  `server/kafkatts/stretch.py`. (32 to 24 kHz comes with B2.7, in the adapter.)
  - Done when: speeds -10, 0 and 10 give 0.4, 1 and 2.5 times the pace at the same pitch, against shared vectors.
- [x] **B2.7 SoVITS behind the worker.** *After: B1.9, B1.10, B2.3 to B2.6.* `--voice-worker` in
  `app/shell/src/main.rs`, before the one-window check. ONNX Runtime from the install folder by its full path only.
  Above-normal priority on a card, normal and fewer threads on a processor.
  - Done when: on Windows CI a line goes from the bridge through the pipe to SoVITS and back.
- [x] **B2.8 Phrase cache.** *After: B2.2.* Memory and disk, keyed by the text, WoW's speed, the voice's own settings
  (speed, pause, seed), which model file ran, and the content of the voice files.
  - Done when: a repeated line plays without the engine, also after a restart, and a changed voice or setting never
    replays old sound.
- [x] **B2.9 Wait for her after a rest.** *After: B2.7.* Hold the first line when her last load and first sound fit in
  the time; else the backup voice, as today.
  - Done when: tests cover fits, does not fit, and a load that takes longer than last time.
- [x] **B2.10 Every process check knows the new programs.** *After: M1.* `app/core/src/launch.rs`,
  `app/core/src/install/rules.rs`, `app/core/src/win/install/procs.rs`, `install/common.ps1`.
  - Done when: Stop, update and uninstall find a `--voice-worker`, a `--backup-voice` and a `koaxia-phonemes.exe` from
    the install folder that outlived the server, and never take one of them for the open app, in Rust and PowerShell.
- [x] **B2.11 The reason reaches the app.** *After: B2.7.* `Worker::health` moves the child's `device_reason` to
  `worker.status`.
  - Done when: a voice on the processor shows why, and the keys of `/health` are unchanged.
- [ ] **B2.12 The Rust server and the pipe for everyone.** *After: D6.* The default changed in
  0.13.8 (9fe0069) in the app, the bridge and `kafka_server.py` together with `switch_vectors.txt`.
  - Done when: an Alpha with it has been out before B5.5 lands, and what players reported is fixed.
- [x] **B4.1 Which device, and why.** *After: B2.11.* From `backend` and `worker.status` into one place in core; the
  pages read it from there, with the name of the card the voice chose.
  - Done when: tests cover a card, a processor with a reason, resting, and an older server that says nothing.
- [x] **B4.2 A voice folder is a card.** *After: B2.4.* `%USERPROFILE%\Koaxia voices\<name>\`. Its card, badge, words
  and rest time. No Remove button, no path shown. `app/core` gets the check of the folder from `app/shell`, which
  passes `kafka_sovits::onnx_status`.
  - Done when: without a folder the list is today's; with one there is one more card, it can be picked and stays picked
    after a restart; an update and an uninstall keep the files; no card says "0 GB VRAM".
- [x] **B4.3 The tabs.** *After: B4.1.* Health, Models and Voice words, the resting stability row, the counters.
  - Done when: no page names the graphics card while the processor speaks, and every page still fits without scrolling.
- [ ] **B4.4 Speed and pause.** *After: B4.2, B2.7, B2.8.* Two controls with "back to the recipe", kept in a file of
  their own. #159 added the worker side. The Alpha 0.14.0 candidate adds the controls on Models.
  The next-line listening check and a return to the recipe still need a live voice.
  - Done when: a change is heard on the next line without a restart, and no HTTP route changed.
- [x] **B4.5 Previews.** *After: B4.3.* The four states on SoVITS, plus: processor with a reason, resting, an own voice.
  - Done when: `node tools/shot_app.js --state all --tab all` ends without an error and every new state is in the PR.
- [x] **B5.3 The runtime in the kit.** *After: B1.5.* `onnxruntime.dll` and `DirectML.dll` beside the exe, in the full
  kit and in the small update, with hashes and licence texts. Both installers copy them, and uninstall knows them.
  - Done when: on a Windows runner the small update over the published kit (0.13.7 by now, not 0.13.6) leaves them in
    place, and `--voice-worker` starts with them.

**Gate B.** An Alpha with B2, B4 and B5.3, published with the owner's OK for it. The owner's own voice folder is on
their PC, and she speaks in WoW. Other players see nothing new.

## Phase 3: no Python left (chats B3 and B5, and two tasks of B4)

- [ ] **B3.1 The phoneme helper.** *After: D4.* `koaxia-phonemes.exe` in its own top-level folder with the GPL-3.0 text,
  built in CI with espeak-ng at Piper's commit, English only. Ends when its input closes.
  - Done when: on Windows it answers like `phonemize_stdio.py` with piper-tts 1.9.0 on several hundred lines: chat,
    names, numbers, other scripts.
- [ ] **B3.2 Piper's model in Rust.** *After: B1.2.* On the processor, two threads. Settings from the voice's json. Not
  a translation of Piper's source.
  - Done when: the model's input numbers equal today's on the test lines, and length and loudness are inside the spread
    of repeated Python takes.
- [ ] **B3.3 `--backup-voice`.** *After: B3.1, B3.2.* Today's protocol between `piper.rs` and Python, spoken by the exe;
  the long first sentence in a hurry is still split. `piper.rs` takes a program and arguments. The helper sits in a
  kill-on-close job of its own and gets half a second for an answer.
  - Done when: the Piper tests pass with no Python; a helper that is ended and one that hangs in the middle of a line
    both recover by the next line; and ending `--backup-voice` leaves no helper behind.
- [ ] **B3.4 Fast enough, and still her.** *After: B3.3.* First sound of a rescued line on Windows; the owner compares
  old and new.
  - Done when: 95 of 100 rescued lines start within 1.2 s beside a load, and the owner hears no difference.
- [x] **B5.1 The name Beta 0.1.0.** *After: M1. Goes into the next Alpha.* The display rule (plan, section 4) in all
  four readers and every place that prints the raw number, and in `docs/VERSIONING.md`.
  - Done when: the shared vectors have `kit-v0.100.0`, `kit-v0.100.1`, `kit-v0.200.0` and an offer from `kit-v0.13.6`,
    and pass in Rust, Python and PowerShell 5.1.
- [ ] **B5.2 The release workflow knows it.** *After: B5.1.* Title and notes say Beta. A number that is not above the
  newest kit is refused. A switch leaves the small update file out. A dry run keeps its kit for a few days, so that
  the owner can try it.
  - Done when: a dry run with 0.100.0 is right, and 0.1.0 is refused with the reason.
  - Offline tests cover both numbers, the full-only files and the notes. The Actions trial needs the
    Windows phoneme helper and B5.6 native kit checks. See `docs/VERSIONING.md` for the trial.
- [ ] **B5.4 The public voice in the kit.** *After: B1.8.* Fetched, exported and checked by the kit's build; its folder
  among those whose hashes are compared; licence texts with it. If two exports differ in a byte, export once and pin
  that file. D1 keeps the trained voice private.
  - Done when: changing one byte of it, or putting another `voice.json` in its place, fails the kit's check.
- [ ] **B4.6 SoVITS is the default.** *After: B4.2, B5.4, gate B.* The kit's own voice is the first card and the
  default. A saved Qwen, LuxTTS or hand-added engine moves to it. A kit without Python lists no engine from
  `server\engines`, leaves the folder alone, and says so in the log.
  - Done when: a fresh PC and one with each of those saved start on SoVITS.
- [ ] **B5.5 The server starts without Python.** *After: B2.12, B3.3.* From its own settings; the task,
  `start-server.cmd` and the bridge run the exe. In a kit without the Python server nobody reads `ServerEngine`: the
  test is whether `server\kafka_server.py` is installed. The installer removes `ServerPythonw` before it starts the
  server.
  - Files: `app/core/src/launch.rs`, `app/core/src/server/{run,cli}.rs`, `app/shell/src/host.rs`, `bridge/src/client.rs`
    with its DLL, `server/tests/switch_vectors.txt`.
  - Done when: the server answers `/health` and a line from the bridge is spoken, on a Windows runner without Python and
    on one where the old `venv\` is still there and the player has `ServerEngine` `python` saved.
- [ ] **B5.6 A kit without Python.** *After: B5.4, B5.5, B4.6.* New required files, a check that no `python*.exe`, `.py`
  or `.whl` is inside, the Visual C++ runtime kept, and everything the updater in 0.13.6 wants (plan, section 6,
  B5).
  - Done when: a dry run builds and checks it and prints its size, and 0.13.6's own updater code calls it whole.
- [ ] **B5.7 The installer without Python.** *After: B5.6, #116, #118.* Only in the exe's installer. No stop without an
  NVIDIA card, the disk space the new kit needs, `Install.cmd` starts the exe. The helpers in `python.rs` that
  others use move out first. `get-kafka.ps1` starts the exe's installer for a Beta kit and treats Alpha kits as
  before.
  - Done when: a clean install on Windows without Python and without a graphics card ends with Kafka speaking, from the
    one line and from an unzipped kit.
- [ ] **B5.8 Cleaning up an Alpha.** *After: B5.7; D3.* After the new voice has spoken: `venv\`, the kit's `python\`,
  the kit's Qwen. Never through a link, never what is not provably the kit's. Voices the player downloaded stay; the
  installer names their folder and size.
  - Done when: an update from a 0.13.6 stand-in leaves none of the three and everything of the player's, and one that
    fails before she speaks leaves all of it.
- [ ] **B5.9 Uninstall knows the new kit.** *After: B5.7.* `Uninstall.cmd` starts the exe's `--uninstall`. The voice,
  the runtime and the phoneme helper are on the lists of what is the kit's.
  - Done when: after an uninstall nothing of the kit is left, and everything of the player's is, their voices folder
    included.
- [ ] **B5.10 Small updates again.** *After: B5.7.* The kit lists its parts by SHA-256; a missing or changed one means
  the full kit (exit 5).
  - Done when: tests show 0.13.6 to Beta by the full kit, Beta to Beta by the small one, and a changed voice by the full
    one.
- [ ] **B4.7 Tools and texts.** *After: B5.7.* Kafka Doctor, Test Kafka Voice, the guide, the README and the installer's
  words: no Python; an NVIDIA card is not required; tested on an NVIDIA RTX card, and on AMD and Intel cards it is
  tried and the processor takes over if it fails, until somebody has run the test bundle on one.
  - Done when: Doctor finds nothing wrong on a healthy PC without Python or an NVIDIA card, and its report names the
    device and the reason.

**Gate C.** B6.1 is green.

## Phase 4: Beta 0.1.0 (chat B6)

- [ ] **B6.1 A Windows PC without Python, in CI.** *After: B5.8, B5.9, B5.10.* Clean install, a spoken line, an update
  from an Alpha stand-in by both updaters, an uninstall.
  - Done when: the job is green, and it fails if a Python program starts at any point.
- [ ] **B6.2 Security review of the whole.** *After: B5.10.* New processes, the voices folder, the phoneme helper, what
  is loaded from where, the kit's checks.
  - Done when: findings are fixed, or accepted by the owner.
- [ ] **B6.3 Licences.** *After: B5.6; D4, D5.* Full texts for everything in the kit, the helper's source beside it,
  `DirectML.dll` with its two files, the project's own licence.
  - Done when: the kit's check fails when one is missing.
- [ ] **B6.4 Numbers.** *After: B6.1.* Size, memory, idle use and first sound: Alpha beside Beta.
- [ ] **B6.5 The owner's checklist and the release notes.** *After: B6.1 to B6.4.* The checklist runs on the dry run's
  kit. The notes say what is gone, what the update card calls it, and how to go back.
- [ ] **B6.6 Release.** *After: gate D; D1.* One frozen commit, every check green on it, and the owner's OK for this
  release, which includes moving `main` to it: from then on its `get-kafka.ps1` serves everyone. Then the Manager
  runs `kit.yml` from `main` for 0.100.0 as a pre-release, with the small update file switched off.

## Later

LuxTTS in Rust. NVIDIA's own provider through Windows ML. About ten ready voices with heroes. Signed releases.

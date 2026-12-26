# Beta 0.1.0: Kafka by SoVITS, all in Rust, no Python

The owner, 2026-12-23: "If you could write a handover on how to impliment Sovits into this rust build to be fully rust
that would be insane so beta 0.1.0 can be that". This is that handover: what Beta 0.1.0 is, how it works, in which order
to build it, and what only the owner can decide. The task list is `docs/BETA_TASKS.md`. Section 5 has the order and the
gates, section 6 how to build each part.

It was read in the code on 2026-12-23 (phase branch b5917a3, the SoVITS branch of PR #83 at 8137c01) or in the source
named. What nobody has measured is called that.

## 1. What Beta 0.1.0 is

| | Alpha 0.13.6 | Beta 0.1.0 |
| :-- | :-- | :-- |
| Kafka's main voice | Qwen3-TTS, copying a ten-second clip | GPT-SoVITS v2 Pro |
| Runs in | Python and PyTorch, NVIDIA cards only | `Koaxia TTS.exe`: on the graphics card if it passes the test, else on the processor |
| Backup voice | Kafka's Piper voice, in Python | the same Piper voice, in Rust |
| Python on the player's PC | yes, with PyTorch. With the Qwen model it is most of the 13 GB the voice takes | none |
| Download | 7.8 GB in four parts | about 0.45 to 0.75 GB in one part (added up from known sizes, not built yet) |
| First line after ten quiet minutes | the backup voice, for about 15 seconds | on a processor her own voice, because she stays loaded. On a graphics card her own voice if she is back in time (not measured), else the backup voice |

Python stays on the build side only: exporting a voice, building the kit, the tests.

**Not in it:** Qwen3-TTS and LuxTTS (both need Python today) and voice engines added by hand (they are Python code).
They stay in the last Alpha. LuxTTS can come back later: its Rust engine exists (`app/lux`).

## 2. Where we are

**Done**
- The voice bridge, the app, the server and the named pipe are Rust. The server and the pipe are switched off until the
  owner's live check on 0.13.6 and their OK to turn them on for everyone.
- The installer is Rust, switched off too. Its rules for keeping the player's files (#118) and its window (#116) are
  landing.
- SoVITS speaks in Rust (`app/sovits`, PR #83). The full-size model says a line exactly as the original does (six lines,
  checked once against GPT-SoVITS's own code). The small model (int8), meant for processors, is faster but reads each
  line a little differently, so it needs the owner's ear. On a processor it makes a second of speech in 0.2 to 0.55
  seconds, takes 0.8 to 0.9 GB of memory and is ready in about a second. That was without a game running. On the Windows
  test machine the owner's long listening line started after 5.0 seconds. That is too late: the backup voice would say
  it.

**Not done**
- **Nobody has run it on a graphics card.**
- Nothing in the app uses it. Its branch is 263 commits behind, and merges without a conflict.
- Python still runs the voice worker and the backup voice. The Rust server will not even start unless `pythonw.exe` is
  there (`plan_with_engine` in `app/core/src/launch.rs`).

## 3. How it works when it is done

```
WoW -> voice bridge (Rust DLL) -> named pipe -> Koaxia TTS.exe --server          word list, routing, deadlines
                                                  |- Koaxia TTS.exe --voice-worker   SoVITS, graphics card or processor
                                                  '- Koaxia TTS.exe --backup-voice   Piper's model, processor only
                                                       '- koaxia-phonemes.exe        espeak-ng, GPL-3.0, on its own
Koaxia TTS.exe                         window and tray
Koaxia TTS.exe --install / --update    the installer
```

- **One exe, several processes.** A graphics driver that crashes, a model that hangs or a card that is reset is cured
  only by ending the process, and the release exe ends on any panic. So the voice never runs inside the server or the
  window. This replaces "in-process" in the R6 decision of 2026-12-15 and in `docs/SOVITS_V2PRO.md`: it is the same exe,
  started as a process of its own.
- **The server hardly changes.** The voice worker answers the same small HTTP requests as today's Python worker
  (`docs/skills/kafka-voice-worker`). Routing, resting, restarts, deadlines and the hand-over to the backup voice exist
  and are tested. The HTTP API and the guard stay as they are.
- **The backup must be quick.** The server gives the main voice 4.8 seconds to make its first sound, and the bridge
  gives up at 6. So the backup has about 1.2 seconds. Piper's model makes a 7-second line in about 0.3 seconds on a
  processor. SoVITS on a processor takes up to 2.8 seconds to start an ordinary sentence (Windows CI, Ryzen 5000 class),
  so it cannot be the only backup.
- **GPL code stays apart.** Only `koaxia-phonemes.exe` contains espeak-ng. It has its own folder and its own licence,
  and is asked over stdin and stdout. Nothing of Piper's own code is copied or translated.

## 4. Decisions

### For the owner

**Answered on 23 December: D2, D3, D4 and D6, each as recommended** (`docs/PHASE2_DECISIONS.md`). D1 was settled on 24 December. D5 remains open.

| # | Question | Recommendation |
| :-- | :-- | :-- |
| D1 | Which voice do players get? | The public SoVITS model copying Kafka's clip. The trained voice stays private. |
| D2 | May Qwen3-TTS, LuxTTS and voice engines added by hand leave with the Beta? This replaces two earlier decisions (LuxTTS and Qwen 0.6B stay usable; engines added by hand stay). | Yes, because they need Python. An engine's files stay where they are, but it stops speaking. Your own SoVITS comes in as a voice folder instead. The last Alpha keeps everything. |
| D3 | May the update to the Beta delete Python, PyTorch and the kit's Qwen model once the new voice has spoken? This replaces two earlier decisions (an update keeps the models, and a working Python). | Yes: that is most of the 13 GB. Going back then means the 7.8 GB download again. Voices you downloaded in the Models tab stay until you delete them. |
| D4 | May the kit carry a small helper under the GPL-3.0 licence, with its source beside each kit? It keeps the backup voice the one players know. | Yes. Today's kit already carries the same GPL code inside a Python package. |
| D5 | The project has no licence, so on paper nobody may copy or change our code. What may others do with it? | Your call. MIT is the usual choice if you are happy for others to use and change it with our name kept on it. The helper is GPL-3.0 either way, and the pictures and the voice are not covered. Needed before the Beta. |
| D6 | After your checks: may the Rust server and the pipe, and later the Rust installer, be switched on for everyone? | Yes, in an Alpha before the Beta, so that players have used them while the Python ones can still step in. |

### Settled here

These are technical choices for the builders. For the owner, in short: players will see "Beta 0.1.0", but the release
page and the file names say 0.100.0, because the updater would take 0.1.0 for something older than 0.13. The first Beta
is a full download. The sound settings are the ones from the owner's own trial.

- **The number behind the name.** The updater compares numbers, and kit-v1 already is 0.1.0, so a kit tagged 0.1.0 would
  never be offered to anyone. Beta 0.X.Y is tagged `kit-v0.(X x 100).Y`: **Beta 0.1.0 is `kit-v0.100.0`**, Beta 0.1.1 is
  `kit-v0.100.1`, Beta 0.2.0 is `kit-v0.200.0`. It sorts above every Alpha and below 1.0.0. Parsers and ordering stay,
  only the words shown change: major 0 with a minor of 100 or more that divides by 100 reads "Beta 0.X.Y", every other
  0.x.y stays "Alpha". This replaces the rule in `docs/VERSIONING.md` that every 0.x.y is an Alpha. A Beta is still a
  pre-release on the `alpha` update channel. Apps up to 0.13.7 will call it "Alpha 0.100.0" in their update card, and
  nothing can change that. So the rule goes into the next Alpha: players on that one see "Beta 0.1.0" offered.
- **DirectML first.** It is Microsoft's way to use a graphics card, made for any DirectX 12 card (NVIDIA, AMD, Intel),
  and adds 40 MB. Whether this voice runs well on it is not known yet; gate A finds out. NVIDIA's own files (CUDA) add
  about 1.3 GB on disk. They are measured too. If DirectML fails and CUDA passes, the owner chooses at gate A between an
  optional download and the processor.
- **The first Beta has no small update file.** Today's updaters take the small file when Python, Qwen and Piper are in
  place, and neither looks for the new voice. The one in the exe is fixed in 0.13.6, though it takes exit 5 from the new
  kit as "get the full kit". The default one is `get-kafka.ps1` on `main`, which can still change.
- **One installer.** The path without Python is written once, in the exe's installer. The kit keeps a small
  `install\install.ps1` that starts it, because older updaters refuse a kit without that file.
- **Names on the wire stay.** `qwen` in `/health` and in `X-Kafka-Voice` already means "the main voice". Only what
  people read changes. The model's id is `sovits-v2pro`, not `sovits`, which the Python recipe uses.
- **The recipe's settings are fixed** (`docs/SOVITS_V2PRO.md`): top_k 15, top_p 0.85, temperature 0.85, repetition 1.35.
  The app offers two: speed (0.95) and the pause between sentences (0.3 s). The Voice stability row rests for this
  voice. "Steady" must never mean top_k 1: one line then ran on for 23 seconds.

## 5. The order, with four gates

Six chats, never more than two building at once. Each gets its brief when it starts; briefs are not in the repo.

| Phase | Chats | What it delivers | Gate |
| :-- | :-- | :-- | :-- |
| 1. Prove the voice | B1 | SoVITS on the owner's card, fast enough beside the game | **A.** The numbers pass (section 7), and the owner likes the voice |
| 2. She speaks in the app | B2, B4 | A voice folder on the owner's PC shows up as a card in the Models tab, and WoW speaks with it. Python is still there, and other players see nothing new | **B.** The owner hears their own trained voice in WoW, on an Alpha |
| 3. No Python left | B3, B5 | The backup voice, the server's start, the kit and the installer without Python | **C.** A Windows PC without Python installs, speaks, updates and uninstalls, in CI |
| 4. Beta 0.1.0 | B6 | Proof, licences, notes, the owner's checklist | **D.** The owner's live checks and their OK for this release |

- **Can start first:** B1, as soon as the owner says go; and the version rule (B5.1), which belongs in the next Alpha.
- **B3** fills any free place once D4 is answered and PR #83 has landed.
- **Before gate B:** check the Rust server and pipe on 0.13.8, because only the Rust server can start
  the new voice.
- **Before the installer work (B5.7 on):** #118 and #116 are in, the owner has tried the Rust installer, and players
  have used the Rust server for a while (D6).

## 6. How to build each part

### B1. The engine and the graphics card

**Start:** merge PR #83. Its guards against publishing a private voice (`.gitignore`, `tools/hygiene.py`,
`tools/kit.py`, `tools/make_kit.sh`) go first, as their own small PR: CI's hygiene job runs the base branch's copy.

**First numbers.** `sovits-say --model <folder> --provider directml|cuda|cpu --bench 3 --json <file> "text"` works
today, so the owner's first test needs no change to the engine. It needs a bundle they can run with one paste:
`sovits-say.exe`, the runtime files, the public voice, and a script that runs every case and writes one report. CI
uploads only the public voice so far, and keeps it for a day. Two traps:
- `--provider auto` falls back to the processor without a word. Name the provider, and check `device` in the report.
- For CUDA, use ONNX Runtime 1.26 with the CUDA 12.8 files that the kit's own PyTorch already has on that PC. That
  avoids a 900 MB download for a test (not tried yet).

**The model file has to change for DirectML.** The GPT keeps a cache that grows by one step for every token, 25 for each
second of speech. DirectML's provider builds its program again whenever an input's shape differs from the last one (read
in ONNX Runtime 1.24.4, `DmlRuntimeFusedGraphKernel.cpp`). So today's `t2s.onnx` is the worst case for it. Export two
graphs instead: one that reads the start of the line, and one step graph in which every shape is fixed. That one has a
cache of 512, 1024 or 2048 places, a write position, and a mask over the unused places.

**Fixed shapes are not enough.** The same code also rebuilds when the *value* of an input that it reads in processor
memory changes, and the write position changes at every step. So the write position and the token may only go in as
data: the indices of ScatterND, ScatterElements or Gather, an Add, or a comparison. Never as a parameter of Slice,
Range, Expand, Reshape, Tile, ConstantOfShape, Trilu or Unsqueeze. The export's own check looks for both causes.

Use standard operators of opset 17 to 20 only, so that the processor, CUDA and DirectML share the graph. It may speed up
the processor too: only 28 % of a step of the int8 model is matrix work today. A line longer than the cache takes a
longer one or is split, and is never cut in silence.

**Then half precision** (fp16) for graphics cards, with the logits kept in full precision. The small int8 model is for
processors only.

**What the engine still needs for live use:** a check at every token whether to stop, a limit on a line's length worked
out from its text, a warm-up line, a seed that can change without a reload, and errors that tell "nothing to say",
"stopped" and "the card is gone" apart.

**Choosing the device.** For each device in turn: load, say one short line, check the numbers and the time, and only
then accept it. Keep every refusal with its reason, and report the name of the card it chose. Ask DirectML for the fast
card, or a laptop may take its slow one. One process can hold only one ONNX Runtime build, so another build means a
fresh process.

### B2. The voice worker and the server

The contract, field by field, is in `docs/skills/kafka-voice-worker/SKILL.md`. In short:

1. **Shared frames.** Move the frame writer and the hang-up watch out of `supervisor.rs` into their own module.
2. **The worker's server in `app/core`,** behind a small trait: load, warm up, say (text, where the sound goes, still
   wanted?), lost the card? A stub that hums a tone comes first, so the real supervisor can drive it on Linux before any
   model is involved. `app/core` stays free of ONNX Runtime; `app/shell` brings the engine.
3. **Loading and failing** as the Python worker does it: the `restarts.txt` record, the growing waits, the time limits,
   the watch on the parent. **A trap in today's code:** a new model inherits the old one's failures. A player whose Qwen
   fails and who then picks SoVITS could wait up to 30 minutes. Clear the record when another model is picked.
4. **The program follows the model.** Both places that build the worker's command line go through
   `cli::replace_worker_model_args`. Choose the program there, or a switch to SoVITS starts Python with a model it does
   not know. Only the Rust server lists SoVITS: the Python one could not start it.
5. **Text, speed and sound.** The three text rules ("L G D,", plain punctuation, one sentence at a time) and the voice's
   own word list exist only in Python. So does the stretch that follows WoW's speed setting (0.4 to 2.5 times; the
   engine takes 0.5 to 2). Port all of them against shared test cases. The engine gives 32 kHz and the server wants 24:
   `kafka_lux::dsp::resample` does it.
6. **The phrase cache,** so a repeated line plays at once. Its key covers the text, WoW's speed, the voice's own
   settings, which model file ran, and the content of the voice files. Otherwise a changed voice or pause replays old
   sound.
7. **After a rest, wait for her.** Today the first line after a rest always goes to the backup voice. When her last load
   and first sound fit in the 4.8 seconds, hold the line for her. Free a graphics card after ten quiet minutes. Never
   unload from a processor.
8. **Pass the reason on.** When the voice runs on the processor because the card failed, the app has to say why. The
   server builds the `worker` part of `/health` itself and drops what the child puts there, so `Worker::health` takes
   the child's `device_reason` and moves it to `worker.status`.
9. **Every process check learns the new programs** (`is_server_process`, the installer's `role`, `common.ps1`): the
   voice worker, the backup voice and the phoneme helper. Otherwise an update takes one for the open app, or misses one
   that keeps a file locked.

### B3. The backup voice without Python

- **`koaxia-phonemes.exe`:** a small GPL-3.0 program in its own top-level folder, outside the app's workspace. It links
  espeak-ng at the commit Piper pins and answers over stdin and stdout, as `server/kafkatts/phonemize_stdio.py` does,
  plus a list with one entry for each sentence. English data alone is under 1 MB. LuxTTS can use it later.
- **Piper's model in Rust:** `en_US-kafka-medium.onnx` (63.5 MB, already in the kit) through the loader that `app/lux`
  has. Read the settings from the voice's json. Write it from its behaviour, not from Piper's source, which is GPL. Two
  threads are as fast as four.
- **`--backup-voice`** speaks the protocol that `app/core/src/server/piper.rs` uses with Python today, so the server
  changes only which program it starts. It looks after the helper itself: a kill-on-close job of its own, at most half a
  second for an answer, then it ends the helper, starts a fresh one and reports the line as failed. Without that, one
  hanging helper would hold up every backup line for a minute, because `piper.rs` has one limit of 60 seconds for a
  whole line.
- **Proof:** the same phoneme numbers as today's Piper on several hundred lines. The sound cannot match bit for bit,
  because the model draws its own noise, so the owner listens.

**Backup rate conversion.** [measured] 26 December 2026, shared Linux x86-64 host, AMD EPYC 9V74, two logical CPUs,
Rust 1.101.0 release, ONNX Runtime 1.32.0 CPU FP32, two threads. A standalone test took the first sentence in
rescue mode from each of the six lines in `app/sovits/tests/data/lines.txt` at normal speed. For each model output
it alternated the original and cached 22,050 to 24,000 Hz filters twice, reversing the order on half the takes.
After warm-up, 20 takes per line gave median / p95 conversion times of 10.93 / 23.08 ms before and 0.57 / 1.49 ms
after. The median paired saving was 10.31 ms. Two runs of the original differed by 0.33 ms in the median.
Including warm-up, all 9,722,626 samples matched bit for bit in both float and 16-bit PCM. Inference still took
95% of the original time to the first frame. Windows rescue timing and the owner's listening check remain open.

### B4. The app, the words and the tools

- **Say which device speaks, and why.** No API change: `backend` becomes "GPT-SoVITS v2 Pro (DirectML)" or "(CPU)", and
  the reason for a fallback is in `worker.status` (B2 passes it on). Never in `error`, which means "did not load". Today
  the Health tab would name the graphics card while the processor does the work.
- **A voice folder is a card.** `%USERPROFILE%\Koaxia voices\<name>\` holds one whole exported voice. The starter pack
  puts it there, so nothing is copied. A folder without `sovits-onnx.json` is no voice, or not a finished one. It appears
  as one more card on that PC only, under the folder's name; logs, `/health` and Kafka Doctor get an id instead. It cannot be removed from the app, and updates and uninstalls leave it alone. Data
  files only: no DLL is ever loaded from there. This is how the owner's trained voice comes in, and in phase 2 it is the
  only way SoVITS shows up at all.
- **The default changes in phase 3:** the kit's own SoVITS voice is the first card, and a saved Qwen, LuxTTS or
  hand-added engine moves to it.
- **Words:** "Kafka 37, Piper 4" instead of "Qwen 37"; no "VRAM" when the processor speaks; Kafka Doctor must stop
  calling a PC without Python broken. An NVIDIA card is no longer required, because the processor always works. Until
  somebody has tried an AMD or Intel card, the texts say so.
- **Previews** for the processor with a reason, resting, and an extra own voice.

### B5. The kit, the installer, updates and the name

- **The name first** (section 4), in the next Alpha: the four format functions, the places that print the raw number,
  the shared vectors, `docs/VERSIONING.md`, and a release workflow that refuses a number below the newest kit.
- **The runtime files, for gate B:** `onnxruntime.dll` and `DirectML.dll` beside the exe, in the full kit and in the
  small update, with their hashes and licence texts. Both of today's installers copy them.
- **The public voice in the kit:** fetched and exported by the kit's own build from pinned files, then checked by
  SHA-256. Put its folder on the list whose hashes are compared, or a private voice under the public name would pass.
- **The server starts without Python.** In a kit without the Python server, the app, the bridge and the installer do not
  read `ServerEngine` at all. The test is whether `server\kafka_server.py` is installed, never whether a `pythonw.exe`
  is there: during an update the old one still is, and a player may have `python` saved from an earlier check. The
  defaults live in three places held together by `server/tests/switch_vectors.txt`: the app, the bridge (rebuild its
  DLL) and `kafka_server.py`.
- **A kit without Python:** new required files (the exe, the runtime, the voice, the backup voice, the phoneme helper,
  the bridge, licences) and a check that no `python*.exe`, `.py` or `.whl` is inside. Keep the Visual C++ runtime: ONNX
  Runtime needs it, and today it comes in through the Python step.
- **What the updater in 0.13.6 wants, and cannot unlearn:** parts named `.zip.001` even when there is only one;
  `kit.json` or `SHA256SUMS.txt` on the release; in the kit `app\Koaxia TTS.exe`, `install\install.ps1`,
  `kit-version.txt`, `kit-manifest.txt` with the right sizes and `bridge\dist\kafka_sapi.dll`. It starts the new exe
  with `--install --kit <folder> --no-questions`, plus `--check` or `--fast-update`. Those keep their meaning.
- **Upgrading from Alpha 0.13.6 or 0.13.7.** Both default to PowerShell. On 26 December 2026 the old and current
  raw URLs served identical copies of `main/get-kafka.ps1`. Check both again at release. Players who selected
  `InstallerEngine=rust` can see the Beta offer but their installed updater accepts download links only under
  `True-Kafka-TTS`. It rejects links under `Koaxia-TTS` before fetching the files, so a redirect cannot fix it.
  Alpha 0.13.8 and the current Rust updater accept the new name. Once the Beta is published, anyone stuck on an
  older updater can run the current [README](../README.md) command in Windows PowerShell. If the player chose
  Stable, enter `$env:KAFKA_UPDATE_CHANNEL = 'alpha'` first in that window. The other option is to extract the
  full Beta kit and run `Install.cmd`. Keep the existing installation in place for either route.
- **Checking the routes.** Run `bash tools/tests/native_upgrade_routes.sh` on Linux with all three release tags.
  It tests each pinned core and the current commit against a local release listing, including both repository
  names, the channel choice and the production URL checks. The Windows lifecycle test uses a loopback override
  in the old updater to check the archive and install handoff. It cannot establish which GitHub links work.
- **The installer:** no Python step, no stop without an NVIDIA card, the disk space the new kit needs, and `Install.cmd`
  starts the exe. It ends by speaking a line. `python.rs` also holds helpers that other steps use, so move those out
  first.
- **Cleaning up an Alpha (D3):** only after the new voice has spoken, and only what is provably the kit's. An update
  that fails before that leaves everything as it was.
- **Uninstall** has to know the new files, or it leaves them behind as the player's own.
- **Small updates from the first Beta on:** the kit lists its parts by SHA-256, and the installer answers "full kit"
  (exit 5) when one is missing or different.

### B6. Proof and release

- A Windows job on a machine **with no Python**: a clean install, a spoken line, an update from a 0.13.6 stand-in by
  both updaters, an uninstall.
- A security review of the whole: the new processes, the voices folder, the phoneme helper (C code reading strangers'
  chat), what is loaded from where. In the shipped exe ONNX Runtime comes from the install folder by its full path only;
  the environment variable that can name another one is for development.
- Licence texts for everything that ships, the helper's source beside the kit, and `DirectML.dll` with Microsoft's two
  files.
- The owner's checklist, on a trial kit before anything is published, and release notes that say what is gone, what the
  update card will call it, and how to go back.

## 7. What to measure, and when it passes

The same six lines and the owner's listening line, 20 takes each after a warm-up, on the owner's PC, in four states:
idle, game with a frame limit, game without one, and the first line after loading. Time for a second of speech is "lower
is better"; the app's "2.4x" is the other way round (2.4x is 0.42).

| | Passes | Fails |
| :-- | :-- | :-- |
| Idle | first sound within 1.0 s for ordinary sentences; at most 0.25 s for a second of speech; at most 2 GB of graphics memory | |
| Game without a frame limit | first sound within 2.5 s for 95 of 100 lines; the listening line under 4.0 s; at most 0.7 s for a second of speech | |
| Any | | a warm line that starts after 4.8 s; more than 1.0 s for a second of speech; slower than the processor on the same PC; over 3 GB; values that are not numbers; a lost card that ends the server |

These limits are proposals. For comparison, Qwen falls to about 0.6x real time with an uncapped game
(`docs/RUST_PLAN.md`), which is where the backup voice comes in today. If neither DirectML nor CUDA passes, the owner
decides at gate A whether the small model on the processor becomes the main voice. The first sound of a long sentence is
then the thing to work on.

## 8. Risks

- **The public voice may not sound like the one the owner loves.** Theirs is trained; the public one copies a clip. Gate
  A is there to hear that early.
- **DirectML is in maintenance.** Its last own ONNX Runtime package is 1.24.4 (March 2026), and CI has only used 1.32.
  Test the version that ships. Microsoft's Windows ML package has a newer one, to try later.
- **The voice and the game share one card,** and DirectML may compete harder with the game than CUDA does.
- **Nobody has tried an AMD or Intel card.** The test line at the start is the protection, and Kafka Doctor has to name
  the device and the reason.
- **Removing the Python server removes today's safety net** for a Rust server that cannot start. D6 is there so that
  players have used the Rust one first.
- **Guards know a voice by its file name.** A private voice under another name is the owner's to look after.

## 9. What it opens up

With the public model, a new voice is a 22 KB file made from a few clips, not another model. That is a cheap base for
the owner's idea of about ten ready voices, each with its own hero. It is not part of Beta 0.1.0.

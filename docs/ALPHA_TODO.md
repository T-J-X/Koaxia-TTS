# Koaxia TTS: what is left (Alpha)

As of 2026-12-23, with everything for Alpha 0.13.5 in the phase branch. The owner's dated decisions in
`PHASE2_DECISIONS.md` win over this file.

## Start here

- **Where things are.** `main` is the last release. Work for the next one goes into the phase branch by PR. The
  one-line installer reads `get-kafka.ps1`, its download screen and its art straight from `main`, so a push there
  reaches players at once. Everything else reaches them with a kit.
- **Rules, layout and commands** are in `AGENTS.md`, reviews in `SKILLS.md`, versions and releasing in
  `VERSIONING.md`.
- **On an installed PC**, the tests that need PyTorch use the installed Python. Program Files is read-only, so put
  pytest on `PYTHONPATH`:
  `uv pip install pytest --target <scratch dir> --python "<install dir>\venv\Scripts\python.exe"`, then, with
  `PYTHONPATH=<scratch dir>` and `NUMBA_CACHE_DIR=%LOCALAPPDATA%\KafkaTTS\numba_cache`, run
  `python -m pytest server\tests install\tests -q`.
- **Windows-only checks** (CI runs them all):
  - `install\tests\ui_checks.ps1`: the PowerShell screens, rendered.
  - `install\tests\installer_checks.ps1` and `tools\tests\get_kafka_test.ps1`: the installer and the one-liner.
  - `install\tests\reinstall_checks.ps1 -Exe "<path>\Koaxia TTS.exe"`: a clean reinstall (administrator).
  - `install\tests\migration_checks.ps1 -Exe "<path>\Koaxia TTS.exe"`: the move from `Program Files\KafkaTTS`
    (administrator). Both take `-Engine ps` or `-Engine rust`.
  - `bridge\tests\sapi_smoke.ps1 -Dll <kafka_sapi.dll>`: Windows speaking through the voice (administrator).

## 1. Alpha 0.13.5: what is in it

- **A new bridge** (#94): the first new `kafka_sapi.dll` since the 0.12 kits. CI now checks that the file in the kit
  was built from the source beside it.
- **An installer that keeps what is the player's** (#97): voice engines added by hand in `server\engines` (kits 0.13.0
  to 0.13.4 deleted them) and the Voicepack's own Kafka (kits 0.12.3 to 0.13.4 could lose her). It no longer waits for
  ever when WoW is open.
- **The finished look** (#95): the stage, the tabs, the update card, the Setup Guide and the app's icon. No light passes
  over anything any more.
- **Edit lexicon can save** (#98): Notepad starts as administrator, after Windows asks.
- **The documents** (#96).

The three settings below stay at their defaults in it. The owner said on 23 December to publish it as soon as it is
ready, for this release only. Ready means that every check is green on the exact commit released.

## 2. Next: the full Rust build

Three settings under `SOFTWARE\KafkaTTS` choose what runs. An audit of 0.13.4 found none of the three ready to change.
Each one needs its findings fixed, green Windows CI with all three on, the owner's live check and the owner's OK.

| Setting | Default | The Rust value | What is in the way |
| :-- | :-- | :-- | :-- |
| `ServerEngine` | `python` | `rust` | Never tried on a real PC with WoW. The audit's findings are fixed in #99, after 0.13.5 |
| `Transport` | `http` | `pipe` | The same. It needs a kit after 0.13.5: the bridge up to 0.13.4 has no pipe, and with 0.13.5 a Rust server that cannot run leaves only the backup voice |
| `InstallerEngine` | `ps` | `rust` | Bugs found in 0.13.4's installer, and it works in a console: `REDESIGN.md` section 12 has its window |

`get-kafka.ps1` on `main` changes its default only after a kit with the fixed installer is out.

**SoVITS follows** (R6, PR #83): GPT-SoVITS v2 Pro inside the app, with no Python and no second server. It finishes
measuring quality, first audio, speed, memory and size against the Python original, at a lower priority. It joins the
app only after those numbers and the owner's go. Until then `SOVITS_V2PRO.md` is how to add it by hand.

## 3. The rest of the look

- The window for the installer in the exe (`REDESIGN.md` section 12). It is designed, not built.
- What waits for the owner in `REDESIGN.md` section 15: how mature art reaches players, a streamer mode, whether the
  stage should stand still at rest (it moves gently, as decided on 14 December), and whether players see the engine
  switch.
- The Setup Guide has no `<main>` landmark for screen readers.

## 4. Smaller things

- About 60 sentences in the server, the helper scripts and the app are wrong or hard to follow: one PR after 0.13.5.
- Uninstall removes voice engines added by hand, with the rest of the install folder.
- The Rust server: the hardware reading is not cached.
- Pipe mode: Kafka Doctor cannot wake a resting model through it and calls that a fault (fixed in #101). With two
  accounts signed in, one on `pipe` and one on `http`, the second gets the backup voice. A server that runs without the
  port, because another account has it, is not seen by Kafka Doctor and Test Kafka Voice. A Python server started as
  administrator is not used over the port.
- A watchdog for a WebView2 that starts but never draws.
- LuxTTS on ONNX (`R4_LUXTTS_ONNX.md`) is built and tested, but nothing in the app uses it yet.
- Ideas with a plan and no date: a faster reload from RAM (`RUST_PLAN.md` section 6), and suggesting LuxTTS when the
  graphics card cannot keep up with Qwen3-TTS (section 4).

## 5. Waiting for the owner

- Release signing: a certificate costs money. The alternative is a key built into the app.
- A trademark search for "Koaxia" (UK, EU and US).
- A licence for this repo. Without one, nobody else may copy or change the code.
- The mature art pack: yes or no, and how it reaches players. It never goes into the repo or the public kit.
- The Rust CLI Skills plugin and rust-analyzer, switched on for the account.
- A log zip from the tester whose RTX 5060 Ti took about 4 seconds a line (`RUST_PLAN.md` section 4 says how to read
  it).

Sections 1 to 9 of this file used to be the work list of the 0.12 redesign. What is still open from it is above; the
rest is in this file's history before 2026-12-22.

## 10. Checks for a release

### Automated: green on the phase branch first

- `app`: the Rust tests and lints on Linux and Windows, every screen without an error, the exe starting, speaking and
  quitting cleanly, a clean reinstall and the move from the old folder with both installers, and the server tests
  against both servers.
- `bridge and server`: the bridge, Windows speaking through it, the Python server, the installer's checks.
- `ui screens`: the PowerShell screens. `kit tools`: the kit builder, the joiner, the one-liner.
- `hygiene`, on every PR: who made each commit, no trailers, no personal paths.

### The owner's live checks

Only the owner can run these: they need a Windows PC with an RTX card and WoW. They run on the published Alpha, and
what they find goes into the next one.

**On Alpha 0.13.5, with the normal settings**

- [ ] 1. First of all: WoW speaks a chat line with Spoken Players Kafka (`/sp` shows the voice). The bridge is new.
- [ ] 2. The update downloaded no voice model again. The models, the edits to `lexicon.txt`, the saved name and a voice
  engine added by hand in `server\engines` are still there.
- [ ] 3. Task Manager, the Start menu (Koaxia TTS > Koaxia TTS), the window and the tray all say Koaxia TTS, and the
  icon is the K everywhere: desktop, Start menu, taskbar, tray.
- [ ] 4. The old names are gone: no "Kafka voice" folder in the Start menu, no `True Kafka TTS.exe`, and no
  `C:\Program Files\KafkaTTS`, unless the install said that something of yours is still in it. There is one tray icon,
  and Task Scheduler has two KafkaTTS tasks ("KafkaTTS Server" with no trigger, "KafkaTTS Tray" at logon).
- [ ] 5. Sign out and in: one tray icon, the window stays hidden, the TTS server starts. The icon has an amber dot while
  her real voice loads and no dot when it is ready.
- [ ] 6. Quit from the tray: no `Koaxia TTS.exe` and no Python left in Task Manager. A WoW line uses the backup voice.
  Opening the app brings Kafka back.
- [ ] 7. The Health tab says "All 6 checks passed".
- [ ] 8. WoW tab, **Edit lexicon**: Windows asks in front of the app, Notepad opens, and a saved line counts from the
  next chat line. Click No once: the app says why the file did not open.
- [ ] 9. Start the update while a line is being spoken: the line stops, and the app does not hold up the install.
- [ ] 10. Right-click the tray icon: the menu highlights what the mouse is on, in dark and in light Windows mode.
- [ ] 11. The window's rounded edge and the glow along it look clean on the desktop, and clicks just outside the window
  do nothing in the app.
- [ ] 12. Voice tab: the bars in the Stop button follow her voice. Stop, Esc, X and Alt+F4 each stop the line.
- [ ] 13. Kafka moves smoothly while she speaks and gently at rest. Minimised or in the tray, Task Manager shows next to
  no GPU or CPU use. Note the GPU use with the window open and Kafka at rest: it has not been measured on a real
  graphics card yet.
- [ ] 14. After five minutes in the tray the window opens within about a second. After five minutes minimised it comes
  back from the taskbar.
- [ ] 15. With LuxTTS, a line with commas starts sooner and never stops in the middle of a sentence.

**Once, when it suits**

- [ ] 16. Uninstall removes the app, its Start menu folder and both tasks. The Voicepack's own Kafka is back, unless an
  earlier kit had lost it (the end of the install says so).
- [ ] 17. (Optional) On a PC without WebView2, the installer offers it and the app opens afterwards.

**Not yet.** These wait for their fixes and for the owner's OK:

- `InstallerEngine` `rust`: the installer's fixes ship first.
- `ServerEngine` `rust`, alone and with `Transport` `pipe`: WoW lines with Qwen3-TTS and LuxTTS, Piper while a model
  loads, Free VRAM, the idle unload, a model switch, Quit, Restart and a reboot. With the pipe, `server.log` says
  "TCP answers only GET /health", and `bridge.log` says that the runs go over it.

A setting is switched on in a terminal with `reg add HKCU\SOFTWARE\KafkaTTS /v ServerEngine /d rust /f`, and back with
`reg delete HKCU\SOFTWARE\KafkaTTS /v ServerEngine /f`. After either, quit Koaxia TTS from its tray menu and open it
again.

**Passed on 0.13.1 (15 December):** the update check and the channel button; Free VRAM and switching between the three
voices; the CPU and GPU numbers against Task Manager; the tray's Check for updates after a logon; browser shortcuts
off; the WoW tab's addon check and Copy /sp; the six Health checks and their tools; LuxTTS with its short clip.

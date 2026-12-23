# Koaxia TTS: what is left (Alpha)

As of 2026-12-23, with everything for Alpha 0.13.6 in the phase branch. The owner's dated decisions in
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

## 1. Alpha 0.13.6: what is in it

- **An install, update or uninstall keeps what is not the kit's** (#106): the player's own clips, voices, models, engines
  and word list, and another program's files in a shared folder. "Start with Windows" and the player's own desktop
  shortcut stay as they were.
- **The one-line installer** (#107) waits for WoW without a key, never offers an older kit, and on the Stable channel says
  how to get the newest Alpha until there is a stable version.
- **The penthouse** takes turns with the microphone on the Voice tab, and the footer goes by the player's clock (#109).
- **The Rust server and the pipe never leave a player without a voice** (#99): when the Rust server cannot run, the
  Python one steps in. It leaves a Piper that keeps crashing alone for longer and longer (#105), and looks at the graphics
  card once for many questions (#108). Both stay switched off by default.
- **Only administrators decide what the installer runs as administrator** (#101). For players: the one-line installer
  works from PowerShell 7 too, the voice test at the end of an install runs as the player, and the installer's log is
  `C:\ProgramData\KafkaTTS\install-live.log`.
- **The installer in the exe** (#102, #104) updates every kind of install and says why it stops. CI installs, updates and
  uninstalls with all three Rust settings on. It stays switched off.
- **What the tools and the app say is true** (#111): Kafka Doctor, the voice test, Simulate WoW, the server's errors and
  the app's advice. A box says so when the app's window does not come up (#108).

The three settings below stay at their defaults in it. The owner said on 23 December to publish it as soon as it is
ready, for this release only. Ready means that every check is green on the exact commit released.

## 2. Next: the full Rust build

Three settings under `SOFTWARE\KafkaTTS` choose what runs. An audit of 0.13.4 found none of the three ready to change.
Each one needs its findings fixed, green Windows CI with all three on, the owner's live check and the owner's OK.

| Setting | Default | The Rust value | What is in the way |
| :-- | :-- | :-- | :-- |
| `ServerEngine` | `python` | `rust` | Never tried on a real PC with WoW: the owner's check in section 10. The audit's findings are fixed in 0.13.6 |
| `Transport` | `http` | `pipe` | The same. Only from 0.13.6 on: the bridge up to 0.13.4 has no pipe, and with 0.13.5 a Rust server that cannot run leaves only the backup voice |
| `InstallerEngine` | `ps` | `rust` | From the kit after 0.13.6 on it keeps what is not the kit's, as `ps` does. Never tried on a real PC, and it works in a console: `REDESIGN.md` section 12 has its window |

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

- Two update windows left open while WoW runs both go on when it closes. The second install is refused while the first
  works, but Windows asks twice.
- Pipe mode: with two accounts signed in, one on `pipe` and one on `http`, the second gets the backup voice. A server
  that runs without the port, because another account has it, is not seen by Kafka Doctor and Test Kafka Voice. A Python
  server started as administrator is not used over the port.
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

**On Alpha 0.13.6, with the normal settings**

- [ ] 1. First of all: WoW speaks a chat line with Spoken Players Kafka (`/sp` shows the voice). The bridge is new again.
  (On 0.13.5 this passed on 23 December.)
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

**New in Alpha 0.13.6**

- [ ] The end of the install says that Kafka spoke the test line: the test now runs as the player.
- [ ] A resting voice (ten quiet minutes, or Free VRAM now) is normal everywhere: Test Kafka Voice says that Piper says
  the line, and Simulate WoW does not call it a failure.
- [ ] Start an update while WoW is open: its window asks to close the game, and goes on by itself once it is closed.
- [ ] The Voice tab shows the penthouse, and half an hour later the microphone. The footer says "WoW: voice loaded" while
  WoW is open, and gives the time of the last line by your own clock.

**The Rust server and the pipe, about ten minutes** (#99; every line is for a normal PowerShell, not as administrator)

- [ ] 1. Right-click the tray icon and choose **Quit Koaxia TTS**.
- [ ] 2. Paste:

  ```powershell
  reg add HKCU\SOFTWARE\KafkaTTS /v ServerEngine /d rust /f
  reg add HKCU\SOFTWARE\KafkaTTS /v Transport /d pipe /f
  ```

- [ ] 3. Open Koaxia TTS from the Start menu and wait until its icon by the clock has no dot.
- [ ] 4. Paste this. It shows a line from just now that ends with "TCP answers only GET /health":

  ```powershell
  Select-String "$env:LOCALAPPDATA\KafkaTTS\server.log" -Pattern 'serving .*pipe' | Select-Object -Last 1
  ```

- [ ] 5. Start WoW and let her read some lines. Also switch the voice model once, and use Free VRAM once.
- [ ] 6. Paste this. It shows Wow.exe, "runs go over it" and the lines she said:

  ```powershell
  Select-String "$env:LOCALAPPDATA\KafkaTTS\bridge.log" -Pattern 'loaded into|pipe|said' | Select-Object -Last 5
  ```

- [ ] 7. To go back, paste this, then quit Koaxia TTS from its icon and open it again:

  ```powershell
  reg add HKCU\SOFTWARE\KafkaTTS /v ServerEngine /d python /f
  reg add HKCU\SOFTWARE\KafkaTTS /v Transport /d http /f
  ```

**Once, when it suits**

- [ ] 16. Uninstall removes the app, its Start menu folder and both tasks. The Voicepack's own Kafka is back, unless an
  earlier kit had lost it (the end of the install says so). What is yours in the install folder stays, and is named.
- [ ] 17. (Optional) On a PC without WebView2, the installer offers it and the app opens afterwards.

**Not yet:** `InstallerEngine` `rust`. It waits for the kit after 0.13.6, which has #106's rules in the installer in the
exe, and for the owner's OK.

**Passed on 0.13.1 (15 December):** the update check and the channel button; Free VRAM and switching between the three
voices; the CPU and GPU numbers against Task Manager; the tray's Check for updates after a logon; browser shortcuts
off; the WoW tab's addon check and Copy /sp; the six Health checks and their tools; LuxTTS with its short clip.

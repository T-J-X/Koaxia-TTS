# Koaxia TTS: what is left (Alpha)

Alpha 0.13.8 shipped from `main` at 0e51302 on 24 December 2026. The owner's dated decisions in
`PHASE2_DECISIONS.md` win over this file.

## Start here

- **Where things are.** Open a PR against `main`. The owner signs the squash on their PC (see `TASKS.md`). The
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

## Alpha 0.14.0 candidate

Keep 0.13.8 available until the owner approves an upgrade. The next Alpha retains the Python
engines, the existing switch defaults and the normal SoVITS decoder. The Models controls can
change speed and sentence pause without a restart. Padded decoding and earlier playback remain
trials. The worker keeps a verified connection while it is healthy. The shared memory comparison
still runs only in tests.

For a new candidate, run section 10 on the exact commit and check these details.

- In WoW, try a new short line, a long line, a skipped line and another short line without
  changing focus. Check the selected voice and device, cache hits, the first sound and any gap.
- Use the same text, voice, seed and precision for each decoder comparison in
  [SOVITS_COMPARE.md](SOVITS_COMPARE.md). Keep the takes private. Listen for missed endings,
  syllable changes and seams. Check speed, pause and the recipe reset on the next line.
- Repeat a real Alpha upgrade and a clean reinstall, including a stopped signing step and
  foreground handoff. Check the released interpreter and wheel pins against current advisories
  and record the disposition of each match before approving the kit.

A green Windows app run proves the tested installer routes and worker protocol on that runner.
Measure game playback, first sound and peak graphics memory separately. Gate B still needs
the owner to hear the chosen voice in the game.

## 1. Alpha 0.13.8: what is in it

It is the Rust build for the owner's PC. For everybody else the three settings below stay at their defaults, and what is
new for Beta 0.1.0 lies unused.

- **With the Rust server, SoVITS speaks in the app** (#83, #125, #127, #129, #130, #140, #144, #146): GPT-SoVITS v2 Pro in
  the exe itself, on the graphics card, else on the processor. ONNX Runtime and DirectML for it lie beside the app, with
  their licences (#150), so an update is about 35 MB, not 20. Another program's file by such a name stays.
- **A voice of the player's own is a card in the Models tab** (#147), when there is one in "Koaxia voices" in their user
  folder. The starter pack (#131) puts it there. The app says where it runs, and why when that is not the graphics card.
  When a game had filled the card, the next load after a rest tries it again. Kafka Doctor hears a measured speed.
- **The installer in the exe has its own window** (#116), and tells what is the kit's, another program's or the player's
  as the PowerShell one does (#139).
- **Stop, an update and an uninstall know the new programs** (#149), with either installer.
- **Voice models and voices stay out of this repository and its kits** (#124). A pull request that adds one fails, and
  the kit tools refuse it. Someone's own trained voice is private.
- **The PowerShell installer: what the review of #122 found** (#141), all rare:
  - An uninstall also keeps the player's own weights in the kit's model folder under a name like
    `model.safetensors.bak`.
  - In a folder shared with another program, that program's `venv` stays or is set aside.
  - An uninstall while something still runs the kit's Python takes all the rest and names what was in use. A Python
    environment without `pythonw.exe` is made again by a full install.
  - An uninstall whose drive is not there finishes, and names the folder. With the install's drive unplugged, the
    one-line installer asks before it gets the full kit.
  - A small update asks for 1 GB of free space, not 7, and half copies count as free. A move to another drive asks for
    what it copies there, the player's own voice models too, before anything changes.
  - After a Download update that stopped, the player is told which button to click, or gets the line to paste.
- **The update bar** says how far a download is from its first moment on (#142).
- **A Beta reads as one** (#151): this app will offer `kit-v0.100.0` as "Beta 0.1.0" (`VERSIONING.md`).

For the kit after it:

- **An update from the app shows no console window, and ends with one window in front: the app's** (#174), with either
  installer. A download that stops says why in the app's banner. `get-kafka.ps1` did not change (`R3_INSTALLER.md`).

The owner left the decision to publish it to the Manager on 24 December ("all I want is rust build"). It needs every check
green on the exact commit released. What Alpha 0.13.7 brought is in this file's history (e6047cc) and in the pull requests
#115 and #117 to #123.

## 2. Next: the full Rust build

Settings under `SOFTWARE\KafkaTTS` are read from HKCU first, then HKLM. Alpha 0.13.8 changed the
first two defaults (9fe0069). Saved choices still apply. See `server/tests/switch_vectors.txt`.

| Setting | Default | Other choice | What to check |
| :-- | :-- | :-- | :-- |
| `ServerEngine` | `rust` | `python` | Try the Rust server with WoW and follow up on player reports (B2.12) |
| `Transport` | `pipe` | `http` | The pipe needs the Rust server. Python always uses HTTP |
| `InstallerEngine` | `ps` | `rust` | Test the installer window and both update paths before the owner approves any change to this default |

**SoVITS is Beta 0.1.0** (owner, 23 December): GPT-SoVITS v2 Pro inside the app, with no Python and no second server.
`BETA_PLAN.md` and `BETA_TASKS.md` say what is built, in which order, and what the owner is asked. The Python server still
takes it by hand (`SOVITS_V2PRO.md`).

## 3. The rest of the look

- What waits for the owner in `REDESIGN.md` section 15: how mature art reaches players, a streamer mode, and whether
  players see the engine switch.

## 4. Smaller things

- Two update windows left open while WoW runs both go on when it closes. The second install is refused while the first
  works, but Windows asks twice.
- Pipe mode: with two accounts signed in, one on `pipe` and one on `http`, the second gets the backup voice. A server
  that runs without the port, because another account has it, is not seen by Kafka Doctor and Test Kafka Voice. A Python
  server started as administrator is not used over the port.
- The PowerShell installer does not know the mark `.kafka-made` of the one in the exe. An environment that this one has
  begun beside another program's things is set aside then, not taken away. One word in `Test-KitsVenv`.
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

### Automated: green on the exact release commit

- `app`: the Rust tests and lints on Linux and Windows, every screen without an error, the exe starting, speaking and
  quitting cleanly, a clean reinstall and the move from the old folder with both installers, and the server tests
  against both servers.
- `bridge and server`: the bridge, Windows speaking through it, the Python server, the installer's checks.
- `ui screens`: the PowerShell screens. `kit tools`: the kit builder, the joiner, the one-liner.
- `sovits`: the voice in the exe held to PyTorch; the small update over the published kit by the pasted line with all three
  switches on, the voice worker and a voice of the player's own from that install; a PC without Microsoft's C++ runtime.
  Run `sovits` and `lux` manually on that commit. Check the bridge on the PR before the signed squash.
- `hygiene`, on every PR: who made each commit, no trailers, no personal paths.

### The owner's live checks

Only the owner can run these: they need a Windows PC with an RTX card and WoW. They run on the published Alpha, and
what they find goes into the next one.

**The kit after Alpha 0.13.8: no console window, and one window in front (#174).** Only a real desktop shows this. Each
needs an update to be on offer: with the newest version installed, do them when the next kit is out, or switch the channel
button to the other channel if that offers one. First with the normal settings, then again after the line of "The Rust
build" below has switched `InstallerEngine` to `rust`.

- [ ] A. Open Koaxia TTS and click **Download update**. No black or blue PowerShell window opens at any time. With the
  normal settings you see the small download window, then Windows asks, then the installer's window. With the Rust
  installer Windows asks at once, the app's banner shows the download, then the installer's window opens.
- [ ] B. Note where the Windows question ("Do you want to allow this app to make changes?") comes up: in front, or
  flashing orange in the taskbar. With the normal settings it now comes from a program without a window, so say which.
- [ ] C. Leave it alone until it is done. The installer's window closes by itself and Koaxia TTS is in front, alone: no
  second window behind it or over it, and nothing left in the taskbar but the app. You can type in the app at once
  (click nothing first: press Tab, and a button in the app gets the outline).
- [ ] C2. With two monitors: put Koaxia TTS on the second one before you start. Say where the installer's window opened,
  and where the app came back.
- [ ] D. Once more with something to read: if the end shows a note (amber), or the install stops, the installer's window
  stays in front alone and no window of the app is open behind it. Click **Close**, or **Open Koaxia TTS**: the app opens
  in front and the installer's window is gone.
- [ ] E. Once more with WoW: start the update with WoW closed. As soon as the installer's window shows its steps, start
  WoW and stay in it for two minutes. Nothing opens over the game and it keeps the keyboard: Koaxia TTS is by the clock.
  (With the normal settings the installer's window is still there behind the game: close it, and the app opens.)
- [ ] F. The pasted line (the install line from the Guide, in PowerShell, `y` when it asks to install again), with the
  app open: its own PowerShell window stays, as you opened it. At the end the installer's window goes and the app is in
  front; the PowerShell window is behind it.
- [ ] G. A stop in the download: pull the network cable (or switch Wi-Fi off) right after **Download update**. The app's
  banner says why it stopped, with **Try again**. No console window was shown. With the app in the tray, a balloon by the
  clock says "Update stopped".
- [ ] H. Stopping it yourself (normal settings): click **Download update**, and while the small download window shows the
  download, close that window. Within a few seconds the app's banner says "The download window was closed. What it has
  is kept for the next try." and Task Manager shows no `powershell.exe` or `curl.exe` left from it. **Try again** carries
  on where it stopped. Once more, and this time choose **Quit** from the K by the clock during the download: nothing of
  it is left running, and Windows asks nothing later.
- [ ] I. Closing the installer instead of installing (normal settings): let the download finish, click Yes when Windows
  asks, and close the installer's window on its first screen. The app's banner says "Update not installed" with
  "Installation was cancelled before starting." and offers it again.

**On Alpha 0.13.8, with the normal settings or the Rust ones**

- [ ] 1. First of all: WoW speaks a chat line with Spoken Players Kafka (`/sp` shows the voice). The bridge came with
  0.13.6, and nobody has reported yet that it speaks in WoW. (The one before it passed on 23 December.)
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
- [ ] 9. Start an update while a line is being spoken: the line stops, and the app does not hold up the install. (With
  the newest version installed the app offers none. Then paste the install line from the Guide into PowerShell, and type
  `y` when it asks to install again. The same goes for the update with WoW open, below.)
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

**New in Alpha 0.13.7**

- [ ] The Voice tab's penthouse: Kafka has two arms.
- [ ] Kafka Doctor's report (`KafkaDoctor.txt`) says where to send it, and Simulate WoW says which voice spoke.
- [ ] Only with a voice model of your own in the kit's model folder (`models\Qwen--Qwen3-TTS-12Hz-1.7B-Base`): after the
  update it is still there, or the end of the install says that it was set aside, and where.

**From Alpha 0.13.6, where it has not been tried yet**

- [ ] At the end of an install, **Show log** has "Test: KAFKA spoke the test line" near its end: the test now runs as the
  player.
- [ ] A resting voice (ten quiet minutes, or Free VRAM now) is normal everywhere: Test Kafka Voice says that Piper says
  the line, and Simulate WoW does not call it a failure.
- [ ] Start an update while WoW is open: its window asks to close the game, and goes on by itself once it is closed.
- [ ] The Voice tab shows the penthouse, and half an hour later the microphone. The footer says "WoW: voice loaded" while
  WoW is open, and gives the time of the last line by your own clock.

**The Rust build, on Alpha 0.13.8: about fifteen minutes.** Do this first. The starter pack (`R6_SOVITS_ONNX.md`) has made
your own voice before that, or comes later: then leave out step 5.

- [ ] 1. Close WoW. Check the three settings above in both registry locations. If you previously selected
  Python or HTTP, record those overrides and temporarily select Rust and the pipe for this check. With defaults,
  only the installer needs changing. Record the previous HKCU installer value, including whether it was absent.
  In Windows PowerShell 5.1, run each line separately and stop on an error.

  ```powershell
  reg add HKCU\SOFTWARE\KafkaTTS /v InstallerEngine /t REG_SZ /d rust /f
  irm https://raw.githubusercontent.com/T-J-X/Koaxia-TTS/main/get-kafka.ps1 | iex
  ```

- [ ] 2. The installer opens in its own new window. Click **Update**, and **Yes** when Windows asks about Koaxia TTS. It
  says that the publisher is unknown: that is right, the app is not signed. At the end the installer's window goes and the app is in front. (If the app was
  not open when you began, the window stays: click **Open Koaxia TTS**.)
- [ ] 3. The app's icon by the clock has no dot after a minute or two: her voice is ready.
- [ ] 4. Start WoW and let her read some lines.
- [ ] 5. Models tab: your own voice is a card. Click **Use model**, wait until it says Active, and let WoW read some lines
  again. The Health tab says whether she runs on the graphics card.
- [ ] 6. If something is wrong, save the **Kafka Doctor** report from Health. After the check, restore only
  the settings you changed and quit from the tray and reopen the app. If `InstallerEngine` was
  absent under HKCU before the check, remove just that temporary override to inherit the machine setting
  or default again.

  ```powershell
  reg delete HKCU\SOFTWARE\KafkaTTS /v InstallerEngine /f
  ```

**Once, when it suits**

- [ ] 16. Uninstall removes the app, its Start menu folder and both tasks. The Voicepack's own Kafka is back, unless an
  earlier kit had lost it (the end of the install says so). What is yours in the install folder stays, and is named.
- [ ] 17. (Optional) On a PC without WebView2, the installer downloads it by itself, and the app opens afterwards.

**Passed on 0.13.1 (15 December):** the update check and the channel button; Free VRAM and switching between the three
voices; the CPU and GPU numbers against Task Manager; the tray's Check for updates after a logon; browser shortcuts
off; the WoW tab's addon check and Copy /sp; the six Health checks and their tools; LuxTTS with its short clip.

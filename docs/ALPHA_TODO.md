# Koaxia TTS: what is left (Alpha)

As of 2026-12-25, with Alpha 0.13.8 published. The owner's dated decisions in `PHASE2_DECISIONS.md` win over this file.

## Start here

- **Where things are.** Alpha 0.13.8 was published from `main` 0e51302. Work for the next one goes into `main` by pull
  request, each from a branch of its own; there is no phase branch any more. The one-line installer reads
  `get-kafka.ps1`, its download screen and its art straight from `main`, so a change to them reaches players at once.
  Everything else reaches them with a kit.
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

## 1. Alpha 0.13.8: what is in it

It is the Rust build. With nothing saved, a player gets the Rust server and the pipe (#162); whoever saved `python` or
`http` keeps it. The installer is still the PowerShell one (section 2). The voice in the exe, new for Beta 0.1.0, speaks
only for a player who has a voice of their own.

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

The owner left the decision to publish it to the Manager on 24 December ("all I want is rust build"). It needs every check
green on the exact commit released. Alpha 0.13.8 was published that day, from `main` 0e51302. What Alpha 0.13.7 brought
is in this file's history (e6047cc) and in the pull requests #115 and #117 to #123.

## 2. Next: the full Rust build

Three settings under `SOFTWARE\KafkaTTS` choose what runs. Since Alpha 0.13.8 the server and the pipe are the Rust ones
for everyone who did not choose (task B2.12: #162, commit 9fe0069). Only the installer is still the PowerShell one.

| Setting | With nothing saved | The other value | What is left |
| :-- | :-- | :-- | :-- |
| `ServerEngine` | `rust`, since 0.13.8 | `python`: whoever saved it keeps it | The owner's check with WoW (section 10, on 0.13.8), and what players report |
| `Transport` | `pipe`, since 0.13.8 | `http`: whoever saved it keeps it. With `python` it is always `http` | The same |
| `InstallerEngine` | `ps` | `rust` | #174 (an update without a console window, one window in front at the end), then the owner's check of `rust` on a real PC and the owner's OK. It keeps what is not the kit's since 0.13.7, and has a window of its own since 0.13.8 (`R3_INSTALLER.md`) |

**Alpha 0.14.0 is the one in which all three are Rust for everyone**: a changed default is a new MINOR
(`VERSIONING.md`). It needs green Windows CI with all three on. `get-kafka.ps1` on `main` starts the installer of every
player's one-line install, so its own default changes only when a kit with the fixed installer is out.

**SoVITS is Beta 0.1.0** (owner, 23 December): GPT-SoVITS v2 Pro inside the app, with no Python and no second server.
`BETA_PLAN.md` and `BETA_TASKS.md` say what is built, in which order, and what the owner is asked. The Python server still
takes it by hand (`SOVITS_V2PRO.md`).

## 3. The rest of the look

- What waits for the owner in `REDESIGN.md` section 15: how mature art reaches players, a streamer mode, and whether
  players see the engine switch.

## 4. Smaller things

- Two update windows left open while WoW runs both go on when it closes. The second install is refused while the first
  works, but Windows asks twice.
- The pipe, which is the default since 0.13.8: with two accounts signed in, one on `pipe` and one that saved `http`, the
  second gets the backup voice. A server that runs without the port, because another account has it, is not seen by
  Kafka Doctor and Test Kafka Voice. A Python server started as administrator is not used over the port.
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

### Automated: green on the exact commit first

Of the workflows here a push to `main` starts only `app` (on Linux, not on Windows), `ui screens` and `kit tools`, each
for its own paths. So run `app`, `bridge and server` and `sovits` by hand on the commit that is to be released.

- `app`: the Rust tests and lints on Linux and Windows, every screen without an error, the exe starting, speaking and
  quitting cleanly, a clean reinstall and the move from the old folder with both installers, and the server tests
  against both servers.
- `bridge and server`: the bridge, Windows speaking through it, the Python server, the installer's checks.
- `ui screens`: the PowerShell screens. `kit tools`: the kit builder, the joiner, the one-liner.
- `sovits`: the voice in the exe held to PyTorch; the small update over the published kit by the pasted line with all three
  switches on, the voice worker and a voice of the player's own from that install; a PC without Microsoft's C++ runtime.
  It starts by hand only.
- `hygiene`, on every PR: who made each commit, no trailers, no personal paths.

### The owner's live checks

Only the owner can run these: they need a Windows PC with an RTX card and WoW. They run on the published Alpha, and
what they find goes into the next one.

**On Alpha 0.13.8, with the normal settings or the Rust ones**

The normal settings are the Rust server and the pipe, with the PowerShell installer (section 2).

- [ ] 1. First of all: WoW speaks a chat line with Spoken Players Kafka (`/sp` shows the voice). The bridge is new in
  0.13.8 and goes to the Rust server over the pipe, and nobody has reported yet that it speaks in WoW. (The one of
  0.13.5 passed on 23 December.)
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

- [ ] 1. Close WoW. Click Start, type PowerShell, press Enter, and paste this. The Rust server and the pipe are on
  already; it switches the Rust installer on and gets the update. (If you once went back with the line of step 6, undo
  that first: step 6 says how.)

  ```powershell
  reg add HKCU\SOFTWARE\KafkaTTS /v InstallerEngine /d rust /f; irm https://raw.githubusercontent.com/T-J-X/Koaxia-TTS/main/get-kafka.ps1 | iex
  ```

- [ ] 2. The installer opens in its own new window. Click **Update**, and **Yes** when Windows asks about Koaxia TTS. It
  says that the publisher is unknown: that is right, the app is not signed. At the end the app opens.
- [ ] 3. The app's icon by the clock has no dot after a minute or two: her voice is ready.
- [ ] 4. Start WoW and let her read some lines.
- [ ] 5. Models tab: your own voice is a card. Click **Use model**, wait until it says Active, and let WoW read some lines
  again. The Health tab says whether she runs on the graphics card.
- [ ] 6. If something is wrong, open the Health tab and send what **Kafka Doctor** writes. To go back, paste this, then
  quit Koaxia TTS from its icon and open it again:

  ```powershell
  'ServerEngine=python','Transport=http','InstallerEngine=ps' | ForEach-Object { $n, $v = $_ -split '='; reg add HKCU\SOFTWARE\KafkaTTS /v $n /d $v /f }
  ```

  To undo it later, paste it once more with `rust`, `pipe` and `rust` in it.

**Once, when it suits**

- [ ] 16. Uninstall removes the app, its Start menu folder and both tasks. The Voicepack's own Kafka is back, unless an
  earlier kit had lost it (the end of the install says so). What is yours in the install folder stays, and is named.
- [ ] 17. (Optional) On a PC without WebView2, the installer downloads it by itself, and the app opens afterwards.

**Passed on 0.13.1 (15 December):** the update check and the channel button; Free VRAM and switching between the three
voices; the CPU and GPU numbers against Task Manager; the tray's Check for updates after a logon; browser shortcuts
off; the WoW tab's addon check and Copy /sp; the six Health checks and their tools; LuxTTS with its short clip.

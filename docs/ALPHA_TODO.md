# Koaxia TTS: what is left (Alpha)

As of 2026-12-24, after Alpha 0.13.7 (published that day). The owner's dated decisions in `PHASE2_DECISIONS.md` win
over this file.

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

## 1. The next Alpha: what it has so far

- **The installer in the exe has its own window** (#116), and tells what is the kit's, another program's or the player's
  as the PowerShell one does (#139). It stays switched off, so a player sees nothing of it.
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
- **ONNX Runtime and DirectML lie beside the app**, with their licences (#150): in the full kit and in the small update,
  which is about 35 MB now. Nothing uses them by default. A voice of the player's own in "Koaxia voices" speaks with
  them when `ServerEngine` is `rust`. Another program's file by such a name stays.

It needs the owner's OK for that release, and every check green on the exact commit released. What Alpha 0.13.7 brought
is in this file's history (e6047cc) and in the pull requests #115 and #117 to #123.

## 2. Next: the full Rust build

Three settings under `SOFTWARE\KafkaTTS` choose what runs. An audit of 0.13.4 found none of the three ready to change.
Each one needs its findings fixed, green Windows CI with all three on, the owner's live check and the owner's OK.

| Setting | Default | The Rust value | What is in the way |
| :-- | :-- | :-- | :-- |
| `ServerEngine` | `python` | `rust` | Never tried on a real PC with WoW: the owner's check in section 10. The audit's findings are fixed in 0.13.6 |
| `Transport` | `http` | `pipe` | The same. Only from 0.13.6 on: the bridge up to 0.13.4 has no pipe, and with 0.13.5 a Rust server that cannot run leaves only the backup voice |
| `InstallerEngine` | `ps` | `rust` | Since 0.13.7 it keeps what is not the kit's, as `ps` does. From the next kit on it has a window of its own (`R3_INSTALLER.md`). Never tried on a real PC: the owner's check there |

`get-kafka.ps1` on `main` changes its default only after a kit with that window is out.

**SoVITS is Beta 0.1.0** (owner, 23 December): GPT-SoVITS v2 Pro inside the app, with no Python and no second server.
`BETA_PLAN.md` and `BETA_TASKS.md` say what is built, in which order, and what the owner is asked. Until then
`SOVITS_V2PRO.md` is how to add it by hand.

## 3. The rest of the look

- What waits for the owner in `REDESIGN.md` section 15: how mature art reaches players, a streamer mode, and whether
  players see the engine switch.
- The Setup Guide has no `<main>` landmark for screen readers.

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

### Automated: green on the phase branch first

- `app`: the Rust tests and lints on Linux and Windows, every screen without an error, the exe starting, speaking and
  quitting cleanly, a clean reinstall and the move from the old folder with both installers, and the server tests
  against both servers.
- `bridge and server`: the bridge, Windows speaking through it, the Python server, the installer's checks.
- `ui screens`: the PowerShell screens. `kit tools`: the kit builder, the joiner, the one-liner.
- `sovits`: the voice in the exe held to PyTorch; the small update over the published kit by the pasted line with all three
  switches on, the voice worker and a voice of the player's own from that install; a PC without Microsoft's C++ runtime.
  It starts only for its own paths: where they did not start it on the commit released, run it by hand there.
- `hygiene`, on every PR: who made each commit, no trailers, no personal paths.

### The owner's live checks

Only the owner can run these: they need a Windows PC with an RTX card and WoW. They run on the published Alpha, and
what they find goes into the next one.

**On Alpha 0.13.7, with the normal settings**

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
- [ ] 6. Paste this. It shows Wow.exe and, under it, "runs go over it":

  ```powershell
  Select-String "$env:LOCALAPPDATA\KafkaTTS\bridge.log" -Pattern 'loaded into .*Wow|runs go over it' | Select-Object -Last 4
  ```

- [ ] 7. To go back, paste this, then quit Koaxia TTS from its icon and open it again:

  ```powershell
  reg add HKCU\SOFTWARE\KafkaTTS /v ServerEngine /d python /f
  reg add HKCU\SOFTWARE\KafkaTTS /v Transport /d http /f
  ```

**Once, when it suits**

- [ ] 16. Uninstall removes the app, its Start menu folder and both tasks. The Voicepack's own Kafka is back, unless an
  earlier kit had lost it (the end of the install says so). What is yours in the install folder stays, and is named.
- [ ] 17. (Optional) On a PC without WebView2, the installer downloads it by itself, and the app opens afterwards.

**Not yet:** `InstallerEngine` `rust`. Its window (#116) comes with the kit after 0.13.7. Then it is the owner's to try.

**Passed on 0.13.1 (15 December):** the update check and the channel button; Free VRAM and switching between the three
voices; the CPU and GPU numbers against Task Manager; the tray's Check for updates after a logon; browser shortcuts
off; the WoW tab's addon check and Copy /sp; the six Health checks and their tools; LuxTTS with its short clip.

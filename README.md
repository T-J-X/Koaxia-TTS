# Koaxia TTS

> **by TJX** · [github.com/T-J-X/True-Kafka-TTS](https://github.com/T-J-X/True-Kafka-TTS)

Koaxia TTS is the new name of **True Kafka TTS**. The program file is `Koaxia TTS.exe`, its Start menu folder *Koaxia TTS* and the install folder `C:\Program Files\Koaxia TTS`: an update moves an install in `C:\Program Files\KafkaTTS` there with its voice models, Python and lexicon, and removes the old program and shortcuts. Your settings, the scheduled tasks and the voice **Spoken Players Kafka** keep their names, so WoW keeps working.

![Koaxia TTS](install/assets/kafka_hero.png)

A neural Windows SAPI 5 voice of Kafka (Honkai: Star Rail) built for World of Warcraft and the **[Spoken Players - Chat TTS](https://www.curseforge.com/wow/addons/spoken-players-chat-tts)** addon. Powered by **Qwen3-TTS-12Hz-1.7B-Base** on your NVIDIA GPU with an automatic **Piper** CPU fallback (`en_US-kafka-medium.onnx`), a native 64-bit **Rust SAPI 5 bridge**, per-PC Authenticode signing, an interactive graphical installer, and one desktop app, **Koaxia TTS** (a native Rust program with its tray icon built in), to test, tune, manage and update the voice.

**Release channel: Alpha.** Versions are numbered `0.MINOR.PATCH` and shown as **Alpha 0.x.y**; release tags are `kit-v0.x.y` (see [docs/VERSIONING.md](docs/VERSIONING.md)).

---

## One-Line Install (Windows 10 / 11)

Open **PowerShell**, paste this line, and press Enter:

```powershell
irm https://raw.githubusercontent.com/T-J-X/True-Kafka-TTS/main/get-kafka.ps1 | iex
```

It downloads the newest Alpha release kit (resuming automatically if your connection drops), checks every part's SHA-256, unpacks to `%LOCALAPPDATA%\KafkaKit`, and launches the interactive **Koaxia TTS** installer. Re-running the same line updates an existing install (a [clean reinstall](#clean-reinstall-0130-and-later) that keeps your voice models, settings and lexicon). The app's **Download update** button runs this same line for you.

### From a local checkout
Double-click `install\Install.cmd` (allow Administrator rights when prompted). It handles Python, PyTorch (CUDA 12.8), `faster-qwen3-tts`, `piper-tts`, Qwen3-TTS 1.7B, the Koaxia TTS app (and the WebView2 Runtime if the PC lacks it), per-PC code signing, 64-bit SAPI registration, the app's logon task, and a live voice test.

---

## Architecture

```text
WoW / Spoken Players ──SAPI 5──▶ kafka_sapi.dll (Rust, Signed) ──HTTP 127.0.0.1:41729──▶ Local Supervisor
  "Spoken Players Kafka"              bridge/ (64-bit COM)         streams 24 kHz PCM      ├─ 1. Qwen3-TTS 1.7B / 0.6B or LuxTTS (GPU worker)
                                                                                            └─ 2. Kafka Piper ONNX (CPU, instant)
                                      └─ if server is down (>6s) ──▶ Windows / Voicepack backup (auto-wakes server)
```

- **Rust SAPI 5 Bridge (`bridge/`):** 64-bit COM engine (`ISpTTSEngine` + `ISpObjectWithToken`) registered under `HKLM\SOFTWARE\Microsoft\Speech\Voices\Tokens\SpokenPlayers_kafka`. Strips `{sp:N}` speaker prefixes, caches `spmap:` group voice maps silently, routes `spwho:` hidden boss-fight lines to muted/other voices, and wakes the server on volume-0 warm-ups.
- **Per-PC Code Signing (`install/common.ps1`):** WoW silently mutes unsigned SAPI engines. During installation, a unique RSA-3072 SHA-256 certificate is created for that PC, trusted in `LocalMachine\Root` and `TrustedPublisher`, used to sign `kafka_sapi.dll`, `Koaxia TTS.exe` and the helper PowerShell scripts, and its private key is deleted immediately.
- **Three-Tier Fallback (`server/kafkatts/supervisor.py`):**
  1. **Blue-violet — Qwen3-TTS 1.7B (GPU):** full neural voice cloning from `refs/kafka_ref_clean.wav`, streaming 24 kHz PCM with CUDA graphs (`faster-qwen3-tts`), prosody pacing, and a 64 MB phrase cache for repeated raid callouts.
  2. **Amber — Kafka Piper ONNX (CPU):** bundled in `piper/en_US-kafka-medium.onnx`; speaks instantly while Qwen3-TTS warms up after PC logon (1–8 min) or if the GPU hits an error.
  3. **Red — Windows / Voicepack Backup:** handled inside the Rust bridge when the server isn't running yet, while auto-starting the server in the background.
- **The Koaxia TTS app & Setup Guide (`app/`, `install/tutorial.html`):** `Koaxia TTS.exe`, a native Rust program (Tauri 2) whose window is drawn by Microsoft Edge WebView2, with its tray icon built in. It starts hidden in the tray at logon with a custom Kafka avatar icon + status ring (Red = offline, Amber = Piper CPU backup, Blue-violet = full neural voice ready), personalized status messages with warmup ETA, an interactive voice test console, the WoW, Health and Models tabs, Kafka Doctor, the updater, and an offline setup guide. Every server call goes through the app's Rust core; the page never talks to the server itself.

---

## The Koaxia TTS App

Koaxia TTS (`Koaxia TTS.exe` in `C:\Program Files\Koaxia TTS`) is **one app**: a native Rust program (Tauri 2) whose window is drawn by Microsoft Edge WebView2, with its tray icon built in. Since **Alpha 0.13.0** it replaces the PowerShell window of earlier kits, with the same four tabs (**Voice**, **WoW**, **Health**, **Models**) and the same look (the glass column, Kafka on the right). `helper-ui.ps1` still ships in the install folder as a fallback, but nothing starts it.

- **At Windows logon** the scheduled task *KafkaTTS Tray* starts it hidden in the tray (`Koaxia TTS.exe --minimized`), and it starts the TTS server. The server's task, *KafkaTTS Server*, has no trigger: it only runs on demand. **Opening it** (left-click the tray icon, or Start menu → *Koaxia TTS* → *Koaxia TTS*) shows the window and starts the TTS server if it is not running.
- **X** hides the window to the tray; Kafka keeps talking. **Right-click** the tray icon for the menu: Open Koaxia TTS, Test voice, Start TTS server (Restart TTS server while it runs), Free VRAM now, Check for updates, Run Kafka Doctor, Open logs folder, Quit Koaxia TTS.
- **Quit Koaxia TTS** exits the app **and** stops the TTS server and the model worker: nothing is left in Task Manager and the VRAM is freed. Until you open Koaxia TTS again nothing starts the TTS server, so WoW uses the backup voice. If WoW is running, the app asks before quitting (with a *Don't ask again* option).
- **WebView2:** built into Windows 11 and on most Windows 10 PCs. If it is missing, the installer offers to download and install Microsoft's Evergreen WebView2 Runtime (it checks the download is signed by Microsoft). If that does not happen, the voice in WoW still works: install the runtime from <https://go.microsoft.com/fwlink/p/?LinkId=2124703> and open Koaxia TTS again.
- **Logs:** `%LOCALAPPDATA%\KafkaTTS` (`app.log`, `server.log`, `qwen.log`, `bridge.log`, `start.log`).

### Updates

The app checks GitHub Releases at start, every 30 minutes while its window is visible, and when you ask (the download-arrow button at the top right, or the tray menu's *Check for updates*). A banner says **Update ready**, **Up to date** or **Update check failed**. The **Channel: Alpha** button in the update banner switches the channel (Alpha includes pre-releases). **Download update** runs the one-line installer (`get-kafka.ps1`) in its own window; its installer closes the app first. **×** hides an update banner until you next check by hand.

### Clean reinstall (0.13.0 and later)

Every install and update first asks a running Koaxia TTS to close, then finds and removes what earlier kits left, by task name, process command line and shortcut name (never by paths an old kit wrote):

- **Removed:** the old app (`True Kafka TTS.exe`, or the PowerShell window) and the old Python tray, the server and its worker, both scheduled tasks whatever their triggers, every Start menu and desktop shortcut of earlier kits and their *Kafka voice* Start menu folder (the current ones are made again), the voice's registration (made fresh), `app-quit.flag` and the restarts record, and the old code in the install folder (`install\`, `server\`, and a stale, half-made or broken Python environment), each only when the kit's own files are in it.
- **Moved:** an install in earlier kits' `C:\Program Files\KafkaTTS` moves to `C:\Program Files\Koaxia TTS` (in one go, or what is kept piece by piece), and the Python environment and the voice's registration follow it. A folder you chose yourself stays where it is.
- **Kept:** the downloaded voice models of every engine, your settings (name, voice token key, idle unload, voice stability), your edits to `server\lexicon.txt`, and the logs.

The app is copied into the install folder and signed on the PC like the bridge DLL. A whole Python environment whose packages are this kit's pinned versions is kept (nothing runs from it once the old processes are ended), so a fast update stays a fast update; an older one is made again, and the one-line installer then fetches the full kit.

### Models tab

- **Find more voices** searches Hugging Face for TTS models, shows your GPU, VRAM, CPU and RAM, and gives each result a fit badge: **Runs great**, **Runs** or **Too big**. Downloads show progress and can be cancelled.
- Only models the engine can run can be used: **Qwen3-TTS** and **LuxTTS** today. Others are download-only. Gated repositories need a Hugging Face login. Every voice clones Kafka from the same reference clip (`refs/kafka_ref_clean.wav`).
- **Memory:** only one model is loaded at a time. **Free VRAM now** ends the model's process at once, so its VRAM and RAM go back to zero; **Unload when idle** (Never, 5, 10 or 30 min) does the same for you (default 10 min for Qwen3-TTS on a GPU, Never for LuxTTS). Piper speaks while a model reloads.
- **Voice stability:** **Steady**, **Balanced** (default) or **Expressive**.

| Part | VRAM |
| :-- | :-- |
| Rust SAPI bridge | 0 |
| Kafka Piper (CPU) | 0 |
| LuxTTS Turbo | about 0.5 GB |
| Qwen3-TTS 0.6B | about 2.2 GB |
| Qwen3-TTS 1.7B (bundled default) | about 4.2 GB |

A bare CUDA context already takes 400–500 MB of the GPU figures.

---

## Using in World of Warcraft

1. Install **[Spoken Players - Chat TTS](https://www.curseforge.com/wow/addons/spoken-players-chat-tts)** from CurseForge (and optionally the [Spoken Players Voicepack](https://spokenplayers.sahnet.ee) *before* installing Koaxia TTS).
2. Close and restart WoW after installation (WoW scans Windows SAPI voices only at launch).
3. Type `/sp` in chat and select **`Spoken Players Kafka`** (also available in `Esc → Options → Accessibility → Text to Speech`).
4. Edit pronunciations live without restarting in `C:\Program Files\Koaxia TTS\server\lexicon.txt` (lines like `<YourName> = <how it sounds>`, or `brb = be right back`).

### Testing without WoW
```powershell
powershell -ExecutionPolicy Bypass -File "C:\Program Files\Koaxia TTS\simulate-wow.ps1"
```

---

## Development & Tests

- **Rust bridge:** `cd bridge && cargo test`
- **Rust app (`app/`):** `cargo test -p kafka_app_core --locked`; UI screenshots: `node tools/shot_app.js --state all --tab all`
- **Python server & installer:** `cd server && python -m pytest` and `python -m pytest install/tests tools/tests`
- **Windows SAPI end-to-end smoke test (Admin):** `powershell -ExecutionPolicy Bypass -File bridge\tests\sapi_smoke.ps1 -Dll bridge\dist\kafka_sapi.dll`
- **Build full offline release kit:** `gh workflow run kit.yml -f version=0.13.1 -f channel=alpha` (or GitHub Actions → **"Build the full kit"**); version policy in [docs/VERSIONING.md](docs/VERSIONING.md)
- **Roadmap (Rust-first plan, transport, latency):** [docs/RUST_PLAN.md](docs/RUST_PLAN.md)

---

## Credits

- **Qwen3-TTS** (`Qwen/Qwen3-TTS-12Hz-1.7B-Base`) & `faster-qwen3-tts` — primary GPU neural voice engine
- **Piper** (`piper-tts`) — fast CPU ONNX fallback voice
- **Spoken Players - Chat TTS** — World of Warcraft chat TTS addon & SAPI voice protocol

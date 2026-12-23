# Koaxia TTS

**World of Warcraft's chat, read aloud in Kafka's voice.** Koaxia TTS adds a Windows voice of Kafka (Honkai: Star Rail) that the [Spoken Players - Chat TTS](https://www.curseforge.com/wow/addons/spoken-players-chat-tts) addon and WoW's own text to speech can use. Your own NVIDIA graphics card makes the voice: no account, and your chat is not sent anywhere.

![Kafka, the voice of Koaxia TTS](install/assets/kafka_hero.png)

Hear her first: [a dungeon run](outputs/kafka_voice_lines/Kafka_03_dungeon_run.wav), [after a boss](outputs/kafka_voice_lines/Kafka_07_boss_was_brutal.wav), [Molten Core](outputs/kafka_voice_lines/Kafka_08_molten_core.wav).

**This is an Alpha, by TJX.** It works, but expect rough edges and frequent updates. The newest kit is at the top of [Releases](https://github.com/T-J-X/True-Kafka-TTS/releases).

[What you need](#what-you-need) · [Install](#install) · [In the game](#in-the-game) · [The app](#the-app) · [Voice models and memory](#voice-models-and-memory) · [Updates](#updates) · [Uninstall](#uninstall) · [If something is wrong](#if-something-is-wrong) · [Good to know](#good-to-know) · [How it works](#how-it-works) · [Development](#development)

---

## What you need

- **Windows 10 or 11**, 64-bit.
- **An NVIDIA graphics card, RTX 20-series or newer**, with a recent driver and about 5 GB of its memory free while WoW runs. With less, switch to a lighter model afterwards. AMD and Intel cards do not work: the installer stops.
- **About 29 GB free on C:** while installing. The voice keeps about 13 GB.
- **A download of about 8 GB.** Updates are usually about 20 MB.
- **World of Warcraft** with the [Spoken Players - Chat TTS](https://www.curseforge.com/wow/addons/spoken-players-chat-tts) addon. Kafka speaks English: chat in other languages may sound wrong.

## Install

1. Install the addon from [CurseForge](https://www.curseforge.com/wow/addons/spoken-players-chat-tts). If you also want its [Voicepack](https://spokenplayers.sahnet.ee), with voices for the other races, install that now too. If you install or update the Voicepack later, install Koaxia TTS again afterwards, because the Voicepack puts its own Kafka voice back.
2. Close World of Warcraft.
3. Click Start, type **PowerShell** and press Enter. Paste this line and press Enter:

   ```powershell
   irm https://raw.githubusercontent.com/T-J-X/True-Kafka-TTS/main/get-kafka.ps1 | iex
   ```

4. A Koaxia TTS window shows the download. Leave the PowerShell window open too: it does the work, and checks every file. If the download stops, paste the same line again and it carries on.
5. Click **Yes** when Windows asks to allow changes. In the installer, type your name if you want Kafka to greet you by it, then click **Install**. It takes 10 to 20 minutes, some steps look still for minutes, and Kafka speaks at the end.
6. When it says **Koaxia TTS is installed**, click **Finish**.

If the line does not work, open [Releases](https://github.com/T-J-X/True-Kafka-TTS/releases), take the kit at the top and follow "By hand" on its page. Do not use **Code > Download ZIP** above: that is the source code, without the app.

The downloaded kit stays in `%LOCALAPPDATA%\KafkaKit\kit`, about 8 GB. Delete that folder if you need the room.

## In the game

1. Start WoW. It looks for voices only when it starts.
2. Type `/sp` in chat and pick **Spoken Players Kafka** for a player, a channel or yourself. The voice is also in WoW's own list, under Options > Accessibility > Text to Speech.

After you sign in to Windows, her real voice takes 1 to 8 minutes to load. Until then her lighter Piper voice says the lines. After 10 minutes without a line the real voice leaves the graphics card, so that WoW gets the memory back: Piper says the next line while it loads again. That is normal, and you can [change it](#voice-models-and-memory).

**She says a name wrong?** In the app, open the **WoW** tab and click **Edit lexicon** (and **Yes** when Windows asks). Write one line for each word, without brackets or quotes, such as `YourName = how it sounds` or `brb = be right back`, and save. It counts from the next chat line, for every voice.

## The app

Koaxia TTS is one app: its window and its icon by the clock are the same program. It starts hidden by the clock when you sign in to Windows, and starts the TTS server, which does the speaking. Click the icon, or **Koaxia TTS** in the Start menu, to open the window.

| Tab | What it is for |
| :-- | :-- |
| **Voice** | Type a line and she says it. Enter speaks, the Up arrow brings back your last line, Esc stops her. |
| **WoW** | The steps in the game, with Copy /sp and Edit lexicon. |
| **Health** | Six checks that WoW can use the voice, and the tools: Kafka Doctor, Voice console, Open logs, Simulate WoW. |
| **Models** | Which voice model speaks, how steady she sounds, and how long the model stays in memory. |

Below the tabs are the **Guide**, **Restart** for the TTS server, and **Settings** with your name.

**The icon by the clock** is the Koaxia K:

- **without a dot:** her real voice is ready;
- **with an amber dot:** Piper speaks for now, because the real voice is loading, resting or failed;
- **with a red dot:** the TTS server is off or has a problem, so WoW uses the backup voice (a Windows voice, or the Voicepack's own Kafka);
- **grey:** it is still checking the TTS server.

It follows the TTS server, not WoW. If it looks fine and WoW is silent, open the **Health** tab. Right-click the icon for the menu: Open Koaxia TTS, Test voice, Start TTS server (Restart TTS server while it runs), Free VRAM now, Check for updates, Run Kafka Doctor, Open logs folder and Quit Koaxia TTS.

**X** hides the window; Kafka keeps talking. **Quit Koaxia TTS** ends the app, the TTS server and the voice model, and frees the graphics memory. WoW then uses the backup voice until you open Koaxia TTS or sign in to Windows again.

## Voice models and memory

| Model | Graphics memory | |
| :-- | :-- | :-- |
| **Qwen3-TTS 1.7B** | about 4.2 GB | Comes with the kit. The richest voice. |
| **Qwen3-TTS 0.6B** | about 2.2 GB | A 2.4 GB download. Nearly the same voice for 8 GB cards. |
| **LuxTTS Turbo** | about 0.5 GB | A 0.6 GB download. The fastest, and the kindest to WoW on small cards. |
| Piper | none | Always there. Speaks while a model loads or rests. |

Pick one in the **Models** tab with **Download** or **Use model**. Only one is loaded at a time.

- **Unload when idle** (Never, 5, 10 or 30 min) sets when a model leaves the graphics card: after 10 minutes for Qwen3-TTS, never for LuxTTS, unless you change it. **Free VRAM now** does it at once.
- **Voice stability** (Steady, Balanced or Expressive) sets how alike she sounds from line to line. It works for the Qwen3-TTS models.
- **Find more voices**, a search on Hugging Face, is greyed out for now. You can add a voice engine of your own, such as GPT-SoVITS, by hand: see [docs/ADD_AN_ENGINE.md](docs/ADD_AN_ENGINE.md).

## Updates

The app looks for a new kit when you open its window, every 30 minutes while the window is open, and when you ask (the download arrow at the top right, or **Check for updates** in the icon's menu). Hidden by the clock it does not look, so open it now and then.

To update, close WoW and press **Download update**. The update runs in its own window: click **Yes** when Windows asks, then **Update**. The app closes for it and opens again afterwards. If it stops, the card in the app says why and offers **Try again**. Leave that card on **Alpha channel**: every kit so far is an Alpha, so Stable has nothing new.

Pasting the install line again updates too. It also repairs a broken install: when the PowerShell window asks "Install it again anyway?", type `y` and press Enter.

Every update is a clean install:

- **It keeps** the voice models, your name and settings, your changes to `lexicon.txt`, the logs, and voice engines you added by hand in `server\engines` (kits 0.13.0 to 0.13.4 deleted those).
- **Everything else** of the old kit goes: the program, its shortcuts, the scheduled tasks and the voice's registration are made fresh.

Koaxia TTS was called **True Kafka TTS** up to Alpha 0.13.3. An update from there moves the install from `C:\Program Files\KafkaTTS` to `C:\Program Files\Koaxia TTS` and takes the old shortcuts away. The voice is still called Spoken Players Kafka, so nothing changes in WoW.

## Uninstall

Close WoW, open `C:\Program Files\Koaxia TTS` and double-click **Uninstall.cmd**. (Koaxia TTS is not in Windows' own list of apps.) It removes the app, its icons, the voice, the model that came with the kit, both scheduled tasks and the certificate, and puts the Voicepack's own Kafka back if you had it. If she is not back, an earlier kit had lost her (0.12.3 to 0.13.4 could): run the Voicepack's setup again. What is your own in that folder stays there, and the uninstall names it: changes to `server\lexicon.txt`, voice engines you added by hand (`server\engines`), and clips (`refs`) and models (`models`) of your own. With nothing of yours in it, the folder goes too.

Two folders stay, and you can delete them:

- `%LOCALAPPDATA%\KafkaTTS`: logs, settings and the models you downloaded in the app.
- `%LOCALAPPDATA%\KafkaKit`: the downloaded kit.

## If something is wrong

Double-click **Kafka Doctor** on the desktop first. It checks everything, starts the TTS server if it is off, and says what to do.

| What happens | What to do |
| :-- | :-- |
| Kafka is not in WoW's list of voices | Close WoW completely and start it again. Still missing: run Kafka Doctor. |
| The backup voice speaks: a Windows voice, or the Voicepack's own Kafka | The TTS server is off. Open Koaxia TTS from the Start menu. If you installed or updated the Voicepack after Koaxia TTS, install Koaxia TTS again instead: the Voicepack puts its own Kafka voice back. |
| She sounds flatter than usual | That is Piper, covering while the real voice loads or rests. If it stays that way, run Kafka Doctor. |
| Lines start late or stutter in raids | WoW is using the whole graphics card. Lower **Max Foreground FPS** in WoW's graphics options, or pick a lighter model. The top of the app's window shows her speed: below 1x realtime, the card cannot keep up. |
| The app's window does not open | Install Microsoft's [WebView2 Runtime](https://go.microsoft.com/fwlink/p/?LinkId=2124703) and open Koaxia TTS again. WoW can use the voice without it. |

Still stuck? [Open an issue](https://github.com/T-J-X/True-Kafka-TTS/issues) and attach `KafkaDoctor.txt`, which Kafka Doctor saves on your desktop. Everyone can read an issue, so read the file first and delete what you do not want to share: it names your PC and your Windows user, and holds the last chat lines she read.

## Good to know

- **Your chat stays on your PC.** The speech is made there, and the TTS server answers only programs on the same PC. Koaxia TTS goes online to look for updates (GitHub) and to download a model you pick (Hugging Face). Its logs, in `%LOCALAPPDATA%\KafkaTTS`, hold the start of every line she read.
- **It changes nothing in WoW's folder.** It only looks whether the addon is there. It adds one Windows voice, two scheduled tasks, and a certificate made for your PC alone, because WoW ignores voices that are not signed. The certificate's private key is deleted right after signing.
- **It is a fan project.** It is not made or endorsed by HoYoverse, Blizzard Entertainment or the makers of Spoken Players. Kafka and Honkai: Star Rail belong to HoYoverse. The voice is a computer copy made from a short clip of the character.

---

## How it works

```text
WoW / Spoken Players ──SAPI 5──▶ kafka_sapi.dll (Rust, signed) ──127.0.0.1:41729──▶ TTS server
  "Spoken Players Kafka"           bridge/ (64-bit COM)           24 kHz PCM stream    ├─ 1. Qwen3-TTS or LuxTTS (graphics card)
                                                                                       └─ 2. Kafka's Piper voice (processor)
                                     └─ server off, or no audio within 6 s ──▶ 3. Windows or Voicepack backup voice (and wakes the server)
```

- **The bridge** (`bridge/`) is a 64-bit SAPI 5 engine in Rust. It takes the addon's `{sp:N}` prefixes off, keeps `spmap:` group voice maps, sends hidden `spwho:` boss-fight lines to muted or other voices, and wakes the server on the addon's silent warm-up lines.
- **The TTS server** (`server/`) streams the voice model's audio, evens out the pace, and keeps the lines it has said, so a repeated raid callout plays at once. Qwen3-TTS copies Kafka from a 9.5 second clip (`refs/kafka_ref_clean.wav`), LuxTTS from its first 4.75 seconds.
- **The app** (`app/`) is a native Rust program (Tauri 2) whose window is drawn by Microsoft Edge WebView2. Every call to the server goes through its Rust side; the page never talks to the server itself. The scheduled task *KafkaTTS Tray* starts it at sign-in with `--minimized`; the server's task, *KafkaTTS Server*, has no trigger and runs on demand.
- **Signing** (`install/common.ps1`): the installer makes an RSA-3072 certificate for that PC, trusts it there, signs `kafka_sapi.dll`, `Koaxia TTS.exe` and the helper scripts with it, and deletes the private key.
- **Logs** are in `%LOCALAPPDATA%\KafkaTTS`: `server.log` (every line and which voice said it), `qwen.log` (the real voice: loading, speed, errors), `bridge.log` (what WoW asked for, in UTC), `app.log` and `start.log`.

## Development

Start with [AGENTS.md](AGENTS.md) (the layout, the rules and every command) and [docs/ALPHA_TODO.md](docs/ALPHA_TODO.md) (what is left).

- **Rust app:** `cd app && cargo test -p kafka_app_core --locked`; screenshots of every screen with `node tools/shot_app.js --state all --tab all`
- **Bridge:** `cd bridge && cargo test`
- **Server, installer and kit tools:** `python -m pytest server/tests install/tests tools/tests -q`
- **Windows speaking through the bridge** (administrator): `powershell -ExecutionPolicy Bypass -File bridge\tests\sapi_smoke.ps1 -Dll bridge\dist\kafka_sapi.dll`
- **WoW without WoW**, on an installed PC: `powershell -ExecutionPolicy Bypass -File "C:\Program Files\Koaxia TTS\simulate-wow.ps1"`
- **Versions and releases:** [docs/VERSIONING.md](docs/VERSIONING.md). Every kit so far is **Alpha 0.x.y**, with the tag `kit-v0.x.y`.
- **Installing from a checkout:** `install\Install.cmd` installs the voice without the app, because the built program is not in the repo. It needs Python 3.10 to 3.13 and downloads PyTorch and Qwen3-TTS 1.7B (about 7.5 GB).

## Credits

- **[Spoken Players - Chat TTS](https://www.curseforge.com/wow/addons/spoken-players-chat-tts)**: the World of Warcraft addon Kafka speaks for
- **Qwen3-TTS** (`Qwen/Qwen3-TTS-12Hz-1.7B-Base` and `-0.6B-Base`) with `faster-qwen3-tts`: Kafka's real voice
- **LuxTTS** (`YatharthS/LuxTTS`, built on ZipVoice): the light model
- **Piper** and **espeak-ng**: the voice that covers while the others load

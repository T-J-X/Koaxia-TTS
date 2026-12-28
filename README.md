<div align="center">

<picture>
  <source media="(max-width: 820px)" srcset="docs/design/readme/hero-narrow.svg" />
  <img src="docs/design/readme/hero.svg" width="100%" alt="Koaxia TTS by TJX. Kafka reads your World of Warcraft chat aloud, in her voice, made on your own PC. For the Spoken Players addon." />
</picture>

</div>

**Have the Beta kit?** Follow the [Beta setup instructions](install/native/README.txt).
Close WoW and run `Install.cmd` from the extracted kit. Beta includes GPT-SoVITS v2 Pro
and a Piper backup. Both can run on the processor without an NVIDIA card.

The setup steps, samples, screenshots and hardware requirements below describe the **Alpha kit**.

```powershell
irm https://raw.githubusercontent.com/T-J-X/Koaxia-TTS/main/get-kafka.ps1 | iex
```

<p align="center">
  Paste it into <strong>Windows PowerShell</strong>.
  <br />
  <a href="#in-the-game">In the game</a> &middot;
  <a href="#the-app">The app</a> &middot;
  <a href="#set-it-up">Set it up</a> &middot;
  <a href="#when-she-does-not-speak">When she does not speak</a> &middot;
  <a href="#under-the-hood">Under the hood</a>
</p>

<img src="docs/design/readme/thread.svg" width="100%" alt="" />

## In the game

<picture>
  <source media="(max-width: 820px)" srcset="docs/design/readme/flow-narrow.svg" />
  <img src="docs/design/readme/flow.svg" width="100%" alt="A line of World of Warcraft chat goes to the voice Spoken Players Kafka, the voice you pick with /sp, and Kafka says it aloud." />
</picture>

<p align="center">
  Four lines in her voice (<code>.wav</code>):
  <br />
  <a href="outputs/kafka_voice_lines/Kafka_03_dungeon_run.wav"><strong>&#9654; Dungeon run</strong></a> &middot;
  <a href="outputs/kafka_voice_lines/Kafka_07_boss_was_brutal.wav"><strong>&#9654; After a boss</strong></a> &middot;
  <a href="outputs/kafka_voice_lines/Kafka_08_molten_core.wav"><strong>&#9654; Molten Core</strong></a> &middot;
  <a href="outputs/kafka_voice_lines/Kafka_10_gg_everyone.wav"><strong>&#9654; GG everyone</strong></a>
</p>

## The app

<picture>
  <source media="(max-width: 820px)" srcset="docs/design/readme/tour-narrow.svg" />
  <img src="docs/design/readme/tour.svg" width="100%" alt="The Koaxia TTS window, tab by tab. Voice: type a line and she says it. WoW: the steps in the game and your own word list. Health: six checks that WoW can use the voice. Models: which voice model speaks, and its memory." />
</picture>

<sub>The app's own window, as <code>tools/shot_app.js</code> draws it with the preview's sample figures.</sub>

## Set it up

For Beta, use the [instructions in the full kit](install/native/README.txt). The steps and sizes here are for Alpha.

<picture>
  <source media="(max-width: 820px)" srcset="docs/design/readme/steps-narrow.svg" />
  <img src="docs/design/readme/steps.svg" width="100%" alt="Three steps. One: paste the line into Windows PowerShell and press Enter. Two: let it install, about 8 GB to download, on a PC with an NVIDIA card. Three: in World of Warcraft type /sp and choose Spoken Players Kafka." />
</picture>

1. Install [Spoken Players - Chat TTS](https://www.curseforge.com/wow/addons/spoken-players-chat-tts) and close World of Warcraft. If you use its [Voicepack](https://spokenplayers.sahnet.ee), install that first.
2. Paste the line at the top into **Windows PowerShell**, say **Yes** to Windows, then **Install**.
3. Start WoW, type `/sp`, and pick **Spoken Players Kafka**.

| You need | |
| :--- | :--- |
| Windows | 10 or 11, 64-bit |
| Graphics card | NVIDIA, RTX 20 or GTX 16 series or newer. 6 GB of memory or more is best. |
| Disk | About 29 GB free to install. About 13 GB stays. |
| Download | About 8 GB the first time, about 35 MB for an update |

## When she does not speak

| By the clock | What it means | What to do |
| :---: | :--- | :--- |
| <img src="docs/design/readme/tray-ready.webp" width="40" alt="The tray icon, ready" /> | Her voice is ready. | In WoW, type `/sp` and pick **Spoken Players Kafka**. WoW reads the list of voices only when it starts, so restart it after installing. |
| <img src="docs/design/readme/tray-piper.webp" width="40" alt="The tray icon in amber" /> | Piper speaks for now: her voice is loading or resting. | Wait a moment. Her own voice takes the next lines. |
| <img src="docs/design/readme/tray-offline.webp" width="40" alt="The tray icon in red" /> | The TTS server is off. | Right-click the icon, then **Start TTS server**. |

Still quiet? Open the **Health** tab and press **Kafka Doctor**. It runs the checks and saves `KafkaDoctor.txt` to your Desktop. The file holds recent chat lines: take out what you want kept private before you post it in an [issue](https://github.com/T-J-X/Koaxia-TTS/issues). If you install or update the Voicepack later, install Koaxia TTS again afterwards.

A line is never left unsaid:

<picture>
  <source media="(max-width: 820px)" srcset="docs/design/readme/voices-narrow.svg" />
  <img src="docs/design/readme/voices.svg" width="100%" alt="Who says a line. Her voice, Qwen3-TTS on your graphics card, starts about 0.2 seconds after the line arrives when the card is free. If she has made no sound by 4.8 seconds, Piper, her voice on the processor, takes the line. If the server has brought no sound by 6 seconds, the Windows or Voicepack backup voice inside the bridge speaks." />
</picture>

<sub>4.8 s and 6 s are the limits in the code. 0.2 s is her first sound as reported on an RTX 3070 Ti with the card free; in a busy fight it comes later.</sub>

## Under the hood

<picture>
  <source media="(max-width: 820px)" srcset="docs/design/readme/path-narrow.svg" />
  <img src="docs/design/readme/path.svg" width="100%" alt="The way a line of chat takes. World of Warcraft with the Spoken Players addon speaks through 64-bit SAPI 5 into kafka_sapi.dll, the voice bridge written in Rust and signed on your PC. The bridge sends the line over a named pipe, 0.03 milliseconds a line in CI, to Koaxia TTS.exe, the TTS server in Rust. The server speaks with her voice, Qwen3-TTS on the graphics card, or with Piper on the processor. If the server is off or silent for 6 seconds, the bridge speaks with the Windows or Voicepack backup voice." />
</picture>

<picture>
  <source media="(max-width: 820px)" srcset="docs/design/readme/memory-narrow.svg" />
  <img src="docs/design/readme/memory.svg" width="100%" alt="Graphics memory by voice model. Piper and the bridge: none, they run on the processor. LuxTTS Turbo: about 0.5 GB. Qwen3-TTS 0.6B: about 2.2 GB. Qwen3-TTS 1.7B, which comes with the kit: about 4.2 GB." />
</picture>

<sub>Graphics memory by voice model, from the app's own list. Pick a model on the <strong>Models</strong> tab. Her voice leaves the card after 10 minutes of quiet; you can make that never, 5 or 30.</sub>

<details>
<summary><strong>Your own voice</strong></summary>

A GPT-SoVITS v2 Pro voice you trained, exported to ONNX, goes in `%USERPROFILE%\Koaxia voices\<name>\`. It shows on the **Models** tab as "Your voice" and speaks English, on the graphics card when it can and on the processor when it cannot. No such voice comes with the Alpha kit. How to export one: [docs/R6_SOVITS_ONNX.md](docs/R6_SOVITS_ONNX.md). A voice engine of your own: [docs/ADD_AN_ENGINE.md](docs/ADD_AN_ENGINE.md).

</details>

<details>
<summary><strong>Updates</strong></summary>

The app looks for a newer kit on [Releases](https://github.com/T-J-X/Koaxia-TTS/releases) when its window opens, every 30 minutes while you can see it, and when you ask. An update is about 35 MB and keeps your models. It downloads while you play and installs once WoW is closed. Pasting the install line again does the same.

Koaxia TTS is the new name of True Kafka TTS. An update moves an old install from `C:\Program Files\KafkaTTS` to `C:\Program Files\Koaxia TTS`. The voice is still called **Spoken Players Kafka**, so nothing changes in WoW.

No network on that PC? Get the kit files from [Releases](https://github.com/T-J-X/Koaxia-TTS/releases), not from Code, Download ZIP: that holds only the source.

</details>

<details>
<summary><strong>Uninstall</strong></summary>

Run `C:\Program Files\Koaxia TTS\Uninstall.cmd`. It stops the server, takes the voice out of Windows and removes the certificate the voice was signed with. These stay until you delete them: `%LOCALAPPDATA%\KafkaTTS`, `%LOCALAPPDATA%\KafkaKit` (the downloaded kit) and `%USERPROFILE%\Koaxia voices`.

</details>

<details>
<summary><strong>Privacy</strong></summary>

Speech is made on your PC. There is no account, and no chat leaves the PC. The network is used to look for updates (GitHub), to download the kit and models (GitHub, Hugging Face) and, if Windows lacks it, WebView2. `server.log` keeps recent chat lines on your disk.

</details>

<details>
<summary><strong>What is in the Alpha kit</strong></summary>

Alpha 0.13.8. The voice bridge (`kafka_sapi.dll`), the app and its TTS server (`Koaxia TTS.exe`) are Rust. Her voice (Qwen3-TTS), LuxTTS and Piper still run in a Python worker that the installer sets up and the server starts and stops. The installer signs the bridge, the app and its scripts with a certificate made on your PC, then deletes the key.

</details>

<details>
<summary><strong>The repository</strong></summary>

- `app/`: `Koaxia TTS.exe`. The window and tray (`app/shell`, `app/ui`), the server and installer logic (`app/core`), and the ONNX voice crates (`app/sovits`, `app/lux`).
- `bridge/`: `kafka_sapi.dll`, the 64-bit SAPI 5 voice WoW loads.
- `server/`: the Python model worker, Piper, and engines added by hand.
- `install/`: the installer scripts and the Setup Guide. `get-kafka.ps1`, the one-line installer, is at the root.
- `tools/`: the kit builder, the screenshot tools, and `tools/readme_art.py`, which draws this page's pictures.

Start with [AGENTS.md](AGENTS.md) and [docs/VERSIONING.md](docs/VERSIONING.md).

</details>

<img src="docs/design/readme/thread.svg" width="100%" alt="" />

<div align="center">
  <img src="install/assets/koaxia_mark.svg" width="38" height="38" alt="" />
  <br />
  <sub><strong>Koaxia TTS</strong> &middot; by <strong>TJX</strong> &middot; made on your own PC &middot; <a href="https://github.com/T-J-X/Koaxia-TTS/releases">Releases</a> &middot; <a href="https://github.com/T-J-X/Koaxia-TTS/issues">Issues</a></sub>
</div>

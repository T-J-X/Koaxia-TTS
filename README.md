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

### GPT-SoVITS v2 Pro · native ONNX voice engine

**[Alpha 0.14.1](https://github.com/T-J-X/Koaxia-TTS/releases/tag/kit-v0.14.1)** supports GPT-SoVITS v2 Pro voices through the native Rust ONNX engine. Bring your own compatible English voice export and select it in **Models**. It can run on a supported GPU or the CPU; a locally imported voice is not bundled with Alpha, and its weights stay on your PC. Qwen3-TTS and LuxTTS remain available in the Alpha architecture, with Piper as a fallback.

- **Your voice:** put the compatible ONNX export in `%USERPROFILE%\Koaxia voices\<name>\`.
- **Tuning:** set speech speed and sentence pause on the Models tab; saved settings apply to the next SoVITS line.
- **Engine details:** [GPT-SoVITS v2 Pro ONNX export and runtime](docs/R6_SOVITS_ONNX.md). See the separate Beta setup above for the native-only kit.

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

**Fallback deadlines, not a speed ranking.** If the selected voice worker has not returned audio within the supervisor's default 4.8-second watchdog, the supervisor can hand the line to Piper. If the SAPI bridge has still received no audio by its default 6-second deadline, it can use the Windows or Voicepack backup. These are time limits, not measured synthesis speeds. Piper may start much sooner; warm models, cold loading, cached speech, sentence length and available hardware all affect first-audio time.

The voice choices and fallback policy at a glance:

<picture>
  <source media="(max-width: 820px)" srcset="docs/design/readme/voices-narrow.svg" />
  <img src="docs/design/readme/voices.svg" width="100%" alt="Voice choices: GPT-SoVITS v2 Pro local compatible voice, native Rust and ONNX on GPU or CPU; Qwen3-TTS Alpha Python worker alternative on GPU; Piper CPU fallback at the 4.8-second watchdog and Windows or Voicepack backup at the 6-second bridge deadline. Loading, cache and hardware affect first audio; these are not engine speeds." />
</picture>

<sub>Select a compatible personal SoVITS voice or another supported model in <strong>Models</strong>. The 4.8 s and 6 s markers are default fallback deadlines, not comparative benchmarks.</sub>

<details>
<summary>How soon did GPT-SoVITS v2 Pro start speaking in the CPU test?</summary>

The [R6 comparison](docs/R6_SOVITS_ONNX.md#speed-and-memory) used the same
six lines and public base weights after warm-up on a Windows CI runner
with four AMD EPYC 7763 virtual CPUs.

| First audio | 8-bit GPT | Full precision |
| :--- | ---: | ---: |
| Five ordinary lines | 1.0–2.8 s | 1.3–4.1 s |
| Long opening | 5.0 s | 6.2 s |

Both long-line times exceeded the default 4.8 s fallback deadline.
The test ran without the game. It measured neither GPU performance
nor voice quality, and timings for a personal voice may differ.

</details>

## Under the hood

World of Warcraft → Spoken Players → 64-bit SAPI 5 → Rust voice bridge → Rust TTS server → the selected voice worker. For a compatible GPT-SoVITS v2 Pro voice, the worker is `Koaxia TTS.exe` itself (Rust and ONNX Runtime); Alpha can also launch the Python worker for Qwen3-TTS and LuxTTS. The diagram below shows the selected SoVITS or Qwen voice and the two fallback paths; it is not the complete current engine catalogue.

<picture>
  <source media="(max-width: 820px)" srcset="docs/design/readme/path-narrow.svg" />
  <img src="docs/design/readme/path.svg" width="100%" alt="Spoken Players sends chat through 64-bit SAPI 5 and the Rust voice bridge over a named pipe to the Rust TTS server. The selected voice can use GPT-SoVITS v2 Pro native Rust ONNX on GPU or CPU, or the Alpha Qwen3-TTS worker on GPU. Piper CPU fallback and Windows or Voicepack bridge backup have default 4.8-second and 6-second deadlines, respectively." />
</picture>

<picture>
  <source media="(max-width: 820px)" srcset="docs/design/readme/memory-narrow.svg" />
  <img src="docs/design/readme/memory.svg" width="100%" alt="Graphics memory by voice model. Piper and the bridge: none, they run on the processor. LuxTTS Turbo: about 0.5 GB. Qwen3-TTS 0.6B: about 2.2 GB. Qwen3-TTS 1.7B, which comes with the kit: about 4.2 GB." />
</picture>

<sub>Earlier catalogue estimates for the models shown, not measured SoVITS memory use. Actual memory depends on the voice, export, device and workload. Pick a model on the <strong>Models</strong> tab and use the app's idle-unload settings.</sub>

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

Alpha 0.14.1. The voice bridge (`kafka_sapi.dll`), the app and its TTS server (`Koaxia TTS.exe`) are Rust. The kit supports the native GPT-SoVITS v2 Pro ONNX voice worker; compatible personal voice exports are imported separately. Alpha retains its Python worker for Qwen3-TTS and LuxTTS and its processor-based Piper fallback. The installer signs the bridge, the app and its scripts with a certificate made on your PC, then deletes the key.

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

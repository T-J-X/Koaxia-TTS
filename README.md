<div align="center">

<img src="install/assets/koaxia_mark.svg" width="76" height="76" alt="Koaxia TTS" />

# Koaxia TTS

**Native Rust neural voice studio & Windows SAPI 5 bridge for World of Warcraft.**

[![Windows 10/11](https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-111827?style=flat-square&logo=windows&logoColor=38bdf8)](https://github.com/T-J-X/Koaxia-TTS/releases)
[![Rust + ONNX](https://img.shields.io/badge/Engine-Rust%20%2B%20ONNX-111827?style=flat-square&logo=rust&logoColor=f472b6)](https://github.com/T-J-X/Koaxia-TTS/releases)
[![100% Local](https://img.shields.io/badge/Privacy-100%25%20Local-111827?style=flat-square&color=111827&labelColor=111827)](https://github.com/T-J-X/Koaxia-TTS)
[![Releases](https://img.shields.io/github/v/release/T-J-X/Koaxia-TTS?include_prereleases&style=flat-square&label=Latest&color=c026d3&labelColor=111827)](https://github.com/T-J-X/Koaxia-TTS/releases)

[Install](#install) &middot; [Hear Kafka](#hear-kafka) &middot; [Inside the App](#inside-the-app) &middot; [Engines](#voice-engines) &middot; [In WoW](#in-world-of-warcraft) &middot; [Details](#details)

<br />

<img src="docs/design/shots/window-ready-voice.webp" width="100%" alt="Koaxia TTS Voice Studio" />

</div>

---

## Install

Koaxia TTS adds a signed 64-bit Windows SAPI 5 voice of **Kafka** (*Honkai: Star Rail*) for [Spoken Players - Chat TTS](https://www.curseforge.com/wow/addons/spoken-players-chat-tts) and WoW's built-in Text-to-Speech. Everything runs locally on your PC — no accounts, no cloud APIs, and no chat leaves your machine.

1. Install [Spoken Players - Chat TTS](https://www.curseforge.com/wow/addons/spoken-players-chat-tts) (and its optional [Voicepack](https://spokenplayers.sahnet.ee) first if you use it), then close World of Warcraft.
2. Open **PowerShell** and run:

```powershell
irm https://raw.githubusercontent.com/T-J-X/Koaxia-TTS/main/get-kafka.ps1 | iex
```

3. Click **Yes** at the Windows UAC prompt, enter your name if you want Kafka to greet you personally, and click **Install**.

> Need an offline install? Grab the latest kit from [Releases](https://github.com/T-J-X/Koaxia-TTS/releases) *(do not use Code &rarr; Download ZIP — that only contains source code)*.

### Hear Kafka

[Dungeon run](outputs/kafka_voice_lines/Kafka_03_dungeon_run.wav) &nbsp;&middot;&nbsp; [After a boss](outputs/kafka_voice_lines/Kafka_07_boss_was_brutal.wav) &nbsp;&middot;&nbsp; [Molten Core](outputs/kafka_voice_lines/Kafka_08_molten_core.wav) &nbsp;&middot;&nbsp; [GG everyone](outputs/kafka_voice_lines/Kafka_10_gg_everyone.wav)

---

## Inside the App

Koaxia TTS is a single native Rust desktop app and system tray companion.

<table>
  <tr>
    <td width="50%">
      <img src="docs/design/shots/window-ready-models.webp" width="100%" alt="Voice Model Swapper" /><br />
      <strong>Voice Model Swapper</strong> &mdash; Hot-swap engines with full VRAM offload, stability presets, and automatic idle rest.
    </td>
    <td width="50%">
      <img src="docs/design/shots/window-ready-wow.webp" width="100%" alt="World of Warcraft Setup" /><br />
      <strong>WoW Setup &amp; Lexicon</strong> &mdash; Detects your addon install, copies <code>/sp</code>, and edits custom pronunciations live.
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/design/shots/window-ready-health.webp" width="100%" alt="Bridge and Health Diagnostics" /><br />
      <strong>Bridge &amp; Health</strong> &mdash; Live 6-point SAPI verification, one-click <strong>Kafka Doctor</strong>, and <strong>Simulate WoW</strong>.
    </td>
    <td width="50%">
      <img src="docs/design/shots/installer-setup.webp" width="100%" alt="Koaxia TTS Installer" /><br />
      <strong>Native Installer</strong> &mdash; Self-signs the 64-bit Rust SAPI bridge per PC and ships ~35 MB in-place updates.
    </td>
  </tr>
</table>

---

## Voice Engines

Switch models anytime from the **Models** tab. Switching cleanly terminates the previous worker so zero VRAM is wasted.

| Engine | Runtime | VRAM | Speed | Best for |
| :--- | :--- | :---: | :---: | :--- |
| **GPT-SoVITS v2 Pro** | Native Rust ONNX (DirectML / CPU) | ~0.8–1.6 GB | Fast (GPU &amp; CPU) | Custom trained voices in `%USERPROFILE%\Koaxia voices` |
| **Qwen3-TTS 1.7B** *(default)* | CUDA (FP16 + CUDA Graphs) | ~4.2 GB | ~1.7x RT | Richest Kafka likeness and expressive delivery |
| **Qwen3-TTS 0.6B** | CUDA (FP16) | ~2.2 GB | ~1.7x RT | Same Qwen voice at half VRAM for 8 GB cards |
| **LuxTTS Turbo** | CUDA (4-step ZipVoice) | ~0.5 GB | 6–9x RT | Near-instant lines with minimal GPU footprint |
| **Piper CPU** *(automatic fallback)* | ONNX CPU | 0 GB | Instant | Speaks immediately while GPU models warm up or rest |

---

## In World of Warcraft

1. **Launch WoW** after installing *(WoW enumerates Windows SAPI voices only at startup)*.
2. Type `/sp` in chat and select **Spoken Players Kafka** for any player, channel, or yourself *(also available in WoW &rarr; Options &rarr; Accessibility &rarr; Text to Speech)*.
3. **Custom pronunciations:** open the **WoW** tab &rarr; **Edit lexicon**, add one entry per line (`YourName = how it sounds` or `brb = be right back`), and save — applies on the very next chat line.

---

## Details

<details>
<summary><strong>Requirements</strong></summary>

- **OS:** Windows 10 or 11 (64-bit)
- **GPU:** NVIDIA RTX 20-series or newer (~5 GB free VRAM for Qwen3-TTS 1.7B, or ~0.5–2.2 GB for lighter models). Native Rust GPT-SoVITS v2 Pro also runs on DirectX 12 GPUs (DirectML) and CPUs.
- **Disk:** ~29 GB free on `C:` during initial install (~13 GB kept once installed; downloaded kit in `%LOCALAPPDATA%\KafkaKit\kit` can be deleted afterward).
- **Download:** ~8 GB initial kit; subsequent updates are ~35 MB.
- **Game:** World of Warcraft (Retail, Classic, or Era) with [Spoken Players - Chat TTS](https://www.curseforge.com/wow/addons/spoken-players-chat-tts).

</details>

<details>
<summary><strong>Updates &amp; Release Channels</strong></summary>

Koaxia TTS checks [Releases](https://github.com/T-J-X/Koaxia-TTS/releases) automatically in the background and shows an update banner when a newer build is ready. You can also click the update button in the title bar or re-run the one-line PowerShell command anytime — existing installs automatically use the ~35 MB fast in-place update without re-downloading models.

Upgrading from older **True Kafka TTS** installs (Alpha 0.13.3 and earlier) automatically migrates `C:\Program Files\KafkaTTS` to `C:\Program Files\Koaxia TTS` and removes legacy shortcuts. The Windows SAPI voice remains **Spoken Players Kafka**, so WoW keeps working unchanged.

</details>

<details>
<summary><strong>Troubleshooting &amp; Kafka Doctor</strong></summary>

- Open the **Health** tab (or right-click the tray icon) and run **Kafka Doctor**. It checks all 6 SAPI requirements, verifies your per-PC code signature, detects Wine/registry issues, and saves `KafkaDoctor.txt` to your Desktop.
- Before sharing `KafkaDoctor.txt` in an [issue](https://github.com/T-J-X/Koaxia-TTS/issues), review and remove any lines you prefer to keep private (such as recent chat lines or PC name).
- If you install or update the Spoken Players Voicepack later, re-run the Koaxia TTS installer once so it restores the Kafka SAPI registration.

</details>

<details>
<summary><strong>Uninstall</strong></summary>

Open **Start &rarr; Koaxia TTS &rarr; Uninstall** (or run `C:\Program Files\Koaxia TTS\Uninstall.cmd`). This stops the server, unregisters the SAPI voice, removes the per-PC signing certificate and scheduled tasks, and deletes the install folder while preserving any custom user files.

</details>

<details>
<summary><strong>Architecture &amp; Development</strong></summary>

```text
World of Warcraft (Spoken Players)
  └─▶ 64-bit SAPI 5 COM Engine (bridge/kafka_sapi.dll, per-PC signed Rust)
        └─▶ Named Pipe / Localhost HTTP ──▶ Native Rust Supervisor (Koaxia TTS.exe --server)
              ├─▶ Native Rust ONNX Voice Worker (app/sovits — GPT-SoVITS v2 Pro)
              ├─▶ Python GPU Worker (Qwen3-TTS 1.7B / 0.6B, LuxTTS Turbo)
              └─▶ Piper CPU Fallback (en_US-kafka-medium.onnx — always ready)
```

- **App &amp; Core (`app/`):** Rust desktop UI (Tauri 2 + WebView2), native supervisor, named-pipe transport, installer, and `kafka_sovits` / `kafka_lux` ONNX engines.
- **SAPI Bridge (`bridge/`):** 64-bit Rust COM DLL (`kafka_sapi.dll`), zero Python/VRAM overhead.
- **Server (`server/`):** Streaming worker, lexicon &amp; text normalizer, phrase cache, and custom engine plugin loader (`docs/ADD_AN_ENGINE.md`).
- **Installer &amp; Tools (`install/`, `tools/`):** One-line bootstrapper (`get-kafka.ps1`), kit builder (`tools/kit.py`), ONNX exporters (`tools/export_sovits_onnx.py`), and commit hygiene checker (`tools/hygiene.py`).

See [AGENTS.md](AGENTS.md) and [docs/VERSIONING.md](docs/VERSIONING.md) for build commands, testing, and release rules.

</details>

---

<div align="center">
  <sub>Built by <strong>TJX</strong> &middot; 100% local on Windows &middot; <a href="https://github.com/T-J-X/Koaxia-TTS/releases">Releases</a> &middot; <a href="https://github.com/T-J-X/Koaxia-TTS/issues">Issues</a></sub>
</div>

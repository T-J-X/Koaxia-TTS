<div align="center">

<img src="docs/design/readme-hero.svg" width="100%" alt="Koaxia TTS by TJX — Native Rust neural voice studio and Windows SAPI 5 bridge for World of Warcraft" />

<br />

<a href="#quick-install"><img src="docs/design/nav-install.svg" height="36" alt="Quick Install" /></a>&nbsp;
<a href="#hear-kafka"><img src="docs/design/nav-hear.svg" height="36" alt="Hear Kafka" /></a>&nbsp;
<a href="#inside-the-studio"><img src="docs/design/nav-studio.svg" height="36" alt="Inside the Studio" /></a>&nbsp;
<a href="#speed--engines"><img src="docs/design/nav-speed.svg" height="36" alt="Speed &amp; Engines" /></a>&nbsp;
<a href="#under-the-hood"><img src="docs/design/nav-arch.svg" height="36" alt="Architecture" /></a>&nbsp;
<a href="#in-world-of-warcraft"><img src="docs/design/nav-wow.svg" height="36" alt="WoW Setup" /></a>&nbsp;
<a href="#details"><img src="docs/design/nav-details.svg" height="36" alt="Details" /></a>

<br />

<img src="docs/design/shots/window-ready-voice.webp" width="100%" alt="Koaxia TTS — Voice Studio" />

<sub>Real-time neural TTS for <strong>World of Warcraft</strong> (<a href="https://www.curseforge.com/wow/addons/spoken-players-chat-tts">Spoken Players</a> &amp; built-in WoW TTS). Runs 100% locally on Windows — no accounts, no cloud APIs, no chat ever leaves your PC.</sub>

</div>

---

## Quick Install

1. Install [Spoken Players - Chat TTS](https://www.curseforge.com/wow/addons/spoken-players-chat-tts) *(and its optional [Voicepack](https://spokenplayers.sahnet.ee) first if you use it)*, then close **World of Warcraft**.
2. Open **Windows PowerShell** and paste:

```powershell
irm https://raw.githubusercontent.com/T-J-X/Koaxia-TTS/main/get-kafka.ps1 | iex
```

3. Click **Yes** at the Windows UAC prompt, optionally enter your name so Kafka greets you personally, and click **Install**.

> **Already installed?** Re-running the same command — or clicking the update arrow inside Koaxia TTS — pulls only the ~35 MB fast update without re-downloading models.
>
> **Offline install?** Download the kit files from [Releases](https://github.com/T-J-X/Koaxia-TTS/releases) *(do not use Code &rarr; Download ZIP, which only contains source code)*.

---

## Hear Kafka

Real unedited output rendered locally by Koaxia TTS:

<table>
  <tr>
    <td align="center" width="25%">
      <a href="outputs/kafka_voice_lines/Kafka_03_dungeon_run.wav"><strong>▶ Dungeon Run</strong></a><br />
      <sub><em>Party chat &amp; banter</em></sub>
    </td>
    <td align="center" width="25%">
      <a href="outputs/kafka_voice_lines/Kafka_07_boss_was_brutal.wav"><strong>▶ After a Boss</strong></a><br />
      <sub><em>Expressive delivery</em></sub>
    </td>
    <td align="center" width="25%">
      <a href="outputs/kafka_voice_lines/Kafka_08_molten_core.wav"><strong>▶ Molten Core</strong></a><br />
      <sub><em>Raid callout &amp; pacing</em></sub>
    </td>
    <td align="center" width="25%">
      <a href="outputs/kafka_voice_lines/Kafka_10_gg_everyone.wav"><strong>▶ GG Everyone</strong></a><br />
      <sub><em>Short snappy chat</em></sub>
    </td>
  </tr>
</table>

---

## Inside the Studio

<table>
  <tr>
    <td width="50%">
      <img src="docs/design/shots/window-voice-penthouse.webp" width="100%" alt="Voice Studio — Penthouse scene" />
      <br /><strong>Voice Studio &amp; Scenes</strong> — Test live raid callouts, customize your greeting, and switch bespoke hero scenes with interactive silk threads.
    </td>
    <td width="50%">
      <img src="docs/design/shots/window-ready-models.webp" width="100%" alt="Model Swapper and VRAM Guard" />
      <br /><strong>Hot-Swap Models &amp; VRAM Guard</strong> — Switch between Qwen3-TTS, LuxTTS Turbo, and your own ONNX voices; auto-parks VRAM when idle.
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/design/shots/window-ready-wow.webp" width="100%" alt="World of Warcraft integration and lexicon" />
      <br /><strong>WoW &amp; Custom Lexicon</strong> — Live Spoken Players status plus instant pronunciation overrides (<code>YourName = how it sounds</code>).
    </td>
    <td width="50%">
      <img src="docs/design/shots/window-ready-health.webp" width="100%" alt="Health diagnostics and Kafka Doctor" />
      <br /><strong>Health &amp; Kafka Doctor</strong> — One-click diagnostics for SAPI 5 registration, per-PC code signing, named pipe health, and live logs.
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/design/shots/window-voices.webp" width="100%" alt="Voices switcher" />
      <br /><strong>Voice Switcher &amp; Custom Voices</strong> — Built for Kafka today, with drop-in support for your own trained GPT-SoVITS v2 Pro voices.
    </td>
    <td width="50%">
      <img src="docs/design/shots/installer-setup.webp" width="100%" alt="Native Koaxia TTS Setup Installer" />
      <br /><strong>Native Setup &amp; Clean Updates</strong> — Hardware-aware installer with SHA-256 verification, fast in-place updates, and spotless uninstall.
    </td>
  </tr>
</table>

---

## Speed &amp; Engines

<div align="center">
  <img src="docs/design/readme-benchmarks.svg" width="100%" alt="Koaxia TTS Engine Speed and Memory Comparison" />
</div>

<br />

| Engine | Runtime | Footprint | Speed | Best For |
| :--- | :--- | :--- | :--- | :--- |
| **GPT-SoVITS v2 Pro** *(native Rust)* | ONNX DirectML GPU / CPU `int8` | `< 1 GB` VRAM · `755 MB` RAM | **~5–12x RT** GPU · **3.7x RT** CPU | Ultra-fast native Rust inference, custom voices, zero Python |
| **LuxTTS Turbo** | 4-step ZipVoice (CUDA / ONNX) | ~0.5 GB VRAM | **6–9x RT** *(~300 ms first audio)* | Near-instant raid lines with minimal GPU overhead |
| **Qwen3-TTS 1.7B** *(bundled default)* | CUDA FP16 | ~4.2 GB VRAM | **0.9–1.7x RT** | Richest Kafka likeness and emotional expression |
| **Qwen3-TTS 0.6B** | CUDA FP16 | ~2.2 GB VRAM | **~1.7x RT** | Same Qwen voice at half VRAM for 8 GB cards |
| **Piper CPU** *(automatic fallback)* | ONNX CPU | 0 GB VRAM | **Instant** (~30x RT) | Speaks immediately while GPU models warm up or rest |

---

## Under the Hood

<div align="center">
  <img src="docs/design/readme-architecture.svg" width="100%" alt="Koaxia TTS Signal Flow Architecture" />
</div>

- **Zero-overhead SAPI 5 bridge (`bridge/`):** A per-PC Authenticode-signed 64-bit Rust COM DLL (`kafka_sapi.dll`) loaded directly by WoW — zero Python, zero VRAM, and `< 0.5 ms` transport over a per-user Windows named pipe.
- **Native Rust supervisor &amp; desktop studio (`app/`):** Single Tauri 2 + WebView2 executable (`Koaxia TTS.exe`) managing the server, phrase cache, WoW text normalizer, lexicon, model swaps, and native ONNX voice worker (`kafka_sovits` / `kafka_lux`).
- **True clean exit &amp; idle VRAM parking:** Unloads GPU weights automatically after idle timeout so WoW keeps full VRAM, and quitting the app shuts down every server and worker process cleanly.
- **Extensible engine plugins (`server/engines/`):** Drop in custom TTS backends without touching the SAPI bridge — see [docs/ADD_AN_ENGINE.md](docs/ADD_AN_ENGINE.md).

---

## In World of Warcraft

1. **Launch World of Warcraft** after installing *(WoW reads the Windows SAPI voice list only at startup)*.
2. Type `/sp` in chat and pick **Spoken Players Kafka** for any player, channel, or yourself *(also works in WoW &rarr; Options &rarr; Accessibility &rarr; Text to Speech)*.
3. **Fix any tricky guildie names or slang:** open the **WoW** tab &rarr; **Edit lexicon**, add one entry per line (`brb = be right back`), and save — applies on the very next chat message.

---

## Details

<details>
<summary><strong>System Requirements</strong></summary>

- **OS:** Windows 10 or 11 (64-bit)
- **GPU:** NVIDIA RTX 20-series or newer (~5 GB free VRAM for Qwen3-TTS 1.7B, or ~0.5–2.2 GB for lighter models). Native Rust **GPT-SoVITS v2 Pro** also runs on any DirectX 12 GPU (DirectML) or CPU alone.
- **Disk:** ~29 GB free on `C:` during initial install (~13 GB kept once installed; the downloaded kit in `%LOCALAPPDATA%\KafkaKit\kit` can be deleted afterward).
- **Download:** ~8 GB initial kit; subsequent updates are ~35 MB.
- **Game:** World of Warcraft (Retail, Classic, or Era) with [Spoken Players - Chat TTS](https://www.curseforge.com/wow/addons/spoken-players-chat-tts).

</details>

<details>
<summary><strong>Updates, Channels &amp; Upgrading from True Kafka TTS</strong></summary>

Koaxia TTS checks [Releases](https://github.com/T-J-X/Koaxia-TTS/releases) automatically in the background and notifies you in the title bar when a newer build is ready. Clicking update — or re-running the one-line PowerShell command — applies a verified ~35 MB fast update without re-downloading models.

Upgrading from older **True Kafka TTS** installs (Alpha 0.13.3 and earlier) automatically migrates `C:\Program Files\KafkaTTS` to `C:\Program Files\Koaxia TTS` and cleans up legacy shortcuts. The Windows SAPI voice name stays **Spoken Players Kafka**, so WoW settings keep working untouched.

</details>

<details>
<summary><strong>Troubleshooting &amp; Kafka Doctor</strong></summary>

- Open the **Health** tab (or right-click the tray icon) and click **Kafka Doctor**. It verifies all 6 SAPI 5 requirements, checks your per-PC DLL signature, inspects the named pipe, and saves `KafkaDoctor.txt` to your Desktop.
- Before posting `KafkaDoctor.txt` in an [issue](https://github.com/T-J-X/Koaxia-TTS/issues), remove any lines you prefer to keep private.
- If you install or update the Spoken Players Voicepack later, re-run the Koaxia TTS installer once to restore Kafka's SAPI registration.

</details>

<details>
<summary><strong>Uninstall</strong></summary>

Run **Start &rarr; Koaxia TTS &rarr; Uninstall** (or `C:\Program Files\Koaxia TTS\Uninstall.cmd`). It stops all server/worker processes, unregisters the SAPI voice, removes the per-PC signing certificate and scheduled tasks, and deletes the install folder while preserving your custom voice folders.

</details>

<details>
<summary><strong>Repository Layout &amp; Development</strong></summary>

- `app/` — Rust workspace: desktop studio (`app/shell`), core server/installer/supervisor (`app/core`), native ONNX GPT-SoVITS v2 Pro (`app/sovits`), and LuxTTS (`app/lux`).
- `bridge/` — Signed 64-bit Rust SAPI 5 COM DLL (`kafka_sapi.dll`).
- `server/` — Streaming TTS worker, lexicon &amp; text normalizer, phrase cache, and custom engine loader.
- `install/` — Bootstrapper (`get-kafka.ps1`), installer/uninstaller scripts, and UI screens.
- `tools/` — Kit packager (`tools/kit.py`), ONNX exporters (`tools/export_sovits_onnx.py`), and commit hygiene verifier (`tools/hygiene.py`).

See [AGENTS.md](AGENTS.md), [docs/VERSIONING.md](docs/VERSIONING.md), and [docs/R6_SOVITS_ONNX.md](docs/R6_SOVITS_ONNX.md) for architecture notes, build commands, and release rules.

</details>

---

<div align="center">
  <img src="install/assets/koaxia_mark.svg" width="38" height="38" alt="Koaxia TTS" />
  <br />
  <sub><strong>Koaxia TTS</strong> · Built by <strong>TJX</strong> · 100% local on Windows · <a href="https://github.com/T-J-X/Koaxia-TTS/releases">Releases</a> &middot; <a href="https://github.com/T-J-X/Koaxia-TTS/issues">Issues</a></sub>
</div>

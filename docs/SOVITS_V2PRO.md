# GPT-SoVITS v2 Pro in Koaxia TTS: the recipe

The owner asked on 2026-12-15 for one place with every decision for bringing GPT-SoVITS v2 Pro into the kit. This
is it. Each item is a decision with a one-line reason. How engines work in general is in
[ADD_AN_ENGINE.md](ADD_AN_ENGINE.md); the code and the `engine.json` this recipe uses are its worked example
([Worked example: GPT-SoVITS v2 Pro](ADD_AN_ENGINE.md#worked-example-gpt-sovits-v2-pro)), which CI runs as written.

Paths below are placeholders: `<GPT-SoVITS>` is your GPT-SoVITS install, `<kit>` is the Koaxia TTS folder.

From Alpha 0.13.5 an update keeps the engine folder (kits 0.13.0 to 0.13.4 deleted it). Keep a copy outside `<kit>`
all the same: uninstalling removes it ([Updates and your engine](ADD_AN_ENGINE.md#updates-and-your-engine)).

## 1. How it runs

| Decision | Why |
|---|---|
| GPT-SoVITS keeps running as its own `api_v2.py` server on `127.0.0.1:9880`, and the engine forwards each sentence to `POST /tts`. | Its Python, PyTorch and packages stay its own; nothing of it goes into the kit or its worker. |
| Start it with your config: `python api_v2.py -a 127.0.0.1 -p 9880 -c GPT_SoVITS/configs/tts_infer.yaml`. | `127.0.0.1` keeps it off your network; the config is where your choices persist (section 4). |
| The engine folder is `<kit>\server\engines\sovits\` with `engine.json`, `sovits_backend.py` and `lexicon.txt`, copied from the worked example. | It is tested in CI as written, so it starts from code that works. |
| When R6 (PR #83) lands, switch to its in-process Rust engine and retire the proxy. | One process fewer to start, and no open local port (section 9). |

## 2. `engine.json`

| Key | Decision | Why |
|---|---|---|
| `"prosody"` | `"plain"` | The voice is trained on Kafka; the zero-shot clone's slow-down, longer pauses and treble lift would only make it worse. |
| `"text_rules"` | `["initials", "plain_punctuation", "split_at_periods"]` | From the trial: GPT-SoVITS reads commas and periods best, says initials cleanly only when spaced ("L G D,"), and starts sooner on one sentence at a time. |
| `"lexicon"` | `"lexicon.txt"` in the engine folder | For words only GPT-SoVITS gets wrong (section 6). |
| `"weights"`, `"required_files"` | `"."` and `["sovits_backend.py"]` | The model lives in the GPT-SoVITS server, so the card only needs the backend file to say **Use model**. |
| `"size_gb"`, `"vram_gb"` | `0` | The kit holds neither: GPT-SoVITS does. Write its real numbers in `"tagline"` once measured if you want them on the card. |
| `"enabled"` | `true` | The server lists only enabled engines. |

Idle unload: leave it **off** (the default for an engine). The worker holds no model for this engine, so unloading
it frees nothing; the VRAM is GPT-SoVITS's, and **Free VRAM now** in the Models tab cannot reach it. Stop the
GPT-SoVITS server to free it.

When `:9880` is down: the engine fails to load, `/health` (and the Health tab) says why, and Kafka's Piper voice
says every line meanwhile. The worker tries to load again later, after a wait that grows with each failed try (up
to 10 minutes), so starting GPT-SoVITS brings the engine back without touching the app; **Restart** in the window
is quicker. A single `/tts` error (a wrong reference path, say) hands that one line to Piper. Both are written in full
to `qwen.log` (the model worker's log, whatever the engine) and `server.log`.

## 3. `/tts` settings

These are the `SETTINGS` in the worked example's `sovits_backend.py`.

| Setting | Decision | Why |
|---|---|---|
| `text_lang`, `prompt_lang` | `"en"` | The lines and the references are English. |
| `text_split_method` | `"cut4"` | It splits at "."; `"cut3"` splits only at the Chinese full stop, so English would never be split. |
| `speed_factor` | `0.95` | What worked in the owner's trial: a touch under the model's own pace. |
| `fragment_interval` | `0.3` | The pause between the pieces GPT-SoVITS splits a line into; what worked in the trial. |
| `top_k`, `top_p`, `temperature` | `15`, `0.85`, `0.85` | What worked in the trial; lower values make the delivery steadier, higher more varied. |
| `repetition_penalty` | `1.35` | What worked in the trial; it discourages repeated sounds. |
| `parallel_infer` | `false` | The worker sends one sentence at a time anyway; this is the setting the trial used. |
| `media_type`, `streaming_mode` | `"wav"`, `false` | The backend reads one WAV per sentence; the worker already streams sentence by sentence (section 7). |
| Precision | FP16 on the RTX: `is_half: true` in the config (section 4) | Half the VRAM, and faster on an RTX card. |

## 4. Checkpoints

| Decision | Why |
|---|---|
| Prefer a less-trained GPT checkpoint (around epoch 10 rather than 15, say) if the later one sounds stiff or repeats itself. | The GPT model sets the delivery, and the last epochs tend to overfit the training lines. |
| Keep the SoVITS checkpoint whose timbre you like best, whatever its epoch. | The SoVITS model sets the timbre, which is what you choose it for. |
| Try epochs live with `GET /set_gpt_weights?weights_path=<GPT-SoVITS>\GPT_weights_v2Pro\<name>.ckpt` and `GET /set_sovits_weights?weights_path=<GPT-SoVITS>\SoVITS_weights_v2Pro\<name>.pth`. | No restart: the next line uses the new weights. |
| Make the choice persist in the config: `t2s_weights_path` and `vits_weights_path` under the config's `custom` section (with `version: v2Pro`, `device: cuda`, `is_half: true`). | A weights switch over HTTP is for trying; the config is what the server loads when it starts again. |

## 5. References

| Decision | Why |
|---|---|
| The primary reference (`ref_audio_path`) is a clip of about 5 to 6 s at a natural pace, with its **exact** transcript in `prompt_text`. | The primary sets the cadence and the pauses, and a wrong transcript throws off the alignment. |
| Avoid a slow or breathy primary. | Its pace and breath come through in every line. |
| Add ten to fifteen other clips of the voice as `aux_ref_audio_paths`: ones that sound like the speaker's normal range, lively ones too, and not two or three calm ones. | They set the timbre, and with it how lively the voice is (below). GPT-SoVITS uses their mean, so their order barely matters. |
| Set them in `PRIMARY_REF`, `PRIMARY_TEXT` and `AUX_REFS` at the top of `sovits_backend.py`; left as `None`, the engine uses Kafka's clip from `<kit>\refs\` that every engine is given. | One place to change them, next to the settings. |
| Give paths the GPT-SoVITS server can read on this PC. | It opens the files itself; the kit only sends their paths. |

**The clips that set the timbre also set how lively the voice is.** Measured on 25 December with a trained voice, on a
processor: the same spoken tokens, and only the timbre clips changed. Not heard.

| Timbre from | Pitch range | Likeness | Brightness |
|---|---|---|---|
| Five calm clips | 5.4 semitones | 0.889 | -13.0 dB |
| Thirteen of the speaker's normal clips | 7.7 semitones | 0.905 | -12.3 dB |
| The speaker's own recordings, to compare with | 8.1 semitones | 0.901 | -11.3 dB |

It holds with a second seed (5.1 against 7.6 semitones), and on eight lines the speaker never said (5.3 against 7.6). On
those eight the likeness went down a little, from 0.884 to 0.874.

Pitch range is how far the voice goes up and down in a line. Likeness is the speaker model's score against the speaker's
other recordings. Brightness is the energy from 4 to 11 kHz against that from 0.3 to 3 kHz, as in `R6_SOVITS_ONNX.md`.

## 6. Text: what the shared lexicon does and what the engine's own does

| Decision | Why |
|---|---|
| Names, chat shorthand ("brb", "ty") and fixes every voice needs go in `<kit>\server\lexicon.txt`. | It applies once, in the TTS server, to every voice: GPT-SoVITS, Qwen3-TTS, LuxTTS and Piper say the same words. |
| WoW markup (item links, colour codes, raid markers), emoticons, links and repeated letters need nothing from you. | The TTS server strips or rewrites them before any voice sees the line. |
| Punctuation, initials and sentence splitting are the engine's `text_rules` (section 2), not lexicon lines. | They are rules, not words; they apply to GPT-SoVITS only. |
| Only words GPT-SoVITS alone gets wrong go in the engine's `lexicon.txt`: compound words it runs together (`breakroom = break room`) and the like. | The other voices say those right, so the shared lexicon should not change them. |
| Edits to either lexicon apply from the next line; no restart. | Both files are read again when they change. |

## 7. Output and timing

| Decision | Why |
|---|---|
| The backend resamples GPT-SoVITS's 32 kHz to the TTS server's 24 kHz and pads to whole 80 ms frames. | That is what the worker and the bridge take. |
| Speech streams one sentence at a time: `split_at_periods` in the worker, `cut4` in GPT-SoVITS. | GPT-SoVITS returns a sentence whole, so the first audio comes once the first sentence is done; shorter sentences start sooner. |
| Expect the first audio of a line after the first sentence has been made; measure it as `first_audio_ms` in `qwen.log` (take the middle of a few lines) and its speed in `/health`. | Numbers depend on the GPU and on WoW running; measured beats guessed. |
| Keep the first sentence's time under 4.8 s. | After 4.8 s without audio the TTS server gives the line to Piper, and the bridge gives up at 6 s. |

## 8. BERT is not needed for English

| Decision | Why |
|---|---|
| Do not count on the Chinese RoBERTa (BERT) model for English lines; skip loading it wherever the loader allows. | Upstream feeds zeros instead of BERT features for English, so for English-only lines it costs VRAM and load time and changes nothing. |
| R6 (PR #83) skips it entirely. | Its plan does without it for English. |

## 9. Security

| Decision | Why |
|---|---|
| Run `api_v2.py` on `127.0.0.1` only, never `0.0.0.0`. | Port 9880 answers any program on this PC, as the TTS server's port 41729 does today; on the network it would answer anyone. |
| Treat the proxy as the stopgap: R6 (PR #83) moves the engine into the app, in Rust, with no port. | Nothing else on the PC can then reach the model. |

## Checklist

1. Start `api_v2.py` on `127.0.0.1:9880` with `-c` your config (FP16, your GPT and SoVITS epochs).
2. Copy the worked example's three files into `<kit>\server\engines\sovits\` (Windows asks for administrator
   rights); set `PRIMARY_REF`, `PRIMARY_TEXT` and `AUX_REFS`. Keep a copy of the folder outside `<kit>`.
3. Restart the TTS server (**Restart** at the bottom left of the window, or **Restart TTS server** in the tray menu).
4. Models tab: **Use model** on GPT-SoVITS v2 Pro. Health tab: it names the engine once loaded.
5. Say a few lines (**Test Kafka Voice**, or the Voice tab); read `first_audio_ms` in `qwen.log`.
6. Stop the GPT-SoVITS server and say a line: Piper says it. Start it again and press **Restart**: GPT-SoVITS is
   back.

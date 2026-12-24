# Add a voice engine yourself

This is how to add a new voice engine (for example GPT-SoVITS v2 Pro) to Koaxia TTS by hand, from the repo,
with no change to the app's window. The owner decided on 2026-12-14 that SoVITS joins this way
(`docs/PHASE2_DECISIONS.md`).

An engine is one folder under `server/engines/`. The server lists it in `GET /models` beside Qwen3-TTS and
LuxTTS, so the **Models** tab shows it as a card you can pick and the **Health** tab names it once it is loaded.
Both supervisors (the Python one, and the Rust one you get with `ServerEngine` set to `rust`) read the same folders,
and both start the same Python model worker (`server/kafka_server.py --worker`), so one engine folder works with
either.

The worked example is `server/engines/tone/`: a stand-in engine that hums a tone instead of speaking. It ships
turned off. CI turns it on to prove every step below (`server/tests/test_engines.py`,
`app/core/tests/stand_in_engine.rs`). Copy it to start.

## Updates and your engine

**From Alpha 0.13.5, an install or update keeps everything in `server\engines`.** Kits 0.13.0 to 0.13.4 deleted it, with
no backup. The update from one of those to 0.13.5 keeps it already, because it runs the new kit's installer.

- Keep a copy of your engine's folder outside the install folder all the same, in Documents for example. From Alpha
  0.13.6 **Uninstall.cmd** leaves your engine where it is; in earlier kits it goes with the install folder.
- Keep the weights outside the install folder too, and give `"weights"` in `engine.json` their full path.
- An engine's code runs with the TTS server. So if other people on the PC could change the install folder, the installer
  keeps the engine but turns it off, by renaming its `engine.json` to `engine.json.off`, and says so at the end. Look
  through its files, name the file `engine.json` again (as administrator), and press **Restart** in Koaxia TTS.
- The move from `C:\Program Files\KafkaTTS` takes your engines along. One that cannot move stays whole in the old
  folder, and the install log (`C:\ProgramData\KafkaTTS\install-live.log`) says why. If an `engine.json` gives a full
  path into the old folder, the log says which one: change it there.
- An engine the server cannot find is not an error: its card is missing from the Models tab and Kafka speaks with
  Qwen3-TTS 1.7B. The server remembers your pick, so the engine comes back once its folder does.

## How it fits together

```
Models tab  --POST /model {"id": "sovits"}-->  supervisor (Python or Rust)
                                                 | reads server/engines/sovits/engine.json
                                                 | restarts the model worker with
                                                 |   --backend sovits --checkpoint <the engine's "weights" folder>
                                                 v
                                               model worker (kafka_server.py --worker, its own process)
                                                 | imports server/engines/sovits/<module>.py
                                                 | with the engine's "paths" first on sys.path
                                                 v
                                               your Backend subclass: load(), say(), release()
```

While your engine loads, or if it fails, Kafka's Piper voice speaks, then the Windows voice, exactly as for Qwen3-TTS
and LuxTTS. Nothing else changes: the bridge, the HTTP API and the request guard stay as they are.

## Step 1. Write a `Backend` subclass

Make `server/engines/<id>/<module>.py` with a subclass of `kafkatts.backends.Backend`. Read these as you go:
`ToneBackend` in `server/engines/tone/tone_backend.py` (the smallest one), `LuxTTSBackend` in
`server/kafkatts/luxtts.py` and `QwenBackend` in `server/kafkatts/backends.py` (real models).

What each part does:

| Part | What to do |
|---|---|
| `name = "..."` | A short name. `/health` reports it as `backend`; the Health tab shows it. |
| `__init__(self, checkpoint, ref_audio=None, ref_text=None, device="cuda:0", seed=1234)` | Call `super().__init__()` first. Keep the arguments; load nothing yet. `checkpoint` is the engine's `weights` folder. `ref_audio` is Kafka's clip (`refs/kafka_ref_clean.wav`, 9.5 s) and `ref_text` its transcript as text. The 4.75 s `refs/kafka_ref_short.wav` with `refs/kafka_ref_short.txt` is there too, if your model wants a shorter clip (see how `short_reference` in `luxtts.py` swaps it in). |
| `load(self)` | Load the weights onto `device` and prepare the reference clip once. Raise an exception if anything is wrong: the worker reports it in `/health` and Piper keeps speaking. |
| `warm_up(self)` (optional) | One short line so the first real line is fast. |
| `say(self, text, emit, playback=1.0, banked_s=0.0, alive=None, max_wait_s=None)` | One sentence. Call `emit(chunk)` with 24 kHz mono `float32` numpy arrays as audio becomes ready; each chunk a whole number of 80 ms frames (1920 samples, `kafkatts.pacing.SAMPLES_PER_FRAME`). If your model makes another rate, resample to 24 kHz first. Check `alive()` between chunks and raise `kafkatts.pacing.Cancelled` when it is false. Call `self.speed.add(frames, seconds)` and return `{"frames": ..., "first_audio_ms": ..., "stopped": True, "speed": ...}` as `ToneBackend.say` does. |
| `release(self)` | Free everything `load()` took: delete the model, then `gc.collect()` and `torch.cuda.empty_cache()` if you use PyTorch. The worker calls it on an idle unload and after a failed load. |

VRAM: the app measures it from outside (the **VRAM** meter in the Models tab, from Windows' counters), so the
backend reports nothing itself. What you must do is free it in `release()`.

The text `say()` gets is already cleaned: the supervisor strips WoW's markup and applies `server/lexicon.txt` (the
player's pronunciation rules) once, for every voice, so your engine says names and chat shorthand as Qwen3-TTS,
LuxTTS and Piper do. If your model reads some text better another way, ask for that in `engine.json` (Step 3:
`text_rules` and `lexicon`) instead of changing the text in `say()`: those rules come on top of `lexicon.txt`, for
your engine only, and the worker caches the line as your engine said it.

What the worker does with your audio, as it does for LuxTTS (`kafkatts/httpd.py`, `kafkatts/prosody.py`): it
splits the line into sentences and calls `say()` once for each; it stretches the audio to SAPI's rate; and,
because the worker is given Kafka's clip, it applies the zero-shot clone's shaping: sentences of 40 characters or
more slowed to 0.88, pauses at commas and sentence ends lengthened, and a +6 dB high shelf above 9 kHz. A voice
trained on Kafka usually does not want that shaping: `"prosody": "plain"` in `engine.json` turns it off (Step 3).
Lines said before are cached on disk; editing your `.py` or changing a file in `required_files` clears your
engine's cached lines. The idle unload (freeing VRAM after some minutes without a line) is off for an engine
unless the player picks a time in the Models tab.

Hold `self.lock` for the whole of `say()` (as `LuxTTSBackend` and `ToneBackend` do): the worker serves requests on
several threads, and the lock keeps two lines, or a line and an unload, from running on the model at once.

## Step 2. Keep its packages in its own folder

An engine usually needs Python packages that Qwen3-TTS or LuxTTS must not see (another `transformers`, say). Put
them in the engine's own folder, never in the kit's Python. The install folder is under Program Files, so open the
terminal with **Run as administrator** (editing files there needs it too):

```
cd "C:\Program Files\Koaxia TTS\server\engines\sovits"      (or wherever your server folder is)
..\..\..\python\python.exe -m pip install --target deps <its packages>
```

and list the folder in `engine.json` as `"paths": ["deps"]` (only folders inside the engine's own folder: with any
other path the whole `engine.json` is skipped). The worker puts those folders first on `sys.path` only
in the process that runs your engine: each model gets a worker process of its own, so Qwen3-TTS and LuxTTS never
load them. Do not install PyTorch a second time into `deps` if the kit's PyTorch (CUDA 12.8) works for your model:
it is several GB, and two CUDA runtimes in one process do not mix.

## Step 3. Register it: `engine.json`

Make `server/engines/<id>/engine.json`. Copy `server/engines/tone/engine.json` and change it:

```json
{
  "id": "sovits",
  "name": "GPT-SoVITS v2 Pro",
  "badge": "SOVITS",
  "tagline": "One line about it for the card.",
  "size_gb": 0,
  "vram_gb": 0,
  "speed_hint": "",
  "module": "sovits_backend",
  "class": "SovitsBackend",
  "weights": "C:\\path\\to\\its\\weights",
  "required_files": ["the files that prove the weights are there"],
  "paths": ["deps"],
  "text_rules": ["initials", "plain_punctuation", "split_at_periods"],
  "lexicon": "lexicon.txt",
  "prosody": "plain",
  "enabled": true
}
```

- `id`: lower case letters, digits, `-` and `_`. It is the model id in `GET /models` and the worker's `--backend`.
  Not `qwen`, `luxtts`, `qwen-1.7b`, `qwen-0.6b`, `sovits-v2pro`, `stub`, `piper` or `hf`.
- `module` and `class`: the `.py` file in this folder (without `.py`) and your `Backend` subclass in it.
- `weights`: the model's folder, absolute or relative to this folder (`"."` is this folder). The worker gets it as
  `checkpoint`. The card says **Use model** only when every file in `required_files` is in it. Nothing is
  downloaded for an engine: put the files there yourself. The tab never offers to remove it either.
- `size_gb`, `vram_gb`, `speed_hint`: what the card shows. Write what you measured (Step 6), not a guess.
- `text_rules` (optional): extra text rules for this engine, applied after `server/lexicon.txt` (which every engine
  gets) and in this order whatever order you list them in:
  - `initials`: a word of 2 to 6 capitals is spelled out with a comma after it ("LGD" becomes "L G D,"). Roman
    numerals ("III", "XIV") and possessives ("LGD's") stay as they are.
  - `plain_punctuation`: commas and periods only. "!", "?" and "..." become ".", colons, semicolons and dashes
    become "," (not inside numbers such as "3:30"), and quotes and brackets go.
  - `split_at_periods`: every sentence is said on its own (short ones are not joined to their neighbour).
- `lexicon` (optional): a lexicon file of this engine's own in its folder, in `lexicon.txt`'s format
  (`breakroom = break room`), applied after the shared one, for this engine only. Edits apply from the next line.
- `prosody` (optional): `"clone"` (the default) gives the zero-shot clone's pacing and air; `"plain"` leaves the
  audio as your engine makes it, for a voice trained on Kafka.
- `enabled`: the server lists the engine only when this is `true`. (CI turns the stand-in on with the environment
  variable `KAFKA_TTS_ENABLE_ENGINES=tone` instead.)

A broken `engine.json` is skipped with a line in `server.log` (`engine ... skipped: <why>`); it never stops the
server. Restart the server after adding or changing one (**Restart** at the bottom left of the Koaxia TTS window, or
**Restart TTS server** in the tray menu).

There is no list to edit anywhere else: `GET /models` lists every enabled engine after the curated models, and the
Models and Health tabs draw whatever it lists.

## Step 4. Pick it and listen

1. Open Koaxia TTS, go to **Models**. Your engine has a card. If it says **Download** instead of **Use model**, a
   file in `required_files` is missing from `weights`.
2. Press **Use model**. The worker restarts on your engine; Piper speaks meanwhile.
3. Choose **Test voice** in the tray menu (or run `Test Kafka Voice.cmd` in the kit), or type a line in the **Voice**
   tab. The **Health** tab names your engine (its `name`) once it is loaded.
4. If it does not speak, read `%LOCALAPPDATA%\KafkaTTS\qwen.log` (the model worker's log, whatever the engine)
   and `server.log`: an exception in `load()` or `say()` is written there in full.

You can also run the worker on its own, without the app, to see its errors directly:

```
python\python.exe server\kafka_server.py --worker --backend sovits --checkpoint "C:\path\to\its\weights" ^
    --ref-audio refs\kafka_ref_clean.wav --ref-text refs\kafka_ref_clean.txt --port 41730 --verbose
```

## Step 5. Check its licence

Read the engine's `LICENSE` file and the licences of the packages it installs into `deps` and of its weights.

- MIT, BSD or Apache-2.0: fine as an engine folder.
- GPL (any version): it may run only in its own process, never linked into `Koaxia TTS.exe`. An engine
  always runs in the model worker, a Python process of its own, so that already holds, as it does for Piper and
  espeak-ng. Do not port GPL code into `app/`.
- Weights often have a licence of their own (non-commercial, or no licence at all): note it on the card's tagline
  if it limits anything.

## Step 6. Measure it (do not guess)

Measure on the PC Kafka runs on, with WoW running if you want the numbers you will live with.

- **VRAM**: the **VRAM** meter in the Models tab, after **Free VRAM now** and again once your engine is loaded and
  has said a line. The difference is the engine's. (Or `nvidia-smi` in a terminal, the worker's `python.exe` row.)
  Put it in `vram_gb`.
- **First audio**: `qwen.log` has one line per sentence with its timings (`first_audio_ms`). Say a few lines and
  take the middle value.
- **Speed**: `/health` reports `speed` (seconds of audio per second of work, so above 1 is faster than real
  time). Put it in `speed_hint` as, for example, `"2x RT"`.
- **Size**: the size of the `weights` folder plus `deps`, in `size_gb`.

## GPT-SoVITS v2 Pro: what goes where

The owner has GPT-SoVITS v2 Pro running on their PC already. The quickest way in is the worked example below:
GPT-SoVITS keeps running as its own server and the engine forwards each line to it. To run it inside Kafka's
worker instead:

| What | Where |
|---|---|
| The GPT-SoVITS code (the repo's Python package) | `server/engines/sovits/deps/`. To use an existing checkout instead, add its folder to `sys.path` at the top of `sovits_backend.py`: `"paths"` takes only folders inside the engine's own |
| Its Python packages | `server/engines/sovits/deps/` with `pip install --target deps` (Step 2), from its own requirements file |
| The pretrained and Kafka models (the GPT `.ckpt` and the SoVITS `.pth`, and the base models it loads) | the folder `"weights"` names; list the Kafka GPT and SoVITS files in `required_files` |
| The backend | `server/engines/sovits/sovits_backend.py`, a `Backend` subclass: in `load()` build its inference pipeline with your weights and Kafka's reference clip and transcript; in `say()` run it for one sentence and `emit()` the audio at 24 kHz |
| `engine.json` | `server/engines/sovits/engine.json`, `"enabled": true`. From the owner's trial, GPT-SoVITS reads best with `"text_rules": ["initials", "plain_punctuation", "split_at_periods"]`, compound words split in its own `"lexicon"` (`breakroom = break room`), and `"prosody": "plain"` |

What to check:

1. Which Python it needs. The kit's Python is 3.12 with PyTorch 2.9 (CUDA 12.8). If GPT-SoVITS v2 Pro's
   requirements pin other versions of packages the kit also has, install those into `deps` (they win in the
   engine's own process); if it needs another PyTorch or another Python, it cannot run in the kit's worker as it
   is: ask for a session to give engines their own Python.
2. Its output sample rate. Resample to 24 kHz in `say()` if it is not 24 kHz.
3. The reference clip length it accepts. Both Kafka clips are in `refs/` (9.5 s and 4.75 s); use the one it
   accepts, with its transcript.
4. Whether it can stream (give audio before the whole sentence is done). If it cannot, `emit()` the whole sentence
   in 80 ms-frame chunks at the end; Kafka then starts each sentence a little later.
5. Its licence (Step 5) and its weights' licence.
6. VRAM and latency with WoW running (Step 6), and whether it unloads cleanly: press **Free VRAM now** in the Models
   tab and check the GPU memory comes back.

## Worked example: GPT-SoVITS v2 Pro

Every decision for running it (settings, references, checkpoints, text, timing) is in one recipe:
[SOVITS_V2PRO.md](SOVITS_V2PRO.md).

Here GPT-SoVITS keeps running on its own, as its `api_v2.py` server (`POST /tts`, by default on `127.0.0.1:9880`),
with the model and its packages in its own install. The engine is three small files that forward each sentence to
it. Nothing of GPT-SoVITS goes into the kit, and its Python and PyTorch can be whatever it needs.

### The folder: `server/engines/sovits/`

`engine.json`:

```json
{
  "id": "sovits",
  "name": "GPT-SoVITS v2 Pro",
  "badge": "SOVITS",
  "tagline": "Kafka through the GPT-SoVITS server on this PC (127.0.0.1:9880).",
  "size_gb": 0,
  "vram_gb": 0,
  "speed_hint": "",
  "module": "sovits_backend",
  "class": "SovitsBackend",
  "weights": ".",
  "required_files": ["sovits_backend.py"],
  "text_rules": ["initials", "plain_punctuation", "split_at_periods"],
  "lexicon": "lexicon.txt",
  "prosody": "plain",
  "enabled": true
}
```

- `"prosody": "plain"`: the voice is trained on Kafka, so the worker leaves its pacing and tone alone.
- `"text_rules"`: from the owner's trial, GPT-SoVITS reads best with commas and periods only (colons and dashes
  become commas), initials spaced out with a comma after them ("LGD" becomes "L G D,"), and each sentence said on
  its own.
- `"lexicon": "lexicon.txt"`: a lexicon of this engine's own, for the compound words it runs together, one per line:

  ```
  breakroom = break room
  ```

  The shared `server/lexicon.txt` (names, chat shorthand) applies first, as for every voice.
- `"weights": "."` and `"required_files": ["sovits_backend.py"]`: the model is not in this folder, so the card says
  **Use model** once the backend file is there. `size_gb` and `vram_gb` stay 0: the GPT-SoVITS server holds both.

`sovits_backend.py`:

```python
"""GPT-SoVITS v2 Pro as an engine: each sentence goes to the GPT-SoVITS api_v2 server on this PC, which holds
the model; its audio comes back as a WAV file and goes on to Kafka's worker at 24 kHz."""

from __future__ import annotations

import io
import json
import socket
import time
import urllib.request
import wave
from typing import Optional

import numpy as np

from kafkatts.backends import Backend
from kafkatts.pacing import FRAME_RATE, SAMPLES_PER_FRAME, Cancelled
from kafkatts.supervisor import resample

HOST, PORT = "127.0.0.1", 9880  # api_v2.py's defaults
# The primary reference sets the pacing; PRIMARY_TEXT must be its exact transcript. A clip of about 6 s gives a
# snappier cadence. None: the clip and transcript the worker gives every engine (Kafka's, in refs/).
PRIMARY_REF: Optional[str] = None
PRIMARY_TEXT: Optional[str] = None
# Clips for the timbre. GPT-SoVITS uses their mean, so their order barely matters.
AUX_REFS: list[str] = []
SETTINGS = {
    "text_lang": "en", "prompt_lang": "en",
    "text_split_method": "cut4",  # cut4 splits at "."; cut3 splits only at the Chinese full stop
    "speed_factor": 0.95, "fragment_interval": 0.3,
    "top_k": 15, "top_p": 0.85, "temperature": 0.85, "repetition_penalty": 1.35,
    "parallel_infer": False, "media_type": "wav", "streaming_mode": False,
}
CHUNK = 4 * SAMPLES_PER_FRAME  # emit a third of a second at a time


class SovitsBackend(Backend):
    name = "GPT-SoVITS v2 Pro"

    def __init__(self, checkpoint: str, ref_audio: Optional[str] = None, ref_text: Optional[str] = None,
                 device: str = "cuda:0", seed: Optional[int] = 1234) -> None:
        super().__init__()
        self.ref_audio = PRIMARY_REF or ref_audio
        self.ref_text = PRIMARY_TEXT if PRIMARY_REF else (ref_text or "")
        self.seed = seed

    def load(self) -> None:
        # The model lives in the GPT-SoVITS server. If it is not running, say so now: /health shows the error and
        # Piper speaks until the worker tries again.
        try:
            socket.create_connection((HOST, PORT), timeout=2).close()
        except OSError as exc:
            raise RuntimeError(f"no GPT-SoVITS api_v2 server on {HOST}:{PORT} ({exc})") from exc

    def say(self, text, emit, playback=1.0, banked_s=0.0, alive=None, max_wait_s=None) -> dict:
        with self.lock:
            t0 = time.perf_counter()
            body = dict(SETTINGS, text=text, ref_audio_path=self.ref_audio, prompt_text=self.ref_text,
                        aux_ref_audio_paths=AUX_REFS, seed=-1 if self.seed is None else self.seed)
            request = urllib.request.Request(f"http://{HOST}:{PORT}/tts", data=json.dumps(body).encode("utf-8"),
                                             headers={"Content-Type": "application/json"})
            with urllib.request.urlopen(request, timeout=60) as reply:  # an error here: Piper says the line
                data = reply.read()
            with wave.open(io.BytesIO(data)) as w:  # 16-bit PCM, 32 kHz from v2 Pro
                rate, channels = w.getframerate(), w.getnchannels()
                pcm = np.frombuffer(w.readframes(w.getnframes()), dtype="<i2").astype(np.float32) / 32768.0
            if channels > 1:
                pcm = pcm.reshape(-1, channels).mean(axis=1)
            audio = resample(pcm, rate)  # to 24 kHz
            audio = np.pad(audio, (0, -len(audio) % SAMPLES_PER_FRAME))  # whole 80 ms frames
            first_audio_ms = int((time.perf_counter() - t0) * 1000)
            for start in range(0, len(audio), CHUNK):
                if alive is not None and not alive():
                    raise Cancelled()
                emit(audio[start:start + CHUNK])
            frames = len(audio) // SAMPLES_PER_FRAME
            elapsed = max(time.perf_counter() - t0, 1e-6)
            self.speed.add(frames, elapsed)
            return {"frames": frames, "first_audio_ms": first_audio_ms, "stopped": True,
                    "speed": frames / FRAME_RATE / elapsed}

    def release(self) -> None:
        pass  # nothing held here: the GPT-SoVITS server keeps its model until you stop it
```

The `/tts` settings in it are the ones that worked in the owner's trial:

| Setting | Value | Why |
|---|---|---|
| `ref_audio_path`, `prompt_text` | the primary reference and its exact transcript | It sets the pacing. A clip of about 6 s gives a snappier cadence than a long one. |
| `aux_ref_audio_paths` | more clips of the voice | They set the timbre. Their mean is used, so their order barely matters. |
| `text_lang`, `prompt_lang` | `"en"` | |
| `text_split_method` | `"cut4"` | Splits at ".". Not `"cut3"`: upstream, cut3 splits only at the Chinese full stop, so English is never split. |
| `speed_factor` | `0.95` | |
| `fragment_interval` | `0.3` | The pause between the pieces it splits a sentence into. |
| `top_k`, `top_p`, `temperature` | `15`, `0.85`, `0.85` | |
| `repetition_penalty` | `1.35` | |
| `parallel_infer` | `false` | |

Another tip from the trial: a less-trained GPT checkpoint can sound less overfitted than the most-trained one.

### What happens to a line

1. The supervisor cleans the line with `server/lexicon.txt`, as for every voice, and sends it to the model worker.
2. The worker applies the engine's own lexicon and `text_rules`, splits the line at its periods, and calls `say()`
   once for each sentence.
3. `say()` posts the sentence to `/tts` and gets a WAV file back: 16-bit, 32 kHz from v2 Pro. It resamples that to
   24 kHz and pads it to whole 80 ms frames, then `emit()`s it. GPT-SoVITS returns the whole sentence at once, so
   each sentence starts when it is done.
4. The worker stretches the audio to the game's speech rate, adds no clone shaping (`"prosody": "plain"`), and sends
   it to the bridge in frames of at most half a second.

If the GPT-SoVITS server is not running, `load()` fails and says so in the Health tab, and Kafka's Piper voice
speaks every line meanwhile; the worker tries to load again later. If `/tts` answers with an error (a wrong
reference path, say), that line fails before any audio and Piper says it. `server.log` and `qwen.log` have the
error in full.

### Before you rely on it

- **Free VRAM now** in the Models tab ends Kafka's worker, but the model lives in the GPT-SoVITS server, so its VRAM
  stays taken until you stop that server.
- Port 9880 answers any program on this PC, as the TTS server's own port 41729 does. Run it on `127.0.0.1` only,
  never on your network.
- This proxy is the stopgap. R6 (PR #83) replaces it with an engine that runs inside the app, in Rust, with no
  second server to start.

## What CI checks for you

- `server/tests/test_engines.py`: the stand-in ships turned off; once enabled it is listed in `GET /models` with
  the same fields as a curated model, can be picked, is never downloaded or removed, and a real model worker
  started on it speaks through the supervisor and names it in `/health`. A broken `engine.json` is skipped.
- The same `GET /models` check against the Rust supervisor (`ServerEngine` = `rust`), in the same test file.
- `app/core/tests/stand_in_engine.rs`: the stand-in's row becomes a Models tab card you can use, with no change to
  the tab.

Run them yourself with `python -m pytest server/tests/test_engines.py -q` and
`cargo test -p kafka_app_core --test stand_in_engine` (from `app/`).

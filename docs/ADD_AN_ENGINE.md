# Add a voice engine yourself

This is how to add a new voice engine (for example GPT-SoVITS v2 Pro) to True Kafka TTS by hand, from the repo,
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

VRAM: the app measures it from outside (the GPU readout in the window's frame, from Windows' counters), so the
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
them in the engine's own folder, never in the kit's Python:

```
cd "C:\Program Files\KafkaTTS\server\engines\sovits"      (or wherever your server folder is)
..\..\..\python\python.exe -m pip install --target deps <its packages>
```

and list the folder in `engine.json` as `"paths": ["deps"]`. The worker puts those folders first on `sys.path` only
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
  Not `qwen`, `luxtts`, `qwen-1.7b`, `qwen-0.6b`, `stub`, `piper` or `hf`.
- `module` and `class`: the `.py` file in this folder (without `.py`) and your `Backend` subclass in it.
- `weights`: the model's folder, absolute or relative to this folder (`"."` is this folder). The worker gets it as
  `checkpoint`. The card says **USE MODEL** only when every file in `required_files` is in it. Nothing is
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
server. Restart the server after adding or changing one (**Restart** at the top of the True Kafka TTS window, or **Restart server** in the tray menu).

There is no list to edit anywhere else: `GET /models` lists every enabled engine after the curated models, and the
Models and Health tabs draw whatever it lists.

## Step 4. Pick it and listen

1. Open True Kafka TTS, go to **Models**. Your engine has a card. If it says DOWNLOAD instead of USE MODEL, a file
   in `required_files` is missing from `weights`.
2. Press **USE MODEL**. The worker restarts on your engine; Piper speaks meanwhile.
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
- GPL (any version): it may run only in its own process, never linked into `True Kafka TTS.exe`. An engine
  always runs in the model worker, a Python process of its own, so that already holds, as it does for Piper and
  espeak-ng. Do not port GPL code into `app/`.
- Weights often have a licence of their own (non-commercial, or no licence at all): note it on the card's tagline
  if it limits anything.

## Step 6. Measure it (do not guess)

Measure on the PC Kafka runs on, with WoW running if you want the numbers you will live with.

- **VRAM**: the GPU memory in the window frame's readout, before you press USE MODEL and once your engine is loaded
  and has said a line. The difference is the engine's. (Or `nvidia-smi` in a terminal, the worker's `python.exe`
  row.) Put it in `vram_gb`.
- **First audio**: `qwen.log` has one line per sentence with its timings (`first_audio_ms`). Say a few lines and
  take the middle value.
- **Speed**: `/health` reports `speed` (seconds of audio per second of work, so above 1 is faster than real
  time). Put it in `speed_hint` as, for example, `"2x RT"`.
- **Size**: the size of the `weights` folder plus `deps`, in `size_gb`.

## GPT-SoVITS v2 Pro: what goes where

The owner has GPT-SoVITS v2 Pro running on their PC already. To bring it in:

| What | Where |
|---|---|
| The GPT-SoVITS code (the repo's Python package) | `server/engines/sovits/deps/`, or point `"paths"` at the folder of your existing checkout |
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

## What CI checks for you

- `server/tests/test_engines.py`: the stand-in ships turned off; once enabled it is listed in `GET /models` with
  the same fields as a curated model, can be picked, is never downloaded or removed, and a real model worker
  started on it speaks through the supervisor and names it in `/health`. A broken `engine.json` is skipped.
- The same `GET /models` check against the Rust supervisor (`ServerEngine` = `rust`), in the same test file.
- `app/core/tests/stand_in_engine.rs`: the stand-in's row becomes a Models tab card you can use, with no change to
  the tab.

Run them yourself with `python -m pytest server/tests/test_engines.py -q` and
`cargo test -p kafka_app_core --test stand_in_engine` (from `app/`).

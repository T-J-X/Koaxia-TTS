# R4: LuxTTS in-process through ONNX and `ort`

Cluster R4 of "After phase 2: everything in Rust that can be" (`docs/PHASE2_PLAN.md`), and `docs/RUST_PLAN.md`
section 5. LuxTTS today is `server/kafkatts/luxtts.py`: a distilled 4-step ZipVoice (`server/kafkatts/zipvoice_arch/`)
and a 24 kHz Vocos head, cloning from `refs/kafka_ref_short.wav` (4.75 s; the 9.5 s `refs/kafka_ref_clean.wav` until
2026-12-14) and its transcript, with phonemes from piper's
bundled espeak-ng. R4 runs the same model in Rust, with no Python in the speaking path, behind a switch. Nothing
here changes the Python worker or the default engine.

## What is in the tree

| Piece | Where | What it does |
| :-- | :-- | :-- |
| Export | `tools/export_luxtts_onnx.py` | Writes `text_encoder.onnx`, `fm_decoder.onnx` (one solver step), `vocos.onnx` (to the complex spectrum), `tokens.txt` and `luxtts-onnx.json` from the kit's own checkpoint; `--verify` checks them against `LuxTTSBackend`; `--int8`; `--random-weights` when the real ones are not to hand |
| Engine | `app/lux` (crate `kafka_lux`) | Loads ONNX Runtime at run time (`ort`, `load-dynamic`), runs the three graphs, the 4-step anchored Euler loop, the inverse STFT and the reference clip's mel features in Rust |
| Phonemes | `server/kafkatts/phonemize_stdio.py`, `kafka_lux::phonemize` | espeak-ng in its own process (JSON lines over stdin and stdout); nothing GPL in the exe |
| CLI | `lux-say` (`app/lux/src/bin/lux_say.rs`) | One line to a WAV; `--bench N` for latency and real-time factor |
| Checks | `tools/tests/test_export_luxtts_onnx.py`, `app/lux/tests/parity.rs`, `server/tests/test_phonemize_stdio.py`, `.github/workflows/lux.yml` | Export against PyTorch; Rust against PyTorch stage by stage; the helper against the backend's phonemes; the real weights on Linux and Windows with samples |
| Measuring | `tools/bench_luxtts.py`, `tools/compare_wavs.py` | The Python backend timed the same way; an objective distance between two takes |

The graphs are split where k2-fsa's ZipVoice export splits them, with the same input and output names, so the
engine also runs upstream's `text_encoder.onnx` and `fm_decoder.onnx` (Vocos must come from the export tool).

## Licences

- LuxTTS weights and code (YatharthS/LuxTTS): Apache-2.0 (the model card). Converting to ONNX and shipping the
  result are allowed; keep the licence and a notice of the change with the files.
- ZipVoice architecture (k2-fsa, in `server/kafkatts/zipvoice_arch/`): Apache-2.0.
- The 24 kHz Vocos head: MIT.
- `ort` (MIT or Apache-2.0), `rustfft` (MIT or Apache-2.0), ONNX Runtime (MIT). `DirectML.dll`, which its DirectML
  build brings, is under Microsoft's own terms, not MIT: a kit has them beside the file (`onnxruntime-licenses.txt`, from
  `tools/kit-inputs/directml-licenses.txt`), and they allow giving it out in an application for Windows.
- espeak-ng (GPL-3.0): only in its own process, as today (the helper runs on the kit's Python with piper's
  bundled copy). The exe links nothing of it.

## Gate 1: export (measured, real weights)

`python tools/export_luxtts_onnx.py --checkpoint <LuxTTS> --out <dir> --verify --int8`, line "Hello there,
Trailblazer. Shall we take a little walk?" (359 frames, 3.82 s), PyTorch CPU against ONNX Runtime CPU, same noise:

| | Largest absolute error |
| :-- | :-- |
| Text condition | 8.9e-8 |
| Mel features (solver output) | 2.9e-6 |
| Audio (RMS 0.134) | 4.9e-4 |
| Inverse STFT alone (numpy against `torch.istft`) | 2.4e-7 |

Graph sizes: fm_decoder 479 MB, text_encoder 20 MB, vocos 54 MB (int8: 125, 8 and 14 MB). The test runs the same
check on a tiny random model at 33, 359 and 1013 frames (all under 2e-6).

Two traps the tool handles: the relative-position tables are built to 8000 frames before tracing (otherwise the
trace rebuilds them from the example's length and bakes it in), and the check uses a freshly loaded backend
(tracing leaves the exported model's state changed).

## Gate 2: Rust inference (measured)

Parity, Rust end to end against PyTorch, real weights, seed 1234 (`app/lux/tests/parity.rs`):

| Stage | Largest absolute error |
| :-- | :-- |
| Reference mel (Rust STFT and filterbank against torchaudio) | 1.5e-4 |
| The clip at 44.1 kHz resampled to 24 kHz (Rust against `torchaudio.functional.resample`) | 2.3e-6 |
| Noise (Rust mt19937 and Box-Muller against `torch.randn`) | 4.8e-7: the same draw |
| Text condition | 8.9e-8 |
| Mel features | 8.9e-6 |
| Audio | 6.9e-4 |

So on the CPU the Rust engine says the same take as the Python backend: `compare_wavs.py` gives a log-mel
correlation of 0.99999 and a mel-cepstral distortion of 0.25 dB. (A different seed, a different take of the
same line, scores 55 dB and 0.55: the distance is frame by frame and only meaningful for the same seed.)

Speed and memory, this container (4 vCPU Xeon at 2.3 GHz, shared; runs vary by about 40 %), same line, warm:

| Engine | Median per line | Real-time factor | Peak RAM | Load |
| :-- | :-- | :-- | :-- | :-- |
| Python, PyTorch CPU (4 threads) | 3.66 s | 0.96 | 1.6 GB | 1.5 s |
| Rust, ONNX Runtime CPU fp32 | 3.97 s | 1.04 | 1.1 GB | 1.6 s |
| Rust, int8 (dynamic) | 3.44 s | 0.90 | 0.6 GB | 1.1 s |

The CI runners, same line, warm, median of 5 (`lux` workflow; samples in the `lux-samples-*` artifacts):

| Runner | Rust fp32 | Rust int8 | Python (PyTorch CPU) |
| :-- | :-- | :-- | :-- |
| Linux (ubuntu-latest) | 2.81 s, RTF 0.74 | 2.51 s, RTF 0.66 | 5.14 s, RTF 1.35 (2 threads) |
| Windows (windows-latest, MSVC) | 3.24 s, RTF 0.85 | | |

Parity held on both runners (Windows: mel 5.9e-6, audio 6.6e-4). The DirectML try loads ONNX Runtime's DirectML
build and its provider, which answers "No devices detected": the runners have no GPU, so GPU numbers wait for the
owner's PC.

What the numbers say:

- On the CPU the two engines do the same work (the same graph), so the same speed is expected. The gains are no
  Python in the speaking path, about 0.5 GB less RAM, and ONNX Runtime's GPU providers.
- The reference prompt dominates: every one of the 4 steps runs the decoder over prompt plus line, and the Kafka
  clip is 9.5 s (892 frames). One step over 1251 frames takes about 1.2 s here; with a 4.5 s clip, about 0.57 s.
  **A 4 to 5 s reference clip would roughly halve CPU time.** The owner chose one (2026-12-14): see "The 4.75 s
  clip" below.
- int8 is not a drop-in: dynamic int8 drifts far (mel-cepstral distortion 18 dB, correlation 0.93; per-channel
  MatMul-only 12.5 dB and 0.976) for a small gain in speed. The engine supports it (`--int8`), off by default;
  whether it sounds as good is for a listen.
- Piper-class (under 100 ms on the CPU) is out of reach for this model with this prompt; on a GPU the Python
  path already takes about 300 ms a line.

## Gate 3: text front end

Phonemes stay with espeak-ng in its own process: `server/kafkatts/phonemize_stdio.py` on the kit's Python, using
piper's bundled espeak-ng exactly as `LuxTTSBackend._text_to_ids` does (the test checks the strings are
identical). The engine starts it once and asks it per line (`ProcessPhonemizer`; JSON lines with ids, and the helper
keeps its stdout for answers only); one line costs well under a
millisecond of the line's time, the reference transcript about 0.1 to 0.2 s once at load. R1 already runs Piper in
a process of its own (`server/kafkatts/piper_proc.py`); that process could answer phoneme requests too, so there
is one GPL process, not two.

A permissive replacement, looked at, not adopted:

- OpenPhonemizer (BSD-3-Clause-Clear): a DeepPhonemizer model trained to give espeak-ng's IPA. Its checkpoint is a
  PyTorch pickle (loading it runs code from the download), and it is a second model to ship and run. Its phoneme
  error against espeak on our lines was not measured here. If measured later: the same lines through both, the
  character error rate on the NFD strings the model reads, then a listen.
- A dictionary (CMUdict, BSD-2-Clause) with ARPAbet to IPA rules: espeak's en-us IPA has symbols ARPAbet does not
  (`ᵻ`, `ɚ`, `ɾ`, `ɐ`) and its own stress and punctuation, which the model was trained on; a mapping would
  change what the model hears. Not recommended.

## Gate 4: the hook for the Rust supervisor (R1)

R1 (the supervisor branch) has not landed in the phase branch yet, so R4 delivers a library and a CLI. What
R1 calls, behind its own switch (the ServerEngine switch, default `python`; an `onnx` value for LuxTTS):

1. Engine data for `GET /models`: for the LuxTTS model, `kafka_lux::onnx_status(<LuxTTS folder>/onnx)`, which
   serialises to `{"engine": "onnx", "ready": bool, "int8": bool, "missing": [...], "error": null}`. Put it beside
   the model's `backend` ("luxtts") as `engines: {"python": {...}, "onnx": {...}}`, so the app shows it as data.
2. Phonemes: `ProcessPhonemizer::from_command(<the supervisor's own Command for the helper>)`, built with
   `kafka_app_core`'s launch rules (`base_pythonw`, `PYVENV_LAUNCHER`, `win::job::Job`), so the venv
   environment, working folder and Job Object are the supervisor's. `spawn` and `kit_python` are for
   `lux-say` and the tests. Requests carry ids; a line that is not the
   answer (the helper keeps its stdout for answers, so this means a broken helper) or no answer in 10 s ends
   the helper and every later call fails: start a new `ProcessPhonemizer`, and the line meanwhile goes to Piper.
3. Load (on activate or first line): `LuxEngine::load_with_text(folder, ref_wav, <refs/kafka_ref_short.txt>,
   &mut phonemizer, &EngineOptions { provider: Provider::Auto, .. })`. An empty transcript is an error: the
   model times every line from the clip's frames per phoneme, so the Python backend's "Hello." stand-in would
   mistime it. Its
   `device()` says CPU, CUDA or DirectML for `/health`.
4. A line: `engine.say(text, &mut phonemizer)` returns 24 kHz mono samples, `elapsed` and `speed()`. The
   Python worker's `frames` are `pacing.py`'s 12.5-a-second frames (1920 samples), so report
   `audio.len() / 1920`, not `mel_frames` (93.75 a second). Cut the samples into the server's frames as the Piper
   relay does. A line needs `&mut` access (ONNX Runtime sessions run one call at a time): keep the
   engine behind the worker's lock, as the Python backend's `lock`.
5. Unload: drop the engine. That frees its sessions and their GPU memory; ONNX Runtime's library stays loaded.
6. Failure: any `Err` falls back to Piper exactly as a dead Python worker does today.

Where the files come from (to decide with R1): the kit already has PyTorch, so the installer or the first switch
to `onnx` can run `tools/export_luxtts_onnx.py --checkpoint <LuxTTS folder> --out <LuxTTS folder>/onnx` once (about
10 s plus loading). ONNX Runtime: the DirectML build (`onnxruntime.dll` and `DirectML.dll`, 40 MB; see "Licences") beside
the exe covers any DirectX 12 GPU and the CPU (the engine loads `onnxruntime.dll` with `LOAD_WITH_ALTERED_SEARCH_PATH`, so its
dependencies, `DirectML.dll` among them, come from its own folder and not System32; one ONNX Runtime per process, so switching builds takes a restart); the kit's Python already carries the CPU build (piper depends on
`onnxruntime`), which `ORT_DYLIB_PATH` can point at.

## The 4.75 s clip (2026-12-14)

LuxTTS now clones from `refs/kafka_ref_short.wav`: the first 4.75 s of the 9.5 s clip, cut in the pause after
"work", with its transcript `refs/kafka_ref_short.txt` ("Before I joined the Stellaron Hunters, the nature of my
work"). Python (`short_reference` in `server/kafkatts/luxtts.py`, used by the worker for LuxTTS only) and Rust
(`lux-say`, the export tool, the parity test) both use it; Qwen3-TTS keeps the 9.5 s clip. Parity holds with it
(Linux: mel 6.6e-6, audio 2.9e-4; Windows: mel 7.6e-6, audio 3.0e-4).

The same line, warm, median of 5, both clips on the same runner in the same `lux` run (PR #56):

| Runner, engine | 9.5 s clip (before) | 4.75 s clip (after) | Change |
| :-- | :-- | :-- | :-- |
| Linux, Rust fp32 | 2.64 s (3.82 s of audio, RTF 0.69) | 1.56 s (3.55 s of audio, RTF 0.44) | 41 % less |
| Linux, Python PyTorch CPU (2 threads) | 5.00 s (RTF 1.31) | 2.95 s (RTF 0.83) | 41 % less |
| Windows, Rust fp32 | 6.21 s (RTF 1.63) | 3.88 s (RTF 1.09) | 38 % less |
| Linux, Rust int8 | | 1.40 s (RTF 0.39) | |

Less than half, not half: the line itself stays (359 of the 1251 frames before), and the take is a little shorter
(the model paces the line from the clip's frames per phoneme). Load time is unchanged. Whether Kafka sounds as
like herself from the shorter clip is the owner's listen.

## Clause streaming (`LuxStream`, 2026-12-15)

LuxTTS makes a whole piece of text before any of it plays. With clause streaming, the Python worker
(`server/kafkatts/luxtts.py`, which ships) and the Rust engine (`LuxEngine::say_streaming`) make a sentence's first
clause on its own and send it, then make and send the rest.

- **Splitting.** It splits after a comma, semicolon or colon followed by a space, or a dash between words. It does
  not split inside numbers, right after an abbreviation's stop, or where either side has fewer than 8 letters.
  The rules are in `server/kafkatts/clauses.py` and `app/lux/src/clauses.rs`, tested on the same cases
  (`server/tests/data/clause_splits.json`).
- **Once per sentence.** The model processes the reference clip again on every call, so a sentence splits once,
  into its first clause and the rest. Splitting at every clause would roughly double the work.
- **Only when it plays without a gap.** It streams only when the cost per frame measured so far (the warm-up gives
  the first figure) says the rest will be ready before the first clause, plus audio already queued, has played. It
  picks the earliest such clause. Otherwise the sentence is made whole, as before, with the same output.
- **Joins.** The head's trailing silence is cut to 20 ms with an 8 ms fade, followed by 140 ms of silence, which
  the worker's pause shaper lengthens to its comma pause. The rest starts 10 ms before its sound, faded in. There is
  no API or frame-format change.
- **The setting.** `LuxStream` lives under `SOFTWARE\KafkaTTS` (HKCU, then HKLM), as `ServerEngine` does, and is
  read by the model worker. `0`, `off`, `false` or `no` makes every sentence whole. It is on by default.
  `KAFKA_LUX_STREAM` in the environment overrides it, for tests.
- **Rust.** The noise carries on from the head into the rest as PyTorch's does, so the Rust engine's streamed take
  matches the Python worker's: the same piece lengths, and audio within 2.5e-3 (`app/lux/tests/parity.rs`).

Measured with `tools/lux_stream_check.py`, the 4.75 s clip, seed 1234, ten lines, nine of which split. Whole is
today's behaviour; forced splits at the first clause whatever the pacing says:

| CPU | Whole: first audio = total (median) | Forced: first audio | Forced: total | Gaps when forced | `LuxStream` streams |
| :-- | :-- | :-- | :-- | :-- | :-- |
| CI runner (ubuntu-latest) | 3.42 s | 2.12 s (-38 %) | 5.07 s | 9 of 9 | none: all whole |
| 4-vCPU container | 2.04 s | 1.33 s (-35 %) | 3.04 s | 7 of 9 | 5 of 9, no gaps; their first audio 2.04 s to 1.55 s (-24 %) |

On a GPU, where Python LuxTTS makes a line in about 300 ms, the rest is always ready in time, so every sentence
with a clause streams. The owner's RTX PC will give that number.

Quality: streamed and whole takes draw different noise, so they are different takes in any case. Their
time-aligned mel-cepstral distance (`compare_wavs.dtw_mcd`) is within the spread between two whole takes with
different seeds (largest 22.2 dB) for 6 of the 9 lines. Three lie a little above it (23.6 to 24.6 dB), and are the
ones to listen to:

- 4, "Kafka smiled — the plan was working, …" (an em dash);
- 6, "We need wood, stone, iron, …" (a list);
- 7, "Yes, of course, I will help …" (a short first clause).

The samples are in the `lux-stream-linux` artifact of the `lux` workflow (`NN-whole.wav`, `NN-stream.wav`,
`NN-whole-seed2.wav`).

## What is left (owner, on the RTX PC)

- GPU latency and VRAM: `lux-say --provider directml --bench 10` (and `--provider cuda` with a CUDA build of ONNX
  Runtime) against `python tools/bench_luxtts.py --device cuda:0`: Python is about 300 ms a line and 530 MB.
- A listen: the `lux-samples-linux` and `lux-samples-windows` artifacts (Python, Rust fp32, Rust int8 of one line),
  and the same on the GPU, where the noise is drawn differently and only a listen can compare.
- A listen to LuxTTS with the 4.75 s clip (`refs/kafka_ref_short.wav`); a recording of your own of 4 to 5 s, under
  the same names with its exact transcript, replaces it.
- That unloading frees VRAM as the Python worker's unload does (Task Manager's dedicated GPU memory before and
  after).

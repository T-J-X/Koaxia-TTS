---
name: kafka-onnx-voice
description: Export, check, measure and change the Koaxia TTS voices that run on ONNX Runtime from Rust (GPT-SoVITS v2 Pro in app/sovits, LuxTTS in app/lux, and Piper's model once task B3.2 moves it to Rust; today Python runs it, server/kafkatts/piper_proc.py). Use before touching those crates or an export tool, when a voice is slow or sounds wrong, when choosing between DirectML, CUDA and the processor, and whenever voice files or trained weights are handled.
---

# Voices on ONNX Runtime

## Private voices: read this first

- Trained weights, reference clips and takes of a private voice never go into a commit, a PR, an artifact, a log or a
  kit. Nor do their file names or the folders they are in.
- Every export and every take is written outside the checkout. The export tool and `sovits-say` refuse a folder inside
  one: do not work around that.
- The guards (`tools/hygiene.py`, `.gitignore`, `tools/make_kit.sh`, `tools/kit.py verify`) know a voice by its file
  name and let a file through by its path. `kit.py` compares hashes only for the folders it is told to. So a public
  voice needs its files in `kit-files.sha256` **and** its folder among those whose hashes are compared. Never loosen a
  pattern.
- CI and pull requests use the public weights only (`tools/fetch_sovits_weights.py`, pinned by SHA-256).

## Where things are

| | |
| :-- | :-- |
| `app/sovits` (`kafka_sovits`) | Text to phonemes, the GPT's loop, the decoder. `Settings::default()` is the owner's recipe. `Sampling::default()` alone is not |
| `app/lux` (`kafka_lux`) | LuxTTS, and what both share: the ONNX Runtime loader, devices, `dsp::resample`, the error type |
| `tools/sovits_arch.py`, `tools/export_sovits_onnx.py` | The networks written for this repository, and the export. They run none of GPT-SoVITS's code |
| `docs/R6_SOVITS_ONNX.md`, `docs/R4_LUXTTS_ONNX.md` | What was measured, and how. New numbers go there |

A voice folder is ready when `sovits-onnx.json` is in it: the export writes that last, after its own check.
`onnx_status` says what is missing.

## Changing a graph or the loop

Always in this order, and stop at the first step that fails:

1. The export's `--verify`: every graph against PyTorch.
2. `app/sovits/tests/parity.rs`: Rust against PyTorch on the real public weights. Tokens must be equal, not close.
3. `tools/compare_wavs.py` on the six lines of `app/sovits/tests/data/lines.txt`. The tool reads 24 kHz files only
   (its `SR`), and `sovits-say` and the reference write 32 kHz: resample both takes to 24 kHz the same way first.
4. A listen. Say in the PR who listened, or that nobody did. A number never replaces it.

Step 2 passes without comparing anything when its inputs are not set. Set `KAFKA_SOVITS_MODEL` (the export's `--out`),
`KAFKA_SOVITS_FIXTURES` (its `--fixtures`) and `ORT_DYLIB_PATH`, then from `app/`:
`cargo test --release -p kafka_sovits --locked --test parity --test packages -- --nocapture`. For LuxTTS:
`KAFKA_LUX_ONNX`, `KAFKA_LUX_FIXTURES` and `cargo test --release -p kafka_lux --locked --test parity -- --nocapture`.
The whole order, with the export before it, is in `sovits.yml` and `lux.yml`.

The GPT has two layouts: `t2s.onnx` (caches that grow, for the processor) and `t2s_start.onnx` with `t2s_step.onnx`
(caches of a fixed length, for cards; also as `_fp16`). A change to one goes into the other, and the export refuses a step
graph that DirectML would build again.

Judge by the greedy take (top_k 1) for equality only. In use, top_k 1 is not allowed: one line ran on for 23 s.

## Devices

| | DirectML | CUDA | Processor |
| :-- | :-- | :-- | :-- |
| Works on | any DirectX 12 card | NVIDIA | everything |
| Size in a kit | about 40 MB | about 1.3 GB on disk | about 23 MB, and it is inside the DirectML build too |
| Package | ONNX Runtime 1.24.4 (March 2026) is the last one of its own | up to 1.26 for CUDA 12.8, from 1.27 for CUDA 13 | any |
| Model | half or full precision, **fixed shapes** | half or full precision | int8 GPT, full decoder |

- **DirectML builds its program again whenever an input's shape differs from the last call, or the value of an input
  that it reads in processor memory does** (`DmlRuntimeFusedGraphKernel.cpp`, ONNX Runtime 1.24.4). A cache that grows
  with every token is its worst case. A step graph for DirectML has no free shape left when it runs, and nothing that
  changes from token to token, the write position above all, is a parameter of Slice, Range, Expand, Reshape, Tile,
  ConstantOfShape, Trilu or Unsqueeze. Use it as indices of ScatterND, ScatterElements or Gather, in an Add, or in a
  comparison.
- DirectML: memory pattern and parallel execution off, one call at a time for a session.
- DirectML must be asked for the fast card, or a laptop may take the slow one.
- CUDA needs its libraries where Windows finds them. ONNX Runtime 1.26 does not load without cuBLAS, cuFFT, cudart and
  cuDNN. 1.32 loads without cuDNN and then fails in the decoder's first convolution. So a device counts only after it
  has spoken a test line.
- Opset 17 to 20 and standard operators only: DirectML stops at 20.
- One process holds one ONNX Runtime. Another build needs a fresh process.
- `--provider auto` falls back to the processor in silence. Never measure with it; read `device` in the report.
- In the shipped exe the runtime is loaded from the install folder by its full path. `ORT_DYLIB_PATH` is for development
  only.
- ONNX Runtime 1.24.4 needs Microsoft's Visual C++ runtime 14.44 or newer, which a full kit's `vc_redist.x64.exe` installs
  (`tools/kit.py` `VC_RUNTIME_MIN` holds a kit to it; `install/tests/vc_runtime_checks.ps1` shows a PC without it). The exe
  itself needs none.

## Measuring

- Lines: the six of `app/sovits/tests/data/lines.txt` (the last one is the owner's listening line). After one
  warm-up, 20 takes; report the middle and the 95th percentile.
- States: idle, game with a frame limit, game without one, first line after a load.
- Report first sound, time for a second of speech (lower is better), time for a token, start of line, decoder, memory,
  graphics memory, and the device, card, driver and runtime version. The app shows the inverse ("2.4x real time" is 0.42
  s for a second of speech): say which one you mean.
- Compare on the same PC, and take turns between the two things compared: a shared machine drifts within minutes.
- CI has no graphics card. A number from CI is a processor number. Graphics numbers come from the owner's PC, and until
  then the answer is "not measured".
- Limits that matter: the backup voice takes over 4.8 s after the line is sent, the bridge gives up at 6 s, and each
  later sentence must be made faster than the one before it plays.

## Before you say it is done

- [ ] Verify, parity and the comparison pass on Linux and Windows, on the ONNX Runtime version that ships.
- [ ] No model file, clip or take in the diff, the PR or an artifact that does not come from the public weights.
- [ ] The document has the new numbers, the machine they come from and what is still not measured.
- [ ] Licence texts for anything new that ships.

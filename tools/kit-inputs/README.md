# What the full kit carries besides this repository

`tools/make_kit.sh --with-model <model> --offline <folder> --runtime <folder>` packs five things that are not in the
repository. These files originated from kit v3 (built from 5498740) and now pin the current candidate's inputs, so that the kit can be built again from public downloads.

The 2.10.0 CUDA 12.8 pair is a security qualification candidate, not a claim of completed voice/CUDA-graph or native lifecycle testing. The remaining dependency advisories must be resolved independently before any installer release.

| Kit folder | What it is | Where it comes from |
| --- | --- | --- |
| `python/` | CPython 3.12.16 for Windows x86_64, relocatable (`python.exe`, `pythonw.exe`, `python312.dll`, with `.pdb` files) | python-build-standalone, `cpython-3.12.16+<date>-x86_64-pc-windows-msvc-install_only.tar.gz` |
| `wheels/` | every package as a cp312 win_amd64 wheel, at the versions in `requirements-lock.txt` (installed as `wheels/requirements-lock.txt`) | PyPI; `torch` and `torchaudio` 2.10.0+cu128 from https://download.pytorch.org/whl/cu128 |
| `models/Qwen--Qwen3-TTS-12Hz-1.7B-Base/` | the voice model (13 files, 4.5 GB) | https://huggingface.co/Qwen/Qwen3-TTS-12Hz-1.7B-Base |
| `app/onnxruntime.dll`, `app/DirectML.dll` | ONNX Runtime 1.24.4 and DirectML 1.15.4, which GPT-SoVITS runs on | PyPI, the wheel of `onnxruntime-directml` 1.24.4 |
| `app/onnxruntime-licenses.txt` | their licences | that wheel, and `directml-licenses.txt` here |
| `vcredist/vc_redist.x64.exe` | the Visual C++ runtime installer | https://aka.ms/vs/17/release/vc_redist.x64.exe |

Kit v4 adds four wheels to the lock: `pystray` and `six` for the tray icon, and `piper-tts` and
`pathvalidate` for the Piper voice the server falls back to on the CPU. It also carries `piper/`
from this repository (the Piper Kafka voice).

`directml-licenses.txt` holds Microsoft's terms for DirectML.dll and its third-party notices, word for word from the NuGet
package `Microsoft.AI.DirectML` 1.15.4: the wheel has the file without them. They allow giving it out in an application for
Windows (section 1a), not by itself. The small update carries the same three files in `app/`.

`onnxruntime.dll` needs Microsoft's C++ runtime 14.44 or newer (`msvcp140.dll`, `msvcp140_1.dll`, `vcruntime140.dll`,
`vcruntime140_1.dll`); `DirectML.dll` needs only what Windows has. The installer runs the kit's `vc_redist.x64.exe` before it
makes the Python environment, and `fetch` refuses one that is older. A small update does not run it: that PC has the runtime
that its last full kit put there.

What the two files report, as read from their bytes (nothing was measured on a network): the kit's `onnxruntime.dll` writes
its events to a Windows event provider that is in none of Microsoft's telemetry groups, and the app asks it not to report
as well (`with_telemetry(false)`). `DirectML.dll`, which is loaded only when a graphics card speaks, has a provider in
Microsoft's telemetry group, and no call of ONNX Runtime turns that off: what Windows does with its events is up to the
PC's diagnostic-data setting (its terms speak of this in section 2a). Neither file names a network library.

`kit-files.sha256` has the SHA-256 and size of every wheel, model file and the VC++ installer in
kit v3 (plus v4's four new wheels). Microsoft updates `vc_redist.x64.exe` in place, so a newer one hashes differently; the
others should match.

`python3 tools/kit.py check-remote` compares these with what PyPI, the PyTorch index and Hugging Face
publish now; `python3 tools/kit.py fetch --out <folder>` downloads and checks everything. The
"Build the full kit" workflow (`.github/workflows/kit.yml`) does the whole build, check and release.

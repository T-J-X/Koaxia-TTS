# What the full kit carries besides this repository

`tools/make_kit.sh --with-model <model> --offline <folder> --runtime <folder>` packs five things that are not in the
repository. These files originated from kit v3 (built from 5498740) and now pin the current candidate's inputs, so that the kit can be built again from public downloads.

The separately attributed `accelerate==1.12.0+koaxia.1` candidate comes from the exact official
Apache-2.0 source plus `accelerate-backport.patch`. It validates sharded checkpoint paths/indexes
before Accelerate's loader, including same-repository Hub snapshot blob links and non-regular files.
The strict builder uses the already pinned Python 3.13.18 toolchain, canonicalizes only our built
wheel and requires its exact manifest SHA-256 and size. The upstream advisory remains open;
concurrent same-user filesystem modification and actual Qwen/voice compatibility are not proven.

The 2.10.0 CUDA 12.8 pair is a security qualification candidate, not a claim of completed voice/CUDA-graph or native lifecycle testing. The remaining dependency advisories must be resolved independently before any installer release.

| Kit folder | What it is | Where it comes from |
| --- | --- | --- |
| `python/` | CPython 3.12.16 for Windows x86_64, relocatable (`python.exe`, `pythonw.exe`, `python312.dll`, with `.pdb` files) | python-build-standalone, `cpython-3.12.16+<date>-x86_64-pc-windows-msvc-install_only.tar.gz` |
| `wheels/` | every package as a cp312 win_amd64 wheel, at the versions in `requirements-lock.txt` (installed as `wheels/requirements-lock.txt`) | PyPI; `torch` and `torchaudio` 2.10.0+cu128 from https://download.pytorch.org/whl/cu128 |
| `models/Qwen--Qwen3-TTS-12Hz-1.7B-Base/` | the voice model (13 files, 4.5 GB) | https://huggingface.co/Qwen/Qwen3-TTS-12Hz-1.7B-Base |
| `app/onnxruntime.dll`, `app/DirectML.dll` | ONNX Runtime 1.24.4 and DirectML 1.15.4, which GPT-SoVITS runs on | PyPI, the wheel of `onnxruntime-directml` 1.24.4 |
| `app/onnxruntime-licenses.txt` | their licences | that wheel, and `directml-licenses.txt` here |
| `vcredist/vc_redist.x64.exe` | the Visual C++ runtime installer | https://aka.ms/vs/17/release/vc_redist.x64.exe |

Kit v4 added `pystray` and `six` for the former Python tray, and `piper-tts` and
`pathvalidate` for the CPU voice. The current Alpha inference-only candidate retains Piper and
uses the native Studio tray. It drops the retired Python tray dependency from the default venv;
legacy scripts and artwork stay for migration and test coverage.

The candidate uses separately versioned `qwen-tts-hf==0.1.1.post1+koaxia.1` from the exact upstream
Apache-2.0 source archive and the reviewed `qwen-inference.patch`. `tools/qwen_inference.py` verifies
the source, patch and both build-tool receipts, builds in an isolated directory, canonicalizes only
the derived wheel's ZIP metadata and METADATA line endings, verifies RECORD, and accepts only the
exact wheel hash and size in the kit inventory. Upstream inference and tokenizer source/assets remain
unchanged; the upstream demo entry point is retained but Gradio is an optional extra requiring
separate security qualification. No optional demo dependencies are installed in the default kit.
This full-only candidate requires clean Windows venv, native tray and all engine qualification before
release. It is not a claim of advisory closure.

The separate Transformers serving-pin candidate retains the official 5.15.1 inference architecture
and uses local version 5.15.1+koaxia.1. The exact reviewed upstream-derived patch and attribution notice
are pinned. The wheel is built with Python 3.13.18 and pinned setuptools/wheel; the runtime remains
Python 3.12, with the exact published upstream dependency requirements. The Python 3.12 build
would add optional kenlm extras, so it is deliberately rejected. No dependency scanner exception
or advisory closure is implied; the actual clean offline import and installer gates still apply.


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

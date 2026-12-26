#!/usr/bin/env bash
# Build KafkaTTS_kit.zip: one folder "KafkaTTS" with everything needed to install the voice.
#   bash tools/make_kit.sh [output.zip]
#   bash tools/make_kit.sh --with-model <Qwen3-TTS-12Hz-1.7B-Base folder> [--offline <folder>] [--app <exe>]
#                          [--runtime <folder>] [output.zip]
# With --with-model the kit carries the voice model (about 4.5 GB) in models\, and the installer
# copies it instead of downloading it.
# With --offline it also carries what the installer would otherwise download, so a PC needs no
# internet and no Python of its own: <folder>/python (a relocatable Windows CPython, e.g.
# python-build-standalone's install_only build), <folder>/wheels (every package as win_amd64
# wheels, PyTorch for CUDA included) and <folder>/vc_redist.x64.exe (the Visual C++ runtime), and
# <folder>/locked.txt if there is one (the exact versions, installed as wheels/requirements-lock.txt).
# With --app it carries the app, Koaxia TTS.exe (built from app/ on Windows, see kit.yml), as
# app\Koaxia TTS.exe, where the installer copies it from. Without it the kit has no app (tests and
# builds from the repository may leave it out): a warning says so, and tools/kit.py verify fails it.
# With --runtime it carries ONNX Runtime and DirectML beside the app, with their licences: what is in the
# folder that `tools/kit.py runtime` fills. The same warning and check when it is left out.
# KIT_NAME names the top folder (default KafkaTTS; give each release its own, e.g. KafkaTTS_v2, so an
# old unzipped kit is never mistaken for it) and KIT_VERSION is printed by the installer.
# The kit lists every file with its size in kit-manifest.txt: the installer stops on a kit that is
# not fully unzipped.
set -euo pipefail
NAME="${KIT_NAME:-KafkaTTS}"
MODEL=""
OFFLINE=""
APP=""
RUNTIME=""
while [ $# -gt 0 ]; do
  case "$1" in
    --with-model) MODEL="$(realpath "$2")"; shift 2
      [ -f "$MODEL/config.json" ] && [ -f "$MODEL/speech_tokenizer/config.json" ] || { echo "not a Qwen3-TTS model folder: $MODEL" >&2; exit 1; } ;;
    --offline) OFFLINE="$(realpath "$2")"; shift 2
      [ -f "$OFFLINE/python/python.exe" ] && [ -f "$OFFLINE/python/python312.dll" ] && ls "$OFFLINE"/wheels/torch-*-cp312-*.whl >/dev/null 2>&1 \
        && [ -f "$OFFLINE/vc_redist.x64.exe" ] \
        || { echo "--offline needs python/python.exe (3.12), wheels/torch-*-cp312-*.whl and vc_redist.x64.exe in $OFFLINE" >&2; exit 1; } ;;
    --app) APP="$(realpath "$2")"; shift 2
      [ -f "$APP" ] || { echo "--app needs the built exe (Koaxia TTS.exe): $APP is not a file" >&2; exit 1; } ;;
    --runtime) RUNTIME="$(realpath "$2")"; shift 2
      [ -f "$RUNTIME/onnxruntime.dll" ] && [ -f "$RUNTIME/DirectML.dll" ] && [ -f "$RUNTIME/onnxruntime-licenses.txt" ] \
        || { echo "--runtime needs the folder that tools/kit.py runtime fills: $RUNTIME" >&2; exit 1; } ;;
    *) break ;;
  esac
done
[ -n "$APP" ] || echo "warning: no --app: the kit has no app/Koaxia TTS.exe" >&2
[ -n "$RUNTIME" ] || echo "warning: no --runtime: the kit has no ONNX Runtime" >&2
cd "$(dirname "$0")/.."
OUT="$(realpath -m "${1:-KafkaTTS_kit.zip}")"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
VERSION="${KIT_VERSION:-$(git rev-parse --short HEAD 2>/dev/null || echo dev)}"
mkdir -p "$STAGE/KafkaTTS"
for item in "READ ME FIRST.txt" install bridge/dist server refs piper outputs; do
  mkdir -p "$STAGE/KafkaTTS/$(dirname "$item")"
  cp -r "$item" "$STAGE/KafkaTTS/$item"
done
rm -rf "$STAGE/KafkaTTS/server/tests" "$STAGE/KafkaTTS/install/tests" "$STAGE/KafkaTTS/install/native"
# The folders above are copied as they are on this PC, ignored files too, and kits are public: stop on a voice model
# or a voice that is not the kit's own (the list in .gitignore and tools/hygiene.py), rather than pack someone's.
STRAY="$(cd "$STAGE/KafkaTTS" && find -L . -type f \( -iname '*.onnx' -o -iname '*.onnx.data*' -o -iname '*.onnx_data*' \
  -o -iname '*.pth' -o -iname '*.pt' -o -iname '*.bin' -o -iname '*.ckpt' -o -iname '*.safetensors' -o -iname '*.gguf' -o -iname '*.npz' \
  -o -iname '*.f32' -o -iname 'voice.json' \) ! -path './piper/en_US-kafka-medium.onnx' -printf '  %P\n')"
[ -z "$STRAY" ] || { printf 'not making a kit: voice models or voices that are not the kit'"'"'s own are in the way (move them out):\n%s\n' "$STRAY" >&2; exit 1; }
# The first thing anyone sees in the unzipped folder: double-click to install. Run from inside the
# zip, it is alone in a temp folder: it says to extract first.
cat > "$STAGE/KafkaTTS/Install Kafka.cmd" <<'CMD'
@echo off
rem Installs the Kafka voice: runs install\Install.cmd (it asks for administrator rights).
if exist "%~dp0install\Install.cmd" goto run
echo.
echo   The Kafka kit is not unzipped.
echo.
echo   1. Close this window.
echo   2. Right-click the Kafka zip file and choose "Extract All...".
echo   3. Click Extract and wait until it finishes (it is big: a few minutes).
echo   4. Open the folder it made, and double-click "Install Kafka" there.
echo.
pause
exit /b 1
:run
call "%~dp0install\Install.cmd" %*
CMD
sed -i 's/$/\r/' "$STAGE/KafkaTTS/Install Kafka.cmd"
if [ -n "$MODEL" ]; then
  mkdir -p "$STAGE/KafkaTTS/models/Qwen--Qwen3-TTS-12Hz-1.7B-Base"
  (cd "$MODEL" && find . -path ./.cache -prune -o -type f -print | while read -r f; do
     mkdir -p "$STAGE/KafkaTTS/models/Qwen--Qwen3-TTS-12Hz-1.7B-Base/$(dirname "$f")"
     ln -s "$MODEL/$f" "$STAGE/KafkaTTS/models/Qwen--Qwen3-TTS-12Hz-1.7B-Base/$f"
   done)
fi
if [ -n "$OFFLINE" ]; then
  # Linked, not copied: these are gigabytes, and the zip step reads through the links.
  ln -s "$OFFLINE/python" "$STAGE/KafkaTTS/python"
  mkdir -p "$STAGE/KafkaTTS/wheels"
  for w in "$OFFLINE"/wheels/*.whl; do ln -s "$w" "$STAGE/KafkaTTS/wheels/$(basename "$w")"; done
  [ -f "$OFFLINE/locked.txt" ] && grep -v '^ *#' "$OFFLINE/locked.txt" | sed '/^ *$/d' > "$STAGE/KafkaTTS/wheels/requirements-lock.txt"
  mkdir -p "$STAGE/KafkaTTS/vcredist"
  ln -s "$OFFLINE/vc_redist.x64.exe" "$STAGE/KafkaTTS/vcredist/vc_redist.x64.exe"
fi
if [ -n "$APP" ]; then
  mkdir -p "$STAGE/KafkaTTS/app"
  ln -s "$APP" "$STAGE/KafkaTTS/app/Koaxia TTS.exe"
fi
if [ -n "$RUNTIME" ]; then
  mkdir -p "$STAGE/KafkaTTS/app"
  for f in onnxruntime.dll DirectML.dll onnxruntime-licenses.txt; do ln -s "$RUNTIME/$f" "$STAGE/KafkaTTS/app/$f"; done
fi
find "$STAGE" \( -name '__pycache__' -o -name '.pytest_cache' \) -type d -prune -exec rm -rf {} +
echo "$VERSION" > "$STAGE/KafkaTTS/kit-version.txt"
(cd "$STAGE/KafkaTTS" && find -L . \( -name '__pycache__' -o -name '.pytest_cache' \) -type d -prune -o -type f ! -name kit-manifest.txt -printf '%s %P\n' | LC_ALL=C sort -k2 > kit-manifest.txt)
[ "$NAME" = KafkaTTS ] || mv "$STAGE/KafkaTTS" "$STAGE/$NAME"
rm -f "$OUT"
(cd "$STAGE" && python3 - "$OUT" "$NAME" <<'PY'
import os, sys, zipfile
out = sys.argv[1]
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as z:
    for root, dirs, files in os.walk(sys.argv[2], followlinks=True):
        dirs[:] = sorted(d for d in dirs if d not in ("__pycache__", ".pytest_cache"))
        for name in sorted(files):
            path = os.path.join(root, name)
            stored = name.endswith((".safetensors", ".whl", ".exe"))  # already compressed; storing is much faster
            z.write(path, path.replace(os.sep, "/"), compress_type=zipfile.ZIP_STORED if stored else None)
print(f"{out}: {os.path.getsize(out) / 1e6:.1f} MB")
PY
)

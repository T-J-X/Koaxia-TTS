#!/usr/bin/env bash
# Release builder only. The installed app does not start this script or need its environment.
set -euo pipefail
usage() {
    echo "usage: $0 NEW_INPUTS WINDOWS_HELPER_BUNDLE | --check-voice NEW_INPUTS" >&2
    exit 2
}
qualification=()
if [[ ${1:-} == --qualify-beta-0.1.1 ]]; then
    qualification=(--qualification-version v0.100.1)
    shift
    [[ ${1:-} != --check-voice ]] || usage
fi
[[ $# == 2 ]] || usage
cd "$(dirname "$0")/.."
helper=''
if [[ $1 == --check-voice ]]; then
    inputs=$(realpath -m "$2")
else
    [[ $1 != -* ]] || usage
    inputs=$(realpath -m "$1")
    helper=$(realpath "$2")
    [[ -d "$helper/phonemes" ]] || usage
fi
[[ ! -e "$inputs" && ! -L "$inputs" ]] || { echo "Need a fresh staging folder" >&2; exit 1; }
mkdir "$inputs"
stage=$(mktemp -d "$(dirname "$inputs")/export.XXXXXXXX")
if [[ -n $helper ]]; then
    cp -R "$helper/phonemes" "$inputs/phonemes"
fi

export NUMBA_CACHE_DIR="$stage/numba"
unset PYTHONPATH PYTHONHOME
python -m venv "$stage/build"
py="$stage/build/bin/python"
"$py" -m pip install --only-binary=:all: torch==2.8.0+cpu torchaudio==2.8.0+cpu --index-url https://download.pytorch.org/whl/cpu
"$py" -m pip install --only-binary=:all: numpy==2.5.5 scipy==1.18.1 onnx==1.24.0 onnxruntime==1.32.0 \
    transformers==4.57.6 huggingface-hub==0.36.2 tokenizers==0.22.2 safetensors==0.8.0 resampy==0.4.3 \
    soundfile==0.14.0 numba==0.68.1 llvmlite==0.50.0 cabarchive==0.2.5
"$py" -m pip install --only-binary=:all: --no-deps g2p_en==2.1.0 wordsegment==1.3.1
"$py" -I tools/fetch_sovits_weights.py --v2pro-only "$stage/public"
# Fail on any changed byte before fetching or packaging runtime files.
"$py" -u tools/native_kit.py export-voice --source "$stage/public" --out "$inputs/voice" "${qualification[@]}"
if [[ -z $helper ]]; then
    exit 0
fi
"$py" tools/kit.py runtime --out "$inputs/runtime"
"$py" - "$inputs" <<'PY'
import sys
from pathlib import Path
sys.path.insert(0, "tools")
import kit

path = Path(sys.argv[1]) / "vc_redist.x64.exe"
if kit.download(kit.VCREDIST_URL, path) != kit.read_kit_files()["vcredist/vc_redist.x64.exe"]:
    raise SystemExit("The Visual C++ redistributable has changed. Review the new version and its terms.")
PY
"$py" tools/native_notices.py "$inputs" --cache "$stage/notices" \
    --helper-source "$helper/koaxia-phonemes-source.zip"

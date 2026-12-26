# Source in Bash, after setup.sh. No changes to shell startup files.
koaxia_dev="${XDG_CACHE_HOME:-$HOME/.cache}/koaxia"
if [[ -f "$koaxia_dev/venv/bin/activate" ]]; then
    koaxia_lib=("$koaxia_dev"/venv/lib/python*/site-packages/onnxruntime/capi/libonnxruntime.so*)
    if [[ ! -f ${koaxia_lib[0]:-} ]]; then
        echo 'ONNX Runtime is missing. Run bash .agents/setup.sh.' >&2
        unset koaxia_dev koaxia_lib
        return 1
    fi
    source "$koaxia_dev/venv/bin/activate"
    export NUMBA_CACHE_DIR="$koaxia_dev/numba"
    export ORT_DYLIB_PATH="${koaxia_lib[0]}"
fi
if [[ -x "$koaxia_dev/pw/node_modules/.bin/playwright" ]]; then
    if [[ -z ${NODE_PATH:-} || ${NODE_PATH%%:*} != "$koaxia_dev/pw/node_modules" ]]; then
        export NODE_PATH="$koaxia_dev/pw/node_modules${NODE_PATH:+:$NODE_PATH}"
    fi
    export PLAYWRIGHT_BROWSERS_PATH="$koaxia_dev/browsers"
elif [[ ! -f "$koaxia_dev/venv/bin/activate" ]]; then
    echo 'Run bash .agents/setup.sh before activation.' >&2
    unset koaxia_dev
    return 1
fi
unset koaxia_dev koaxia_lib

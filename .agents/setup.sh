#!/usr/bin/env bash
# Linux development only. See AGENTS.md for activation and the optional steps.
set -euo pipefail

case ${1:-python} in
    refs)
        # A single-branch clone can omit the other heads. Keep its config, local
        # branches, history and FETCH_HEAD intact, even in a linked worktree.
        GIT_TERMINAL_PROMPT=0 git fetch --atomic --no-prune --no-tags --no-write-fetch-head --refmap= origin \
            '+refs/heads/*:refs/remotes/origin/*' 'refs/tags/kit-v*:refs/tags/kit-v*'
        exit 0
        ;;
    python|browser) ;;
    *) echo 'Usage: bash .agents/setup.sh [python|browser|refs]' >&2; exit 2 ;;
esac

dev="${XDG_CACHE_HOME:-$HOME/.cache}/koaxia"
mkdir -p "$dev"
# Two worktrees can share this cache. Only one installer writes it at a time.
exec 9>"$dev/setup.lock"
flock 9

if [[ ${1:-python} == browser ]]; then
    # Use the installer from the same package the screenshot tools load (app.yml).
    npm install --no-save --no-audit --no-fund --prefix "$dev/pw" playwright@1.63.0
    PLAYWRIGHT_BROWSERS_PATH="$dev/browsers" "$dev/pw/node_modules/.bin/playwright" install chromium
else
    mkdir -p "$dev/numba"
    py="$dev/venv/bin/python"
    if [[ ! -x "$py" || ! -f "$dev/venv/bin/activate" ]]; then
        "${PYTHON:-python3}" -I -m venv "$dev/venv"
    fi
    pip=("$py" -I -m pip --require-virtualenv install --disable-pip-version-check --no-input --quiet)
    # test_consistency imports torch at collection. CPU wheels as in sovits.yml.
    "${pip[@]}" --index-url https://download.pytorch.org/whl/cpu torch==2.16.0+cpu torchaudio==2.11.1+cpu
    # Qwen needs the Transformers version from bridge.yml.
    "${pip[@]}" transformers==4.57.3 accelerate==1.12.0 piper-tts==1.9.0 librosa soundfile einops sox \
        onnx==1.24.0 onnxruntime==1.32.0 resampy==0.4.3 huggingface_hub numpy scipy psutil pillow pytest
    # Skip Qwen's extra packages. Only the data files of the last two are used.
    "${pip[@]}" --no-deps qwen-tts==0.1.1 g2p_en==2.1.0 wordsegment==1.3.1
fi
echo 'Run source .agents/activate.sh in each Bash session.'

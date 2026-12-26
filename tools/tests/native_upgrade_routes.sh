#!/usr/bin/env bash
# Linux build host. A full checkout with the release tags and a populated Cargo cache
# can run this with CARGO_NET_OFFLINE=true. No installer or updater process is started.
set -euo pipefail
cd "$(dirname "$0")/../.."
parent=${CARGO_TARGET_DIR:-${RUNNER_TEMP:-${TMPDIR:-/tmp}}}
mkdir -p -- "$parent"
work=$(mktemp -d "$parent/upgrade-routes.XXXXXXXX")
readonly work
trap 'rm -r -- "$work"' EXIT
export CARGO_TARGET_DIR="$work/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0

check_routes() {
    local name=$1 revision=$2 src="$work/$1"
    local files=(app)
    if [[ "$name" == current ]]; then
        # Pins read by include_str! in the native installer.
        files+=(tools/kit-inputs phonemes/native/data.sha256 bridge/dist/kafka_sapi.dll.sha256)
    else
        local tag
        tag=$(git --no-replace-objects rev-parse --verify "refs/tags/$name^{commit}")
        if [[ "$tag" != "$revision" ]]; then
            echo "Expected $name at $revision, found $tag" >&2
            exit 1
        fi
    fi
    mkdir "$src"
    git --no-replace-objects archive "$revision" "${files[@]}" | tar -xf - -C "$src"
    cp install/tests/native_upgrade_routes.rs "$src/app/core/tests/"
    # git archive preserves historical timestamps. Rebuild each core even when its
    # package version and lockfile match the last one. Dependencies stay cached.
    touch "$src/app/core/src/lib.rs"
    echo "Checking $name ($revision)"
    KOAXIA_UPGRADE_FROM="$name" cargo test --locked --manifest-path "$src/app/Cargo.toml" \
        -p kafka_app_core --test native_upgrade_routes -- --nocapture
}

check_routes kit-v0.13.6 1456cf595cb7c8548489ee787d10381e9ebb2267
check_routes kit-v0.13.7 f1882d2b86da075be5c1d8cba4d6882204fd3693
check_routes kit-v0.13.8 0e5130207b9ef7e61cfae4934ae104a05cb547e1
check_routes current "$(git --no-replace-objects rev-parse --verify 'HEAD^{commit}')"

#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../../.."
export PATH=/root/.cargo/bin:$PATH
export CARGO_TARGET_DIR=/root/.cache/ptl-targets/p8
export TMPDIR=/root/.cache/ptl-targets/p8-scratch
export PTL_THREADS=1 PYTHONDONTWRITEBYTECODE=1 PTL_AOT_STATS=1
export PTL_CODE_CACHE_DIR="$TMPDIR/code-cache"
trap 'rm -rf -- "$CARGO_TARGET_DIR" "$TMPDIR"' EXIT
mkdir -p "$CARGO_TARGET_DIR" "$TMPDIR"
root=(--manifest-path potato_lang/Cargo.toml --config 'profile.release.package.potatolang.codegen-units=16')
nice -n 10 cargo build --release --offline -j 2 "${root[@]}" --lib --bin potato
nice -n 10 cargo test --release --offline -j 2 "${root[@]}" --test yukon_p8 -- --test-threads=2
nice -n 10 python3 scripts/p5-parity.py --binary "$CARGO_TARGET_DIR/release/potato" --bake --scratch "$TMPDIR" --output potato_lang/tests/yukon_p8/parity-results.json
nice -n 10 python3 bench/native/run.py --binary "$CARGO_TARGET_DIR/release/potato" --scratch "$TMPDIR"
nice -n 10 python3 bench/native/report.py

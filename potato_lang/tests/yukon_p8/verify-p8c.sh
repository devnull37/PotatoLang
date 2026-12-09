#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../../.."
export PATH=/root/.cargo/bin:$PATH
export CARGO_TARGET_DIR=/root/.cache/ptl-targets/p8c
export TMPDIR=/root/.cache/ptl-targets/p8c-scratch
export PTL_THREADS=1 PYTHONDONTWRITEBYTECODE=1 PTL_AOT_STATS=1
export PTL_CODE_CACHE_DIR="$TMPDIR/code-cache"
trap 'rm -rf -- "$CARGO_TARGET_DIR" "$TMPDIR"' EXIT
mkdir -p "$CARGO_TARGET_DIR" "$TMPDIR"
root=(--manifest-path potato_lang/Cargo.toml --config 'profile.release.package.potatolang.codegen-units=16')
result=potato_lang/tests/yukon_p8
nice -n 10 cargo build --release --offline -j 2 "${root[@]}" --lib --bin potato
nice -n 10 cargo test --release --offline -j 2 "${root[@]}" --test yukon_p8 -- --test-threads=2
nice -n 10 cargo check --offline --no-default-features -j 2 "${root[@]}"
nice -n 10 taskset -c 0-5 python3 scripts/p5-parity.py --binary "$CARGO_TARGET_DIR/release/potato" --bake --scratch "$TMPDIR" --output "$result/p8c-parity-results.json"
nice -n 10 python3 bench/native/startup.py --binary "$CARGO_TARGET_DIR/release/potato" --scratch "$TMPDIR" --output "$result/p8c-startup.json"
F=bench/native/fair
nice -n 10 python3 bench/native/run.py --binary "$CARGO_TARGET_DIR/release/potato" --scratch "$TMPDIR" --cpu 7 --fixtures "$F" --inputs "$F/inputs-short.json" --output "$result/p8c-fair-short.json"
nice -n 10 python3 bench/native/run.py --binary "$CARGO_TARGET_DIR/release/potato" --scratch "$TMPDIR" --cpu 7 --fixtures "$F" --inputs "$F/inputs-long.json" --languages ptl,c,rust,c_checked,rust_checked --skip-vm-parity --min-c-ms 300 --samples 9 --output "$result/p8c-fair-long.json"
nice -n 10 python3 bench/native/long.py --output "$TMPDIR/long"
nice -n 10 python3 bench/native/run.py --binary "$CARGO_TARGET_DIR/release/potato" --scratch "$TMPDIR" --cpu 7 --fixtures "$TMPDIR/long" --languages ptl,c,rust --skip-vm-parity --min-c-ms 300 --output "$result/p8c-long.json"
nice -n 10 python3 bench/native/inspect.py --binary "$CARGO_TARGET_DIR/release/potato" --scratch "$TMPDIR" --output "$result/p8c-generated"
nice -n 10 python3 bench/native/report-p8c.py

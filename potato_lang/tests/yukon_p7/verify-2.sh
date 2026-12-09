#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../../.."
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR=/root/.cache/ptl-targets/p7b
export TMPDIR="$CARGO_TARGET_DIR/scratch"
export PTL_CODE_CACHE_DIR="$TMPDIR/verification-code-cache"
export PTL_THREADS=1 PYTHONDONTWRITEBYTECODE=1 PTL_JIT_CACHE=1 PTL_JIT_THREADS=1
mkdir -p "$TMPDIR"
out=potato_lang/tests/yukon_p7
root=(--manifest-path potato_lang/Cargo.toml --config profile.release.package.potatolang.codegen-units=16 --config profile.release.strip=false --config profile.release.debug=1)
nice -n 10 cargo test --release --offline -j 2 "${root[@]}" --test yukon_vm --test yukon_r4 --test yukon_p5 --test yukon_p6 --test yukon_p7 -- --test-threads=2 > "$out/targeted-2.log" 2>&1
nice -n 10 cargo test --release --offline -j 2 --manifest-path ptl_jit/Cargo.toml --config profile.release.codegen-units=1 --config profile.release.debug=1 -- --test-threads=2 > "$out/jit-release-2.log" 2>&1
nice -n 10 cargo test --release --offline -j 2 "${root[@]}" --no-default-features --test yukon_vm --test yukon_r4 --test yukon_p5 --test yukon_p6 --test yukon_p7 -- --test-threads=2 > "$out/no-feature-2.log" 2>&1
nice -n 10 cargo build --release --offline -j 2 "${root[@]}" --bin potato --example p5_fuzz > "$out/build-final-2.log" 2>&1
PTL_JIT_CACHE=0 PTL_JIT_THREADS=0 nice -n 10 cargo test --release --offline -j 2 "${root[@]}" --test yukon_p7 -- --test-threads=2 > "$out/ambient-cache-disabled-2.log" 2>&1
nice -n 10 python3 scripts/p5-parity.py --binary "$CARGO_TARGET_DIR/release/potato" --output "$out/parity-results-2.json" > "$out/parity-2.log" 2>&1
nice -n 10 python3 scripts/p5-parity.py --binary "$CARGO_TARGET_DIR/release/potato" --output "$out/parity-warm-results-2.json" > "$out/parity-warm-2.log" 2>&1
nice -n 10 python3 scripts/fuzz-yukon-jit.py --binary "$CARGO_TARGET_DIR/release/examples/p5_fuzz" --count 10000 --seed 20533 > "$out/fuzz-2.log" 2>&1
POTATO_BIN="$CARGO_TARGET_DIR/release/potato" nice -n 10 python3 scripts/fuzz-vm.py --count 2000 --seed 20533 --focus all --jobs 2 --timeout 10 --out "$TMPDIR/fuzz-vm" > "$out/fuzz-vm-2.log" 2>&1

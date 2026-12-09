#!/usr/bin/env bash
# P6c verification: standalone JIT tests, root release suites, corpus parity (normal and
# forced early tier-up), JIT differential fuzzers and VM fuzzing. Low priority, -j 1.
set -eu
cd "$(dirname "$0")/../../.."
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR=/root/.cache/ptl-targets/p6c
S=/root/.cache/ptl-targets/p6c-scratch
export TMPDIR="$S" PTL_THREADS=1 PYTHONDONTWRITEBYTECODE=1
mkdir -p "$S/out"; out=potato_lang/tests/yukon_p6
root=(--manifest-path potato_lang/Cargo.toml --config 'profile.release.codegen-units=16')
nice -n 10 cargo build --release -j 1 "${root[@]}" --bin potato --example p5_fuzz --example p6_measure > "$S/out/build.log" 2>&1
cp "$CARGO_TARGET_DIR/release/potato" "$S/potato-final"; cp "$CARGO_TARGET_DIR/release/examples/p5_fuzz" "$S/p5_fuzz-final"
nice -n 10 cargo test -j 1 --manifest-path ptl_jit/Cargo.toml -- --test-threads=2 > "$out/p6c-jit-tests.log" 2>&1
nice -n 10 cargo test --release -j 1 "${root[@]}" --test yukon_p4 --test yukon_p5 --test yukon_p6 --test yukon_p7 --test yukon_p10 --test yukon_m6 --test yukon_vm --test yukon_r4 -- --test-threads=2 > "$out/p6c-root-tests.log" 2>&1
export PTL_CODE_CACHE_DIR="$S/code-cache-parity"
nice -n 10 python3 scripts/p5-parity.py --binary "$S/potato-final" --output "$out/p6c-parity.json" > "$out/p6c-parity.log" 2>&1
PTL_TIER_AFTER=1,1 PTL_JIT_THREADS=0 PTL_JIT_CACHE=0 nice -n 10 python3 scripts/p5-parity.py --binary "$S/potato-final" --output "$out/p6c-parity-eager.json" > "$out/p6c-parity-eager.log" 2>&1
PTL_JIT_CACHE=0 PTL_JIT_THREADS=0 nice -n 10 python3 scripts/fuzz-yukon-jit.py --binary "$S/p5_fuzz-final" --count 100000 --seed 20533 > "$out/p6c-fuzz.log" 2>&1
PTL_TIER_AFTER=1,1 PTL_JIT_CACHE=0 PTL_JIT_THREADS=0 nice -n 10 python3 scripts/fuzz-yukon-jit.py --binary "$S/p5_fuzz-final" --count 50000 --seed 777 > "$out/p6c-fuzz-eager.log" 2>&1
nice -n 10 python3 "$out/fuzz-loops.py" --binary "$S/potato-final" --count 6000 --seed 1 --jobs 2 --out "$S/out/loops-a" > "$out/p6c-fuzz-loops.log" 2>&1
nice -n 10 python3 "$out/fuzz-loops.py" --binary "$S/potato-final" --count 3000 --seed 100000 --jobs 2 --eager 1,3 --out "$S/out/loops-b" > "$out/p6c-fuzz-loops-mid.log" 2>&1
POTATO_BIN="$S/potato-final" nice -n 10 python3 scripts/fuzz-vm.py --count 1500 --seed 20533 --jobs 2 --out "$S/out/fuzz-vm" > "$out/p6c-fuzz-vm.log" 2>&1

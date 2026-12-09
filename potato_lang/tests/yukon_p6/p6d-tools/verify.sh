#!/usr/bin/env bash
# Invoke this sequential verification job through PTL_AGENT=p6d ptl-slot.
set -eu
cd /root/PotatoLang
S=/root/.cache/ptl-targets/p6d-scratch
export CARGO_TARGET_DIR=/root/.cache/ptl-targets/p6d TMPDIR="$S"
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 CARGO_PROFILE_RELEASE_STRIP=symbols
export PTL_JIT_TEST_SCRATCH="$S" PTL_THREADS=1 PYTHONDONTWRITEBYTECODE=1
export PTL_CODE_CACHE_DIR="$S/verification-cache"
mkdir -p "$S/target-tests" "$S/cargo-tmp"
# Existing suites place temporary files under these Cargo locations.
test -e "$CARGO_TARGET_DIR/scratch" || ln -s "$S/target-tests" "$CARGO_TARGET_DIR/scratch"
test -e "$CARGO_TARGET_DIR/tmp" || ln -s "$S/cargo-tmp" "$CARGO_TARGET_DIR/tmp"
taskset -c 7 python3 potato_lang/tests/yukon_p6/p6d-tools/timing.py "$S/potato-round2" "$S" > "$S/compile-times.log" 2>&1
/root/.cargo/bin/cargo test --manifest-path ptl_jit/Cargo.toml --release -j 1 -- --test-threads=2 > "$S/jit-tests.log" 2>&1
/root/.cargo/bin/cargo build --manifest-path potato_lang/Cargo.toml --release -j 1 --bin potato --example p5_fuzz > "$S/build-final.log" 2>&1
cp "$CARGO_TARGET_DIR/release/potato" "$S/potato-final"
cp "$CARGO_TARGET_DIR/release/examples/p5_fuzz" "$S/p5-fuzz-final"
/root/.cargo/bin/cargo test --manifest-path potato_lang/Cargo.toml --release -j 1 --test yukon_p4 --test yukon_p5 --test yukon_p6 --test yukon_p7 --test yukon_p10 --test yukon_threads -- --test-threads=2 > "$S/root-tests.log" 2>&1
python3 scripts/p5-parity.py --binary "$S/potato-final" --output "$S/parity.json" > "$S/parity.log" 2>&1
python3 scripts/p5-parity.py --binary "$S/potato-final" --output "$S/parity-warm.json" > "$S/parity-warm.log" 2>&1
PTL_TIER_AFTER=1,1 PTL_JIT_THREADS=0 PTL_JIT_CACHE=0 python3 scripts/p5-parity.py --binary "$S/potato-final" --output "$S/parity-eager.json" > "$S/parity-eager.log" 2>&1
PTL_JIT_CACHE=0 PTL_JIT_THREADS=0 python3 scripts/fuzz-yukon-jit.py --binary "$S/p5-fuzz-final" --count 100000 --seed 20533 > "$S/fuzz.log" 2>&1
PTL_TIER_AFTER=1,1 PTL_JIT_CACHE=0 PTL_JIT_THREADS=0 python3 scripts/fuzz-yukon-jit.py --binary "$S/p5-fuzz-final" --count 50000 --seed 777 > "$S/fuzz-eager.log" 2>&1
python3 potato_lang/tests/yukon_p6/fuzz-loops.py --binary "$S/potato-final" --count 6000 --seed 1 --jobs 2 --out "$S/loops" > "$S/fuzz-loops.log" 2>&1
python3 potato_lang/tests/yukon_p6/fuzz-loops.py --binary "$S/potato-final" --count 3000 --seed 100000 --jobs 2 --eager 1,3 --out "$S/loops-mid" > "$S/fuzz-loops-mid.log" 2>&1
taskset -c 7 python3 potato_lang/tests/yukon_p6/p6d-tools/measure.py "$S" "$S/final.json" "before=$S/potato-round2@warm+integer+ranges+bounds,after=$S/potato-final" 7 > "$S/final.log" 2>&1

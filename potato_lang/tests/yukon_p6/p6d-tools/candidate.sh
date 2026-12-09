#!/usr/bin/env bash
# Invoke this whole sequential job through PTL_AGENT=p6d ptl-slot.
set -eu
cd /root/PotatoLang
S=/root/.cache/ptl-targets/p6d-scratch
export CARGO_TARGET_DIR=/root/.cache/ptl-targets/p6d TMPDIR="$S"
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 CARGO_PROFILE_RELEASE_STRIP=symbols
export PTL_JIT_TEST_SCRATCH="$S" PTL_THREADS=1 PYTHONDONTWRITEBYTECODE=1
/root/.cargo/bin/cargo test --manifest-path ptl_jit/Cargo.toml --release -j 1 --test p6d -- --test-threads=2 > "$S/test-p6d.log" 2>&1
/root/.cargo/bin/cargo build --manifest-path potato_lang/Cargo.toml --release -j 1 --bin potato --example p5_fuzz > "$S/build-candidate.log" 2>&1
cp "$CARGO_TARGET_DIR/release/potato" "$S/potato-candidate"
cp "$CARGO_TARGET_DIR/release/examples/p5_fuzz" "$S/p5-fuzz-candidate"
taskset -c 7 python3 potato_lang/tests/yukon_p6/p6d-tools/dump.py "$S/potato-candidate" "$S" > "$S/dump-counts.log" 2>&1
configs="before=$S/potato-candidate@warm+integer+ranges+bounds,after=$S/potato-candidate,no-warm=$S/potato-candidate@warm,no-ranges=$S/potato-candidate@ranges,no-bounds=$S/potato-candidate@bounds,no-compare=$S/potato-candidate@compare,no-multiply=$S/potato-candidate@multiply"
taskset -c 7 python3 potato_lang/tests/yukon_p6/p6d-tools/measure.py "$S" "$S/candidate.json" "$configs" 7 > "$S/candidate.log" 2>&1

#!/usr/bin/env bash
set -eu
cd "$(dirname "$0")/../../.."
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR=/root/.cache/ptl-targets/p6
export TMPDIR="$CARGO_TARGET_DIR/scratch" PTL_THREADS=1 PYTHONDONTWRITEBYTECODE=1
mkdir -p "$TMPDIR"
out=potato_lang/tests/yukon_p6
root=(--manifest-path potato_lang/Cargo.toml --config 'profile.release.package.potatolang.codegen-units=16')
nice -n 10 cargo build --release --offline -j 2 "${root[@]}" --bin potato --example p6_measure --example p5_fuzz > "$out/final-build.log" 2>&1
cp "$CARGO_TARGET_DIR/release/potato" "$TMPDIR/potato-after"
nice -n 10 cargo test --release --offline -j 2 "${root[@]}" --test yukon_p4 --test yukon_p5 --test yukon_p6 --test yukon_vm --test yukon_r4 -- --test-threads=2 > "$out/final-targeted.log" 2>&1
nice -n 10 cargo test --release --offline -j 2 --manifest-path ptl_jit/Cargo.toml --config profile.release.codegen-units=1 --config profile.release.strip=true -- --test-threads=2 > "$out/jit-release.log" 2>&1
nice -n 10 cargo test --release --offline -j 2 --manifest-path ptl_vm/Cargo.toml --config profile.release.codegen-units=1 --config profile.release.strip=true -- --test-threads=2 > "$out/vm-release.log" 2>&1
nice -n 10 cargo test --release --offline -j 2 "${root[@]}" --no-default-features --test yukon_vm --test yukon_r4 --test yukon_p5 --test yukon_p6 -- --test-threads=2 > "$out/no-feature.log" 2>&1

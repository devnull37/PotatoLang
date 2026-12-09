#!/bin/sh
# Runs the JIT, C (gcc -O2, plain and checked) and python3 benchmarks.
set -e
cd "$(dirname "$0")"
OUT=${TMPDIR:-/tmp}/ptl_jit_bench
mkdir -p "$OUT"
echo "== ptl_jit (Cranelift, opt_level=speed)"
(cd .. && cargo run --release --quiet --example bench)
echo "== C gcc -O2"
gcc -O2 bench.c -o "$OUT/bench_c" -lm && "$OUT/bench_c"
echo "== C gcc -O2 -DCHECKED (same overflow/finite checks as the JIT)"
gcc -O2 -DCHECKED bench.c -o "$OUT/bench_c_checked" -lm && "$OUT/bench_c_checked"
echo "== python3 $(python3 -c 'import sys; print(sys.version.split()[0])')"
python3 bench.py

#!/usr/bin/env bash
set -eu
cd "$(dirname "$0")/../../.."
export CARGO_TARGET_DIR=/root/.cache/ptl-targets/p6
export TMPDIR="$CARGO_TARGET_DIR/scratch" PTL_THREADS=1 PYTHONDONTWRITEBYTECODE=1
out=potato_lang/tests/yukon_p6
before="$TMPDIR/potato-before"
after="$TMPDIR/potato-after"
example="$CARGO_TARGET_DIR/release/examples"
nice -n 10 taskset -c 7 "$example/p6_measure" > "$out/warm.log" 2>&1
nice -n 10 taskset -c 7 "$example/p6_measure" --coverage > "$out/coverage.log" 2>&1
nice -n 10 python3 scripts/p5-parity.py --binary "$after" --output "$out/parity-results.json" > "$out/parity.log" 2>&1
nice -n 10 taskset -c 7 python3 scripts/fuzz-yukon-jit.py --binary "$example/p5_fuzz" --count 1000 --seed 20533 > "$out/fuzz-smoke.log" 2>&1
nice -n 10 python3 bench/perf/p5.py --binary "$after" --runs 7 --cpu 7 --timeout 60 --json "$out/perf-after.json" > "$out/perf-after.log" 2>&1
nice -n 10 python3 bench/speed/p5.py --binary "$after" --runs 7 --cpu 7 --timeout 60 --json "$out/speed-after.json" > "$out/speed-after.log" 2>&1
nice -n 10 python3 bench/perf/p6.py --before "$before" --after "$after" --runs 7 --cpu 7 --json "$out/numeric.json" > "$out/numeric.log" 2>&1
nice -n 10 taskset -c 7 python3 scripts/fuzz-yukon-jit.py --binary "$example/p5_fuzz" --count 100000 --seed 20533 > "$out/fuzz.log" 2>&1

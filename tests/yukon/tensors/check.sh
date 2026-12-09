#!/usr/bin/env bash
set -eu
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
cargo_bin=${M3_CARGO:-$HOME/.cargo/bin/cargo}
python_bin=${M3_PYTHON:-python3}
build_dir=${M3_TARGET_DIR:-/tmp/ptl-m3-acceptance-target}
"$cargo_bin" test --manifest-path ptl_rt/Cargo.toml
python3 scripts/gen-m3-signatures.py --check
python3 scripts/gen-r2-builtins.py --check
"$cargo_bin" build --manifest-path tests/yukon/tensors/runner/Cargo.toml --target-dir "$build_dir"
"$build_dir/debug/yukon-m3-acceptance" --goldens tests/yukon/tensors/golden
"$python_bin" tests/yukon/tensors/numpy_diff.py --runner "$build_dir/debug/yukon-m3-acceptance"

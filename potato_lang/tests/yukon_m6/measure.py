#!/usr/bin/env python3
"""M6 ML comparison; binaries built separately, seven processes per engine."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import statistics
import subprocess
import time

ROOT = Path(__file__).resolve().parents[3]
EXAMPLES = ["linear_regression", "mlp", "cnn", "char_bigram", "kmeans"]

def main():
    p = argparse.ArgumentParser()
    p.add_argument("--before", type=Path, required=True)
    p.add_argument("--after", type=Path)
    p.add_argument("--report", type=Path, required=True)
    a = p.parse_args()
    engines = [("before", a.before, "jit")]
    if a.after: engines += [("after", a.after, "jit"), ("vm", a.after, "vm")]
    env = dict(os.environ, PTL_THREADS="2", OMP_NUM_THREADS="2", OPENBLAS_NUM_THREADS="2",
               PYTHONDONTWRITEBYTECODE="1", PTL_JIT_CACHE="0", PTL_JIT_THREADS="0")
    rows = []
    for name in EXAMPLES:
        row = {"example": name, "engines": {}}
        expected = None
        samples = {key: [] for key, _, _ in engines}
        for n in range(7):
            for key, binary, tier in engines[n % len(engines):] + engines[:n % len(engines)]:
                start = time.perf_counter()
                out = subprocess.run([str(binary), "run", f"examples/ml/{name}.ptl", "--tier", tier],
                    cwd=ROOT, env=env, capture_output=True, text=True, timeout=60)
                seconds = time.perf_counter() - start
                assert out.returncode == 0, (name, key, out.stdout, out.stderr)
                if expected is None: expected = out.stdout
                assert expected == out.stdout, (name, key, "stdout divergence", expected, out.stdout)
                samples[key].append(seconds)
        for key, binary, tier in engines:
            stats = subprocess.run([str(binary), "run", f"examples/ml/{name}.ptl", "--tier", tier],
                cwd=ROOT, env=dict(env, PTL_JIT_STATS="1"), capture_output=True, text=True, timeout=60)
            row["engines"][key] = {"raw_s": samples[key], "best_s": min(samples[key]),
                "median_s": statistics.median(samples[key]), "native_stats": stats.stderr.strip()}
        row["stdout"] = expected
        rows.append(row)
        print(name, {k: (round(min(v)*1000,3), round(statistics.median(v)*1000,3)) for k,v in samples.items()}, flush=True)
    report = {"threads": 2, "runs": 7, "cache": "off", "load": os.getloadavg(), "rows": rows,
        "binaries": {key: hashlib.sha256(binary.read_bytes()).hexdigest() for key,binary,_ in engines},
        "sources": {n: hashlib.sha256((ROOT/f"examples/ml/{n}.ptl").read_bytes()).hexdigest() for n in EXAMPLES}}
    a.report.write_text(json.dumps(report, indent=2)+"\n")

if __name__ == "__main__": main()

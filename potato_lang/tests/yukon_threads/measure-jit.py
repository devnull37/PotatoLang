#!/usr/bin/env python3
"""Run through ptl-slot. Keep all generated inputs/logs under --scratch; at most 4 workers."""
import argparse
import json
import os
from pathlib import Path
import statistics
import subprocess
import time

parser = argparse.ArgumentParser()
parser.add_argument("--binary", required=True)
parser.add_argument("--scratch", required=True)
parser.add_argument("--output", required=True)
parser.add_argument("--iterations", type=int, default=1_000_000)
parser.add_argument("--resume", action="store_true")
args = parser.parse_args()
scratch = Path(args.scratch)
scratch.mkdir(parents=True, exist_ok=True)
report = {"iterations": args.iterations, "samples": 3, "cpu": os.cpu_count(), "rows": [], "spawn": []}
if args.resume and Path(args.output).exists():
    report = json.loads(Path(args.output).read_text())
    assert report["iterations"] == args.iterations

numeric = f"""fn work(n: int) -> int
    var total: int = 0
    for i in range({args.iterations})
        total += (i * (n + 1)) % 97
    end
    return total
end
let items = range(8)
"""
reduction = """fn work(xs: list[int]) -> int
    var total: int = 0
    for round in range(4096)
        for x in xs
            total += x
        end
    end
    return total
end
var items: list[list[int]] = []
for k in range(8)
    items.append(list(range(256)))
end
"""

def execute(name, source, threads, native, tier="jit", cold=False, stats=False):
    path = scratch / (name + ".ptl")
    path.write_text(source)
    env = dict(os.environ, PTL_THREADS=str(threads), PTL_THREADS_JIT=str(int(native)),
               PTL_THREADS_COLD=str(int(cold)), PTL_JIT_THREADS="0", PTL_JIT_CACHE="0",
               PTL_TIER_AFTER="1000,10000")
    if stats:
        env["PTL_JIT_STATS"] = "1"
    else:
        env.pop("PTL_JIT_STATS", None)
    start = time.perf_counter()
    out = subprocess.run([args.binary, "run", str(path), "--tier", tier], env=env,
                         capture_output=True, text=True, timeout=300)
    (scratch / (name + ".stdout")).write_text(out.stdout)
    (scratch / (name + ".stderr")).write_text(out.stderr)
    if out.returncode:
        raise RuntimeError(f"{name}: {out.returncode}\n{out.stdout}\n{out.stderr}")
    return out.stdout.splitlines(), time.perf_counter() - start

modes = [("vm-threads", False, [1, 2, 4]), ("jit-threads", True, [1, 2, 4]), ("serial-jit", True, [1])]
workloads = [("numeric", numeric, modes), ("typed-reduction", reduction, modes),
             # Longer native-only run separates compute scaling from millisecond-scale overhead.
             ("typed-reduction-long", reduction.replace("range(4096)", "range(65536)"), modes[1:])]
for workload, prefix, workload_modes in workloads:
    expected = None
    for mode, native, counts in workload_modes:
        if mode == "serial-jit":
            compute = """    var got: list[int] = []
    for item in items
        got.append(work(item))
    end
"""
        else:
            compute = "    let got = par_map(work, items)\n"
        # One untimed pass compiles/tier-ups and warms workers; collect three kernel times.
        source = prefix + "for trial in range(4)\n    let start = time.perf_counter()\n" + compute + """    let elapsed = (time.perf_counter() - start) * 1000.0
    if trial > 0
        print(elapsed, sum(got))
    end
end
"""
        for threads in counts:
            existing = next((r for r in report["rows"] if (r["workload"], r["mode"], r["threads"]) == (workload, mode, threads)), None)
            if existing is not None:
                expected = existing["result"]
                continue
            name = f"{workload}-{mode}-{threads}"
            lines, wall = execute(name, source, threads, native)
            pairs = [line.split() for line in lines]
            results = [p[-1] for p in pairs]
            if expected is None:
                expected = results[0]
            assert results == [expected] * 3, (name, results, expected)
            times = [float(p[0]) for p in pairs]
            row = dict(workload=workload, mode=mode, threads=threads,
                       milliseconds=times, median_ms=statistics.median(times),
                       wall_seconds=wall, result=expected)
            report["rows"].append(row)
            print(json.dumps(row), flush=True)
            Path(args.output).write_text(json.dumps(report, indent=2) + "\n")

for functions in [0, 300]:
    prefix = "".join(f"fn unused{k}(x: int) -> int\n    return x + {k}\nend\n" for k in range(functions))
    source = prefix + """fn inc(x: int) -> int
    return x + 1
end
let first = time.perf_counter()
let first_handle = spawn inc(41)
print(first_handle.join(), (time.perf_counter() - first) * 1000.0)
let warm = time.perf_counter()
var checksum: int = 0
for k in range(50)
    let h = spawn inc(k)
    checksum += h.join()
end
print(checksum, (time.perf_counter() - warm) * 1000.0 / 50.0)
"""
    for native in [False, True]:
        if any(r["extra_functions"] == functions and r["mode"] == ("jit" if native else "vm") for r in report["spawn"]):
            continue
        samples = []
        for run in range(3):
            lines, _ = execute(f"spawn-{functions}-{int(native)}-{run}", source, 4, native)
            pairs = [line.split() for line in lines]
            assert [p[0] for p in pairs] == ["42", "1275"]
            samples.append([float(p[1]) for p in pairs])
        row = dict(extra_functions=functions, mode="jit" if native else "vm", milliseconds=samples,
                   first_ms=statistics.median(s[0] for s in samples),
                   warm_ms=statistics.median(s[1] for s in samples))
        report["spawn"].append(row)
        print(json.dumps(row), flush=True)
        Path(args.output).write_text(json.dumps(report, indent=2) + "\n")

#!/usr/bin/env python3
"""Reproducible cross-language performance suite for Yukon (E1)."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
CRATE = ROOT / "potato_lang"
DEFAULT_POTATO = CRATE / "target" / "release" / ("potato.exe" if os.name == "nt" else "potato")
COUNT = 7
THREAD_VARS = ("OMP_NUM_THREADS", "OPENBLAS_NUM_THREADS", "MKL_NUM_THREADS", "NUMEXPR_NUM_THREADS")


def call(cmd, *, timeout=3600, check=True, env=None):
    try:
        p = subprocess.run(cmd, cwd=ROOT, env=env, stdout=subprocess.PIPE,
                           stderr=subprocess.PIPE, timeout=timeout)
    except subprocess.TimeoutExpired as exc:
        raise RuntimeError(f"timed out after {timeout}s: {' '.join(map(str, cmd))}") from exc
    if check and p.returncode:
        raise RuntimeError(f"command failed ({p.returncode}): {' '.join(map(str, cmd))}\n"
                           f"{p.stderr.decode(errors='replace')[-1500:]}")
    return p


def runner_env():
    env = os.environ.copy()
    env.update({"NO_COLOR": "1", "PYTHONHASHSEED": "0"})
    for key in THREAD_VARS:
        env[key] = "1"
    return env


def with_cpu(cmd, cpu):
    taskset = shutil.which("taskset")
    if cpu is not None and taskset:
        return [taskset, "-c", str(cpu), *map(str, cmd)]
    if cpu is not None and not taskset:
        raise RuntimeError("--cpu requires taskset on this host")
    return list(map(str, cmd))


def sample(cmd, *, timeout, env, cpu=None):
    """Measure one fresh process; `/usr/bin/time` supplies child peak RSS."""
    timer = "/usr/bin/time" if Path("/usr/bin/time").exists() else None
    full = with_cpu(cmd, cpu)
    rss = None
    if timer:
        full = [timer, "-f", "PTL_PERF_RSS_KB=%M", "--", *full]
    start = time.perf_counter()
    p = call(full, timeout=timeout, check=False, env=env)
    wall = time.perf_counter() - start
    stderr = p.stderr.decode(errors="replace")
    for line in stderr.splitlines():
        if line.startswith("PTL_PERF_RSS_KB="):
            try:
                rss = int(line.partition("=")[2])
            except ValueError:
                pass
    clean_stderr = "\n".join(x for x in stderr.splitlines() if not x.startswith("PTL_PERF_RSS_KB="))
    if p.returncode:
        raise RuntimeError(f"run failed ({p.returncode}): {' '.join(map(str, cmd))}\n{clean_stderr[-1500:]}")
    return {"wall_s": wall, "peak_rss_kb": rss, "allocations": None,
            "stdout": p.stdout.decode(errors="replace"), "stderr": clean_stderr}


def summarize(cmd, runs, *, timeout, env, cpu=None):
    samples = [sample(cmd, timeout=timeout, env=env, cpu=cpu) for _ in range(runs)]
    times = [x["wall_s"] for x in samples]
    rss = [x["peak_rss_kb"] for x in samples if x["peak_rss_kb"] is not None]
    return {"runs": times, "best_s": min(times), "median_s": statistics.median(times),
            "peak_rss_kb": max(rss) if rss else None, "allocations": None,
            "stdout": samples[-1]["stdout"]}


def instruction_count(cmd, *, timeout, env, cpu=None):
    perf = shutil.which("perf")
    if not perf:
        return {"instructions": None, "perf_reason": "perf not installed"}
    full = with_cpu(cmd, cpu)
    p = subprocess.run([perf, "stat", "-x,", "-e", "instructions", "--", *full],
                       cwd=ROOT, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                       timeout=timeout)
    err = p.stderr.decode(errors="replace")
    if p.returncode:
        return {"instructions": None, "perf_reason": err.strip()[-500:] or f"perf exited {p.returncode}"}
    for line in err.splitlines():
        parts = line.split(",")
        if len(parts) > 2 and parts[2].strip() == "instructions":
            try:
                return {"instructions": int(parts[0].replace(" ", "")), "perf_reason": None}
            except ValueError:
                break
    return {"instructions": None, "perf_reason": "perf output did not contain an instruction count"}


def build_potato(path, no_build):
    if not no_build:
        call(["cargo", "build", "--release", "--quiet"], timeout=1800)
    if not path.is_file():
        raise RuntimeError(f"potato binary not found: {path} (build it or pass --potato)")
    p = call([str(path), "--version"], timeout=10, env=runner_env())
    return p.stdout.decode(errors="replace").strip() or p.stderr.decode(errors="replace").strip()


def compile_c(source, dest, cc, env):
    t0 = time.perf_counter()
    p = call([cc, "-O3", "-DNDEBUG", "-std=c11", str(source), "-o", str(dest)],
             timeout=180, env=env)
    return time.perf_counter() - t0


def compile_big_sources(temp):
    """Generate equivalent deterministic 20k-line sources for each available frontend."""
    ptl = temp / "compile_big.ptl"
    py = temp / "compile_big.py"
    c = temp / "compile_big.c"
    ptl.write_text("".join(f"let bench_value_{i} = {i}\n" for i in range(20_000)) + "say 0\n", encoding="utf-8")
    py.write_text("".join(f"bench_value_{i} = {i}\n" for i in range(20_000)) + "print(0)\n", encoding="utf-8")
    c.write_text("#include <stdio.h>\nint main(void) {\n" +
                  "".join(f"  volatile long bench_value_{i} = {i}; (void)bench_value_{i};\n" for i in range(20_000)) +
                  "  puts(\"0\");\n}\n", encoding="utf-8")
    return ptl, py, c


def load_manifest():
    return json.loads((HERE / "manifest.json").read_text(encoding="utf-8"))["benchmarks"]


def run_suite(args):
    potato = Path(args.potato).resolve()
    version = build_potato(potato, args.no_build)
    cc = shutil.which(args.cc)
    env = runner_env()
    manifest = load_manifest()
    selected = set(args.only.split(",")) if args.only else None
    unknown = (selected or set()) - {b["name"] for b in manifest}
    if unknown:
        raise RuntimeError("unknown benchmark(s): " + ", ".join(sorted(unknown)))
    rows, parity_failures = [], []
    with tempfile.TemporaryDirectory(prefix="ptl-perf-") as temp:
        temp = Path(temp)
        for b in manifest:
            if selected and b["name"] not in selected:
                continue
            name = b["name"]
            row = {"benchmark": name, "size": b["size"], "stress": b["stress"], "tiers": {},
                   "status": b.get("status", "ready")}
            ptl_source = HERE / b["ptl"] if b.get("ptl") else None
            py_source = HERE / b["python"] if b.get("python") else None
            c_source = HERE / b["c"] if b.get("c") else None
            if name == "compile_big":
                ptl_source, py_source, c_source = compile_big_sources(temp)
            native = temp / f"{name}-c"
            if c_source and cc:
                row["c_compile_s"] = compile_c(c_source, native, cc, env)
            elif c_source:
                row["c_compile_s"] = None
                row["c_unavailable"] = f"C compiler not found: {args.cc}"

            commands = {}
            if py_source:
                commands["python"] = [sys.executable, str(py_source)]
            if c_source and cc:
                commands["c"] = [str(native)]
            if ptl_source:
                commands["ptl_untyped"] = [str(potato), "run", str(ptl_source)]
                row["tiers"]["ptl_typed"] = {"available": False,
                                               "reason": "typed execution requires Yukon F8/P4"}
            else:
                row["tiers"]["ptl_untyped"] = {"available": False,
                                                  "reason": b.get("status", "no ptl source yet")}
                row["tiers"]["ptl_typed"] = {"available": False,
                                                "reason": b.get("status", "no typed ptl source yet")}
            if name == "compile_big":
                # Compilation/checking is deliberately reported outside execution time.
                py_compile_start = time.perf_counter()
                py_compile = call([sys.executable, "-m", "py_compile", str(py_source)],
                                  timeout=args.timeout, check=False, env=env)
                row["python_compile_s"] = time.perf_counter() - py_compile_start
                row["python_compile_exit"] = py_compile.returncode
                check_start = time.perf_counter()
                check = call([str(potato), "check", str(ptl_source)], timeout=args.timeout,
                             check=False, env=env)
                row["ptl_compile_s"] = time.perf_counter() - check_start
                row["ptl_check_exit"] = check.returncode
            elif ptl_source:
                check_start = time.perf_counter()
                check = call([str(potato), "check", str(ptl_source)], timeout=args.timeout,
                             check=False, env=env)
                row["ptl_compile_s"] = time.perf_counter() - check_start
                row["ptl_check_exit"] = check.returncode

            outputs = {}
            for tier, cmd in commands.items():
                try:
                    one = sample(cmd, timeout=args.timeout, env=env, cpu=args.cpu)
                    outputs[tier] = one["stdout"]
                    row["tiers"][tier] = {"available": True, "parity": None}
                except RuntimeError as exc:
                    row["tiers"][tier] = {"available": False, "reason": str(exc)}
            expected = next(iter(outputs.values()), None)
            parity = bool(outputs) and all(value == expected for value in outputs.values())
            row["stdout_parity"] = parity if len(outputs) > 1 else None
            for tier, output in outputs.items():
                row["tiers"][tier]["parity"] = (output == expected) if expected is not None else None
            if len(outputs) > 1 and not parity:
                parity_failures.append(name)
            # Never benchmark a semantically divergent implementation.
            if parity:
                for tier, cmd in commands.items():
                    try:
                        result = summarize(cmd, args.runs, timeout=args.timeout, env=env, cpu=args.cpu)
                        row["tiers"][tier].update({k: v for k, v in result.items() if k != "stdout"})
                        row["tiers"][tier].update(instruction_count(cmd, timeout=args.timeout,
                                                                     env=env, cpu=args.cpu))
                    except RuntimeError as exc:
                        row["tiers"][tier].update({"available": False, "reason": str(exc)})
            for tier, record in row["tiers"].items():
                if record.get("available") and tier in outputs:
                    record["parity"] = outputs[tier] == expected
            rows.append(row)
            print(json.dumps({"benchmark": name, "parity": row["stdout_parity"],
                              "tiers": {k: v.get("median_s") for k, v in row["tiers"].items()}},
                             sort_keys=True), flush=True)

    payload = {
        "schema": "ptl.perf-results/1", "recorded_at": datetime.now(timezone.utc).isoformat(),
        "suite_sha256": hashlib.sha256((HERE / "manifest.json").read_bytes()).hexdigest(),
        "host": {"platform": platform.platform(), "processor": platform.processor(),
                 "machine": platform.machine(), "cpu_count": os.cpu_count(),
                 "python": platform.python_version(), "potato": version, "cc": cc,
                 "cpu_pin": args.cpu, "thread_count": 1},
        "runs": args.runs, "best_of": args.runs, "rows": rows,
        "notes": {"rss": "peak resident set in KiB from /usr/bin/time, null where unavailable",
                  "allocations": "null when runtime allocation instrumentation is unavailable",
                  "typed_ptl": "unavailable until typed Yukon execution exists"}}
    out = Path(args.json).resolve() if args.json else HERE / "results" / f"{datetime.now().strftime('%Y%m%d-%H%M%S')}.json"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"results: {out}")
    failures = gate(args.baseline, payload)
    if parity_failures:
        print("stdout parity failed: " + ", ".join(parity_failures), file=sys.stderr)
    if failures:
        print("regression gate failed: " + "; ".join(failures), file=sys.stderr)
    return 1 if parity_failures or failures else 0


def gate(baseline_path, current):
    if not baseline_path:
        return []
    baseline = json.loads(Path(baseline_path).read_text(encoding="utf-8"))
    old = {r["benchmark"]: r for r in baseline.get("rows", [])}
    failures = []
    for row in current["rows"]:
        before = old.get(row["benchmark"], {}).get("tiers", {})
        for tier, now in row["tiers"].items():
            prior = before.get(tier, {})
            if not now.get("available") or not prior.get("available"):
                continue
            a, b = prior.get("median_s"), now.get("median_s")
            if a and b and b > a * 1.10:
                failures.append(f"{row['benchmark']}/{tier}: {a:.6g}s -> {b:.6g}s (+{(b/a-1)*100:.1f}%)")
    return failures


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--potato", default=os.environ.get("POTATO_BIN", str(DEFAULT_POTATO)))
    p.add_argument("--no-build", action="store_true", help="use the existing potato binary")
    p.add_argument("--runs", type=int, default=COUNT, help="samples per tier (default: 7)")
    p.add_argument("--only", help="comma-separated benchmark names")
    p.add_argument("--json", help="result artifact path (default: bench/perf/results/<timestamp>.json)")
    p.add_argument("--baseline", help="previous result JSON; fail on >10%% median regression")
    p.add_argument("--timeout", type=int, default=3600)
    p.add_argument("--cc", default=os.environ.get("CC", "cc"))
    p.add_argument("--cpu", type=int, help="pin child processes to this Linux CPU with taskset")
    args = p.parse_args()
    if args.runs < 1:
        p.error("--runs must be at least 1")
    try:
        return run_suite(args)
    except (OSError, RuntimeError, ValueError, json.JSONDecodeError) as exc:
        print(f"perf suite: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())

#!/usr/bin/env python3
"""Sandbox benchmark and security proof suite.

Builds `potato`, the `bench_sandbox` example and libptl_sandbox_c.so in release mode (one
build at a time), runs the PotatoLang side (in-process latency, 2-thread throughput,
data/numeric/tensor workloads, security matrix, workspace snapshot/fork), times the Python
package (bindings/python over libptl_sandbox_c.so), runs the CPython baselines on the same
machine, and writes:

  bench/sandbox/results.json        structured results (raw numbers included)
  bench/sandbox/measurements.txt    human-readable report

Usage: python3 bench/sandbox/run.py [--skip-build]

The suite is polite on shared machines: every child runs under `nice -n 19 ionice -c3`,
builds use one job and 16 codegen units (low peak RAM), multi-threaded tests use at most 2 threads, and the whole run takes well
under a minute once the binaries are built. Scratch data goes to ~/.cache/ptl-bench-sandbox.
"""
import argparse
import concurrent.futures
import datetime
import importlib.util
import json
import os
import platform
import random
import shutil
import statistics
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
CRATE = os.path.join(ROOT, "potato_lang")
TARGET = os.path.join(CRATE, "target", "release")
POTATO = os.path.join(TARGET, "potato")
DRIVER = os.path.join(TARGET, "examples", "bench_sandbox")
CLIB = os.path.join(TARGET, "libptl_sandbox_c.so")
BINDINGS = os.path.join(ROOT, "bindings", "python")
SCRATCH = os.path.join(os.path.expanduser("~"), ".cache", "ptl-bench-sandbox")
POLITE = ["nice", "-n", "19", "ionice", "-c3"]

CLI_RUNS = 15
CLI_WARMUP = 2
WORKLOAD_RUNS = 7
FRESH_RUNS = 7
CONCURRENT_SCRIPTS = 100
CONCURRENT_WORKERS = 2
PY_EVAL_RUNS = 100
PY_COMPILED_RUNS = 500
PY_TENSOR_RUNS = 15
PY_WORKSPACE_RUNS = 500
# The same workspace state the Rust driver uses (bench_sandbox.rs WORKSPACE_STATE).
WORKSPACE_STATE = 'import numpy as np\nxs = list(range(100000))\nd = {"k" + str(i): i for i in range(10000)}\nm = np.zeros((256, 256))\n'
WORKSPACE_CHECK = '[len(xs), xs[0], xs[-1], len(d), d["k0"], float(np.sum(m))]'
WORKSPACE_MUTATE = 'xs[0] = -1\nxs.append(7)\nd["k0"] = -1\nd["new"] = 1\nm[0, 0] = 5.0\n'

# Runs a workload in a fresh CPython process: one warm-up, then timed runs that each compile
# and exec the source with fresh globals (PotatoLang's eval also checks and compiles each time).
CPYTHON_TIMER = r"""
import contextlib, io, json, sys, time
path, data_dir, runs = sys.argv[1], sys.argv[2], int(sys.argv[3])
src = open(path).read()
def once():
    buf = io.StringIO()
    t = time.perf_counter()
    with contextlib.redirect_stdout(buf):
        exec(compile(src, path, "exec"), {"__name__": "__main__", "DATA_DIR": data_dir})
    return (time.perf_counter() - t) * 1000.0, buf.getvalue()
_, out = once()
times = []
for _ in range(runs):
    ms, o = once()
    assert o == out
    times.append(ms)
print(json.dumps({"ms": times, "stdout": out}))
"""

# 100 copies of a script in one CPython process: no isolation between scripts at all, so this is
# a best case for CPython, not a like-for-like sandbox comparison.
CPYTHON_INPROC = r"""
import json, sys, threading, time
path, n, threads = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
code = compile(open(path).read(), path, "exec")
def sink(*args, sep=" ", end="\n"):  # print() that formats but writes nowhere (thread-safe)
    return sep.join(map(str, args)) + end
def work(k):
    for _ in range(k):
        exec(code, {"__name__": "__main__", "print": sink})
work(2)
t = time.perf_counter()
work(n)
one = (time.perf_counter() - t) * 1000.0
t = time.perf_counter()
ts = [threading.Thread(target=work, args=(n // threads,)) for _ in range(threads)]
for x in ts: x.start()
for x in ts: x.join()
many = (time.perf_counter() - t) * 1000.0
print(json.dumps({"one_thread_ms": one, "threads_ms": many}))
"""

# The Python package (bindings/python, ctypes over libptl_sandbox_c) timed from CPython: what a
# Python host pays per call, JSON request and receipt included. The tensor workload runs with
# the section C budgets; the pure CPython baseline runs in the same process.
PY_BINDING = r"""
import contextlib, io, json, statistics, sys, time
from potatolang_sandbox import Sandbox, version
eval_runs, compiled_runs, tensor_runs = int(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3])
tensor_src, cpython_src = open(sys.argv[4]).read(), open(sys.argv[5]).read()
def timed(fn, runs, warmup, scale):
    for _ in range(warmup):
        fn()
    xs = []
    for _ in range(runs):
        t = time.perf_counter()
        fn()
        xs.append((time.perf_counter() - t) * scale)
    return xs
sb = Sandbox.strict_python()
unseen = iter(range(10**9))
def ev():
    # a new source text each time: an equal one would reuse the kept program
    r = sb.eval(f"1 + 2 * 3  # {next(unseen)}")
    assert r.ok and r.result == 7, r.raw_json
eval_us = timed(ev, eval_runs, 10, 1e6)
prog = sb.compile("1 + 2 * 3")
def evc():
    r = sb.eval_compiled(prog)
    assert r.ok and r.result == 7, r.raw_json
compiled_us = timed(evc, compiled_runs, 20, 1e6)
def evv():
    assert sb.eval_compiled_value(prog) == 7
value_us = timed(evv, compiled_runs, 20, 1e6)
tsb = Sandbox.strict_python(fuel=500_000_000, timeout_ms=10_000)
tprog = tsb.compile(tensor_src)
out = []
def tev():
    r = tsb.eval_compiled(tprog)
    assert r.ok, r.raw_json
    out.append(r.stdout)
tensor_ms = timed(tev, tensor_runs, 2, 1e3)
cout = []
def cpy():
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        exec(compile(cpython_src, "tensor_cpython.py", "exec"), {"__name__": "__main__"})
    cout.append(buf.getvalue())
cpython_ms = timed(cpy, tensor_runs, 2, 1e3)
print(json.dumps({"version": version(), "eval_us": eval_us, "compiled_us": compiled_us, "value_us": value_us, "tensor_ms": tensor_ms,
                  "cpython_tensor_ms": cpython_ms, "tensor_stdout": out[-1], "cpython_tensor_stdout": cout[-1]}))
"""

# Workspace.snapshot() and WorkspaceSnapshot.fork() timed from CPython, one call at a time, on the
# state above; closing the handle is outside the clock. A mutated fork must leave the snapshot
# and the original as they were.
PY_WORKSPACE = r"""
import json, statistics, sys, time
from potatolang_sandbox import Sandbox
runs, state, check, mutate = int(sys.argv[1]), sys.argv[2], sys.argv[3], sys.argv[4]
ws = Sandbox.strict_python().workspace()
assert ws.eval(state).ok
def result(w, code):
    r = w.eval(code)
    assert r.ok, r.raw_json
    return r.result
base = result(ws, check)
assert base == [100000, 0, 99999, 10000, 0, 0.0], base
for _ in range(20):
    ws.snapshot().fork().close()
snap_us = []
for _ in range(runs):
    t = time.perf_counter()
    s = ws.snapshot()
    snap_us.append((time.perf_counter() - t) * 1e6)
    s.close()
snap = ws.snapshot()
fork_us = []
for _ in range(runs):
    t = time.perf_counter()
    f = snap.fork()
    fork_us.append((time.perf_counter() - t) * 1e6)
    f.close()
f = snap.fork()
assert f.eval(mutate).ok
assert result(f, check) == [100001, -1, 7, 10001, -1, 5.0]
isolated = result(snap.fork(), check) == base and result(ws, check) == base
assert isolated, "a fork's writes reached the snapshot or the original"
print(json.dumps({"snapshot_us": snap_us, "fork_us": fork_us, "fork_isolated": isolated}))
"""


def sh(cmd, **kw):
    return subprocess.run(cmd, capture_output=True, text=True, **kw)


def median(xs):
    return statistics.median(xs)


def out_of(cmd):
    try:
        return sh(cmd).stdout.strip()
    except OSError:
        return ""


def environment():
    cpu = ""
    try:
        with open("/proc/cpuinfo") as fh:
            for line in fh:
                if line.startswith("model name"):
                    cpu = line.split(":", 1)[1].strip()
                    break
    except OSError:
        pass
    mem = ""
    try:
        with open("/proc/meminfo") as fh:
            mem = fh.readline().split(":", 1)[1].strip()
    except OSError:
        pass
    numpy = importlib.util.find_spec("numpy") is not None
    return {
        "date_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d %H:%M:%S UTC"),
        "host_os": f"{platform.system()} {platform.release()} {platform.machine()}",
        "cpu": cpu,
        "logical_cpus": os.cpu_count(),
        "memory_total": mem,
        "python": sys.version.split()[0],
        "python_executable": sys.executable,
        "numpy_installed": numpy,
        "rustc": out_of([shutil.which("rustc") or os.path.join(os.path.expanduser("~"), ".cargo", "bin", "rustc"), "--version"]),
        "potato_version": " ".join(l[l.find("PotatoLang"):].strip() if "PotatoLang" in l else l.strip() for l in out_of([POTATO, "--version"]).splitlines() if "PotatoLang" in l or "commit" in l),
        "git_head": out_of(["git", "-C", ROOT, "rev-parse", "--short", "HEAD"]),
        "git_uncommitted": " ".join(l[3:] for l in sh(["git", "-C", ROOT, "status", "--porcelain"]).stdout.splitlines()) or "none",
        "priority": "nice -n 19, ionice -c3 (idle I/O class) for every measured process",
        "shared_machine": "yes: other workloads were running; numbers are relative, not peak",
    }


def loadavg():
    try:
        return os.getloadavg()
    except OSError:
        return (0.0, 0.0, 0.0)


def build():
    """One cargo build at a time, one job, 16 codegen units: low peak RAM on a shared machine.
    libptl_sandbox_c.so shares the crate's target directory, so it reuses the compiled crates."""
    env = dict(os.environ, CARGO_BUILD_JOBS="1", CARGO_PROFILE_RELEASE_CODEGEN_UNITS="16",
               CARGO_TARGET_DIR=os.path.join(CRATE, "target"))
    env["PATH"] = os.path.join(os.path.expanduser("~"), ".cargo", "bin") + os.pathsep + env.get("PATH", "")
    steps = [
        (CRATE, ["--bin", "potato"]),
        (CRATE, ["--example", "bench_sandbox"]),
        (os.path.join(ROOT, "ptl_sandbox_c"), []),
    ]
    for cwd, what in steps:
        cmd = POLITE + ["cargo", "build", "--release"] + what
        print("building:", " ".join(cmd), "in", os.path.relpath(cwd, ROOT), flush=True)
        r = subprocess.run(cmd, cwd=cwd, env=env)
        if r.returncode != 0:
            sys.exit("build failed")


def make_data():
    """Deterministic inputs: 1,000 CSV sales rows and 1,000 JSON events."""
    data = os.path.join(SCRATCH, "data")
    os.makedirs(data, exist_ok=True)
    rng = random.Random(42)
    regions = ["north", "south", "east", "west", "central"]
    statuses = ["paid", "paid", "paid", "refunded", "pending"]
    lines = ["order_id,region,status,qty,price"]
    for i in range(1000):
        lines.append(f"{i},{rng.choice(regions)},{rng.choice(statuses)},{rng.randint(1, 9)},{rng.randint(100, 9999) / 100:.2f}")
    with open(os.path.join(data, "sales.csv"), "w") as fh:
        fh.write("\n".join(lines) + "\n")
    events = [{"id": i, "kind": rng.choice(["click", "view", "scroll"]), "ms": rng.randint(10, 2000)} for i in range(1000)]
    with open(os.path.join(data, "events.json"), "w") as fh:
        json.dump(events, fh)
    return data


def timed(cmd, runs, warmup, expect):
    for _ in range(warmup):
        sh(cmd)
    times = []
    for _ in range(runs):
        t = time.perf_counter()
        r = sh(cmd)
        times.append((time.perf_counter() - t) * 1000.0)
        if r.returncode != 0 or r.stdout.strip() != expect:
            sys.exit(f"{cmd}: unexpected result {r.returncode} {r.stdout!r} {r.stderr!r}")
    return times


def cli_latency():
    potato = timed(POLITE + [POTATO, "sandbox", "-e", "print(1 + 2 * 3)"], CLI_RUNS, CLI_WARMUP, "7")
    cpython = timed(POLITE + [sys.executable, "-c", "print(1 + 2 * 3)"], CLI_RUNS, CLI_WARMUP, "7")
    return {
        "runs": CLI_RUNS,
        "potato_sandbox_ms": potato,
        "potato_sandbox_median_ms": median(potato),
        "cpython_ms": cpython,
        "cpython_median_ms": median(cpython),
    }


def cpython_concurrency():
    path = os.path.join(HERE, "workloads", "concurrent.py")
    cmd = POLITE + [sys.executable, path]
    expect = sh(cmd).stdout
    t = time.perf_counter()
    with concurrent.futures.ThreadPoolExecutor(CONCURRENT_WORKERS) as pool:
        results = list(pool.map(lambda _: sh(cmd).stdout, range(CONCURRENT_SCRIPTS)))
    wall = (time.perf_counter() - t) * 1000.0
    ok = sum(1 for r in results if r == expect)
    inproc = json.loads(sh(POLITE + [sys.executable, "-c", CPYTHON_INPROC, path, str(CONCURRENT_SCRIPTS), str(CONCURRENT_WORKERS)]).stdout)
    return {
        "subprocess_workers": CONCURRENT_WORKERS,
        "subprocess_wall_ms": wall,
        "subprocess_scripts_per_sec": CONCURRENT_SCRIPTS / (wall / 1000.0),
        "subprocess_ok": ok,
        "inprocess_one_thread_ms": inproc["one_thread_ms"],
        "inprocess_two_threads_ms": inproc["threads_ms"],
        "stdout": expect,
    }


def cpython_workload(path, data):
    r = sh(POLITE + [sys.executable, "-c", CPYTHON_TIMER, path, data, str(WORKLOAD_RUNS)])
    if r.returncode != 0:
        sys.exit(f"{path}: {r.stderr}")
    res = json.loads(r.stdout)
    return {"file": os.path.relpath(path, ROOT), "ms": res["ms"], "median_ms": median(res["ms"]), "stdout": res["stdout"]}


def fresh_workload(name, cpython_path, data):
    """Each run is a new process: `potato sandbox FILE` versus `python3 FILE` (what one
    Code Mode request costs when every request gets a fresh process)."""
    src = os.path.join(HERE, "workloads", f"{name}.py")
    potato_cmd = POLITE + [POTATO, "sandbox", src, "--fuel", "500000000", "--timeout-ms", "10000",
                           "--mount", f"data/sales.csv={data}/sales.csv", "--mount", f"data/events.json={data}/events.json"]
    py_cmd = POLITE + [sys.executable, "-c", f"DATA_DIR = {data!r}\nexec(compile(open({cpython_path!r}).read(), {cpython_path!r}, 'exec'))"]
    expect = sh(potato_cmd).stdout.strip()
    potato = timed(potato_cmd, FRESH_RUNS, 1, expect)
    pexpect = sh(py_cmd).stdout.strip()
    cpython = timed(py_cmd, FRESH_RUNS, 1, pexpect)
    return {"runs": FRESH_RUNS, "potato_ms": potato, "potato_median_ms": median(potato), "cpython_ms": cpython,
            "cpython_median_ms": median(cpython), "speedup": median(cpython) / median(potato)}


def python_binding():
    """Time the Python package from CPython (see PY_BINDING)."""
    if not os.path.exists(CLIB):
        return {"skipped": f"missing {os.path.relpath(CLIB, ROOT)}"}
    env = dict(os.environ, PYTHONPATH=BINDINGS, PTL_SANDBOX_LIB=CLIB)
    wl = os.path.join(HERE, "workloads")
    r = sh(POLITE + [sys.executable, "-c", PY_BINDING, str(PY_EVAL_RUNS), str(PY_COMPILED_RUNS), str(PY_TENSOR_RUNS),
                     os.path.join(wl, "tensor.py"), os.path.join(wl, "tensor_cpython.py")], env=env)
    if r.returncode != 0:
        sys.exit(f"python binding benchmark failed:\n{r.stderr}")
    d = json.loads(r.stdout)
    if not same_output(d["tensor_stdout"].strip(), d["cpython_tensor_stdout"].strip(), "tensor"):
        sys.exit(f"python binding tensor: outputs differ: {d['tensor_stdout']!r} vs {d['cpython_tensor_stdout']!r}")
    return {
        "library": os.path.relpath(CLIB, ROOT),
        "version": d["version"],
        "eval_runs": PY_EVAL_RUNS,
        "eval_us": d["eval_us"],
        "eval_median_us": median(d["eval_us"]),
        "compiled_runs": PY_COMPILED_RUNS,
        "compiled_us": d["compiled_us"],
        "compiled_median_us": median(d["compiled_us"]),
        "value_us": d["value_us"],
        "value_median_us": median(d["value_us"]),
        "tensor_runs": PY_TENSOR_RUNS,
        "tensor_ms": d["tensor_ms"],
        "tensor_median_ms": median(d["tensor_ms"]),
        "cpython_tensor_ms": d["cpython_tensor_ms"],
        "cpython_tensor_median_ms": median(d["cpython_tensor_ms"]),
        "tensor_speedup": median(d["cpython_tensor_ms"]) / median(d["tensor_ms"]),
        "tensor_stdout": d["tensor_stdout"],
    }


def python_workspace():
    """Time Workspace.snapshot() and WorkspaceSnapshot.fork() from CPython (see PY_WORKSPACE)."""
    if not os.path.exists(CLIB):
        return {"skipped": f"missing {os.path.relpath(CLIB, ROOT)}"}
    env = dict(os.environ, PYTHONPATH=BINDINGS, PTL_SANDBOX_LIB=CLIB)
    r = sh(POLITE + [sys.executable, "-c", PY_WORKSPACE, str(PY_WORKSPACE_RUNS), WORKSPACE_STATE, WORKSPACE_CHECK, WORKSPACE_MUTATE], env=env)
    if r.returncode != 0:
        sys.exit(f"python workspace benchmark failed:\n{r.stderr}")
    d = json.loads(r.stdout)
    return {
        "runs": PY_WORKSPACE_RUNS,
        "snapshot_us": d["snapshot_us"],
        "snapshot_median_us": median(d["snapshot_us"]),
        "fork_us": d["fork_us"],
        "fork_median_us": median(d["fork_us"]),
        "fork_isolated": d["fork_isolated"],
    }


def same_output(a, b, name):
    if a == b:
        return True
    if name == "tensor":  # f32 tensors vs f64 Python floats: compare numerically
        try:
            return abs(float(a) - float(b)) <= 1e-4 * max(1.0, abs(float(b)))
        except ValueError:
            return False
    return False


def report(res):
    e, lat, cli, con, cpc = res["environment"], res["potato"]["latency"], res["cli_latency"], res["potato"]["concurrency"], res["cpython"]["concurrency"]
    sec = res["potato"]["security"]
    L = []
    w = L.append
    w("PotatoLang sandbox benchmark and security proof")
    w("=" * 48)
    w("")
    w("Produced by: python3 bench/sandbox/run.py (driver: potato_lang/examples/bench_sandbox.rs)")
    w("Workload sources: bench/sandbox/workloads/")
    w("")
    w("Environment")
    for k in ["date_utc", "host_os", "cpu", "logical_cpus", "memory_total", "python", "numpy_installed", "rustc", "potato_version", "git_head", "git_uncommitted", "priority", "shared_machine"]:
        w(f"  {k:18} {e[k]}")
    w(f"  {'load average':18} before {res['load_before']}  after {res['load_after']}")
    w(f"  {'suite wall time':18} {res['suite_wall_s']:.1f} s (excluding the build)")
    w("")
    w("All medians. Every PotatoLang number runs in Sandbox::strict_python(): every capability")
    w("denied, fuel, memory, wall-time and output meters on. Only the fuel and time budgets of")
    w(f"the workloads in section C are raised (fuel {res['potato']['workload_policy']['fuel']}, timeout {res['potato']['workload_policy']['timeout_ms']} ms).")
    w("")
    w("A. Cold start and eval latency")
    w(f"  in-process Sandbox::strict_python().eval(\"1 + 2 * 3\")   median {lat['new_median_us']:.1f} us  p90 {lat['new_p90_us']:.1f} us  ({lat['runs']} runs, {lat['warmup']} warm-up)")
    w("    (each run has a new source text, so it is parsed, checked and compiled)")
    w(f"  the same source text again (its program is kept)          median {lat['median_us']:.1f} us  p90 {lat['p90_us']:.1f} us")
    if "compiled_median_us" in lat:
        w(f"  same, compiled once: eval_compiled(&program)              median {lat['compiled_median_us']:.2f} us  p90 {lat['compiled_p90_us']:.2f} us")
    if "runner_value_batch_median_us" in lat:
        w(f"  mean per run, batches of {lat['batch']} (median of {lat['batches']} batches):")
        w(f"    eval_compiled(&program)                                  {lat['compiled_batch_median_us']:.3f} us")
        w(f"    SandboxRunner::run(&program)        (full receipt)       {lat['runner_run_batch_median_us']:.3f} us")
        w(f"    SandboxRunner::run_value(&program)  (value only)         {lat['runner_value_batch_median_us']:.3f} us")
    w(f"  fresh process: potato sandbox -e 'print(1 + 2 * 3)'      median {cli['potato_sandbox_median_ms']:.2f} ms  ({cli['runs']} runs)")
    w(f"  fresh process: python3 -c 'print(1 + 2 * 3)'            median {cli['cpython_median_ms']:.2f} ms  ({cli['runs']} runs)")
    w(f"    raw potato ms:  {', '.join(f'{x:.2f}' for x in cli['potato_sandbox_ms'])}")
    w(f"    raw python3 ms: {', '.join(f'{x:.2f}' for x in cli['cpython_ms'])}")
    w("")
    w(f"B. Throughput: {con['scripts']} copies of workloads/concurrent.py")
    w(f"  PotatoLang, {con['threads']} threads in one process, each script a new source   {con['wall_ms']:.1f} ms  ({con['scripts_per_sec']:.0f} scripts/s, {con['ok']}/{con['scripts']} ok)")
    if "compiled_wall_ms" in con:
        w(f"  PotatoLang, {con['threads']} threads, one shared CompiledProgram       {con['compiled_wall_ms']:.2f} ms  ({con['scripts'] / (con['compiled_wall_ms'] / 1000):.0f} scripts/s, {con['compiled_ok']}/{con['scripts']} ok)")
    w(f"  PotatoLang, 1 thread (reference)                                {con['one_thread_wall_ms']:.1f} ms  (scaling {con['one_thread_wall_ms'] / con['wall_ms']:.2f}x on 2 threads)")
    w(f"  CPython, {cpc['subprocess_workers']} worker processes (one process per script)       {cpc['subprocess_wall_ms']:.1f} ms  ({cpc['subprocess_scripts_per_sec']:.0f} scripts/s, {cpc['subprocess_ok']}/{con['scripts']} ok)")
    w(f"  CPython, one process, no isolation, 1 thread (best case)        {cpc['inprocess_one_thread_ms']:.1f} ms")
    w(f"  CPython, one process, no isolation, 2 threads (GIL)             {cpc['inprocess_two_threads_ms']:.1f} ms")
    w(f"  speedup vs CPython processes: {res['speedups']['throughput_vs_cpython_processes']:.1f}x")
    w("")
    w("C. In-sandbox workloads (Python syntax, zero pip installs)")
    w("  PotatoLang eval_ms = whole Sandbox::eval (parse, type-check, compile, run, receipt)")
    w("  of a source text that the sandbox has not seen.")
    w("  eval_compiled = the same program compiled once, then run (fresh VM, heap and budgets).")
    w("  CPython ms = compile + exec in a warm interpreter (process startup excluded).")
    w("  csv_json, kernel and tensor run on the typed engine; classes and text need the full engine.")
    for wl in res["workloads"]:
        p, c = wl["potato"], wl["cpython"]
        w(f"  {wl['name']}")
        w(f"    PotatoLang  median eval {p['median_eval_ms']:.3f} ms (exec {p['median_exec_ms']:.3f} ms)  fuel {p['fuel_used']}  native_calls {p['native_calls']}  peak {p['memory_peak_bytes']} B")
        if "median_compiled_ms" in p:
            w(f"    PotatoLang  median eval_compiled {p['median_compiled_ms']:.3f} ms (compiled once with Sandbox::compile)")
        w(f"    CPython     median {c['median_ms']:.3f} ms   ({c['file']})")
        if wl.get("numpy"):
            n = wl["numpy"]
            w(f"    CPython + NumPy median {n['median_ms']:.3f} ms")
        elif wl["name"] == "tensor":
            w("    CPython + NumPy: not measured (NumPy is not installed on this machine); baseline is pure CPython lists")
        w(f"    speedup {wl['speedup']:.2f}x   same output: {wl['same_output']}   output: {p['stdout'].strip()}")
        w(f"    raw PotatoLang eval ms: {', '.join(f'{x:.3f}' for x in p['eval_ms'])}")
        w(f"    raw CPython ms:         {', '.join(f'{x:.3f}' for x in c['ms'])}")
        f = wl["fresh_process"]
        w(f"    fresh process each run: potato sandbox median {f['potato_median_ms']:.2f} ms, python3 median {f['cpython_median_ms']:.2f} ms, speedup {f['speedup']:.2f}x ({f['runs']} runs)")
        w(f"      raw potato ms:  {', '.join(f'{x:.2f}' for x in f['potato_ms'])}")
        w(f"      raw python3 ms: {', '.join(f'{x:.2f}' for x in f['cpython_ms'])}")
    w("")
    w(f"D. Security and isolation matrix: {sec['blocked']}/{sec['total']} attacks blocked")
    w(f"  {'#':>2}  {'attack':42} {'want':5} {'got':5} {'exit':4} {'native':6} capabilities_denied")
    for i, a in enumerate(sec["attacks"], 1):
        mark = "ok" if a["blocked"] else "FAIL"
        w(f"  {i:>2}  {a['name']:42} {a['expected']:5} {a['code']:5} {a['exit_code']:<4} {a['native_calls']:<6} {', '.join(a['capabilities_denied']) or '-'}  [{mark}]")
    w("")
    w("  An attack counts as blocked when the receipt has the expected fault code and exit code")
    w("  (1 for R222, 4 for budget faults), R222 rows list the denied capability, the JIT row ran")
    w("  native code (native_calls >= 1), the try/except rows never reached the code after")
    w("  the handler, and no row wrote a virtual file. Every row runs with one read-only")
    w("  virtual file (ro.txt) mounted.")
    w("")
    pb = res.get("python_binding", {})
    w("E. Python package (bindings/python: potatolang_sandbox, ctypes over libptl_sandbox_c)")
    if "skipped" in pb:
        w(f"  not measured: {pb['skipped']}")
    else:
        w("  Timed from CPython, per call: JSON request, the sandboxed run and the parsed receipt.")
        w(f"  Sandbox.strict_python().eval(\"1 + 2 * 3\")                 median {pb['eval_median_us']:.1f} us  ({pb['eval_runs']} runs)")
        w(f"  Sandbox.strict_python().eval_compiled(prog)               median {pb['compiled_median_us']:.1f} us  ({pb['compiled_runs']} runs)")
        if "value_median_us" in pb:
            w(f"  Sandbox.strict_python().eval_compiled_value(prog)         median {pb['value_median_us']:.1f} us  ({pb['compiled_runs']} runs)")
        w(f"  tensor workload, eval_compiled from Python                median {pb['tensor_median_ms']:.3f} ms  ({pb['tensor_runs']} runs)")
        w(f"  tensor workload, pure CPython lists in the same process   median {pb['cpython_tensor_median_ms']:.3f} ms  ({pb['tensor_runs']} runs)")
        w(f"    speedup {pb['tensor_speedup']:.1f}x   output: {pb['tensor_stdout'].strip()}")
        w(f"    raw eval_compiled tensor ms: {', '.join(f'{x:.3f}' for x in pb['tensor_ms'])}")
        w(f"    raw CPython tensor ms:       {', '.join(f'{x:.3f}' for x in pb['cpython_tensor_ms'])}")
    w("")
    ws, pws = res["potato"].get("workspace"), res.get("python_workspace", {})
    if ws:
        w("F. Stateful workspace: copy-on-write snapshot and fork")
        w("  State: a 100,000-element list, a 10,000-entry dict and a 256x256 tensor, kept by one turn:")
        for line in ws["state"].strip().splitlines():
            w(f"    {line}")
        w(f"  Each call timed alone ({ws['runs']} calls); freeing each handle is outside the clock.")
        w(f"  Rust   SandboxWorkspace::snapshot()     median {ws['snapshot_median_us']:.3f} us  p90 {ws['snapshot_p90_us']:.3f} us")
        w(f"  Rust   WorkspaceSnapshot::fork()        median {ws['fork_median_us']:.3f} us  p90 {ws['fork_p90_us']:.3f} us")
        if "skipped" in pws:
            w(f"  Python: not measured: {pws['skipped']}")
        elif pws:
            w(f"  Python Workspace.snapshot()             median {pws['snapshot_median_us']:.2f} us  ({pws['runs']} calls)")
            w(f"  Python WorkspaceSnapshot.fork()         median {pws['fork_median_us']:.2f} us  ({pws['runs']} calls)")
        iso = ws["fork_isolated"] and pws.get("fork_isolated", True)
        w(f"  A fork that writes to the list, the dict and the tensor leaves the snapshot and the")
        w(f"  original unchanged: {iso}")
        w("")
    return "\n".join(L)


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--skip-build", action="store_true", help="reuse the existing release binaries")
    args = ap.parse_args()
    if not args.skip_build:
        build()
    for exe in (POTATO, DRIVER):
        if not os.path.exists(exe):
            sys.exit(f"missing {exe}: run without --skip-build")
    data = make_data()
    load_before = [round(x, 2) for x in loadavg()]
    started = time.perf_counter()

    r = sh(POLITE + [DRIVER, HERE, data])
    if r.returncode != 0:
        sys.exit(f"bench_sandbox failed:\n{r.stderr}")
    potato = json.loads(r.stdout)
    cli = cli_latency()
    cpy_con = cpython_concurrency()
    pybind = python_binding()
    pyws = python_workspace()
    numpy = importlib.util.find_spec("numpy") is not None
    workloads = []
    for wl in potato["workloads"]:
        name = wl["name"]
        base = os.path.join(HERE, "workloads", f"{name}_cpython.py")
        if not os.path.exists(base):
            base = os.path.join(HERE, "workloads", f"{name}.py")
        c = cpython_workload(base, data)
        entry = {
            "name": name,
            "potato": wl,
            "cpython": c,
            "speedup": c["median_ms"] / wl["median_eval_ms"],
            "same_output": same_output(wl["stdout"].strip(), c["stdout"].strip(), name),
            "fresh_process": fresh_workload(name, base, data),
        }
        if name == "tensor":
            entry["cpython_baseline"] = "pure CPython lists (workloads/tensor_cpython.py)"
            if numpy:
                entry["numpy"] = cpython_workload(os.path.join(HERE, "workloads", "tensor.py"), data)
                entry["speedup_vs_numpy"] = entry["numpy"]["median_ms"] / wl["median_eval_ms"]
        if not entry["same_output"]:
            sys.exit(f"{name}: outputs differ: {wl['stdout']!r} vs {c['stdout']!r}")
        workloads.append(entry)

    con = potato["concurrency"]
    res = {
        "schema": "ptl.bench.sandbox/1",
        "environment": environment(),
        "load_before": load_before,
        "load_after": [round(x, 2) for x in loadavg()],
        "suite_wall_s": time.perf_counter() - started,
        "potato": potato,
        "cli_latency": cli,
        "cpython": {"concurrency": cpy_con},
        "python_binding": pybind,
        "python_workspace": pyws,
        "workloads": workloads,
        "speedups": {
            "cli_start_vs_cpython": cli["cpython_median_ms"] / cli["potato_sandbox_median_ms"],
            "throughput_vs_cpython_processes": cpy_con["subprocess_wall_ms"] / con["wall_ms"],
            **{f"{w['name']}_vs_cpython": w["speedup"] for w in workloads},
            **{f"{w['name']}_fresh_process_vs_cpython": w["fresh_process"]["speedup"] for w in workloads},
            **({"python_binding_tensor_vs_cpython": pybind["tensor_speedup"]} if "tensor_speedup" in pybind else {}),
        },
    }
    with open(os.path.join(HERE, "results.json"), "w") as fh:
        json.dump(res, fh, indent=2)
        fh.write("\n")
    text = report(res)
    with open(os.path.join(HERE, "measurements.txt"), "w") as fh:
        fh.write(text + "\n")
    print(text)
    shutil.rmtree(SCRATCH, ignore_errors=True)
    sec = potato["security"]
    if sec["blocked"] != sec["total"]:
        sys.exit(f"security matrix: only {sec['blocked']}/{sec['total']} attacks blocked")


if __name__ == "__main__":
    main()

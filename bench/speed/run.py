#!/usr/bin/env python3
"""Speed benchmark: the tree walker, the bytecode VM, CPython and the native x86-64 backend.

    bench/speed/run.py [--runs 3] [--only fib,loops] [--no-build] [--json out.json]

Each benchmark is a .ptl program here with a .py twin that does the same work. For every engine
the best wall time of --runs runs is reported (the process start is included: it is ~1 ms).
Outputs must match between all engines, or the row is marked. The native program is made with
`potato bake --to exe` (needs `as` and `ld`); that time is not counted.
"""

import argparse
import json
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.join(HERE, "..", "..", "potato_lang")
POTATO = os.environ.get("POTATO_BIN", os.path.join(CRATE, "target", "release", "potato"))
BENCHES = ["fib", "loops", "strings", "lists"]


def timed(cmd, env=None, timeout=600):
    e = dict(os.environ, NO_COLOR="1")
    e.update(env or {})
    t0 = time.perf_counter()
    p = subprocess.run(cmd, capture_output=True, env=e, timeout=timeout)
    dt = time.perf_counter() - t0
    if p.returncode != 0:
        raise RuntimeError("%s failed (%d): %s" % (" ".join(cmd), p.returncode, p.stderr.decode()[-400:]))
    return dt, p.stdout


def best(cmd, runs, env=None):
    times, out = [], None
    for _ in range(runs):
        dt, o = timed(cmd, env)
        times.append(dt)
        out = o
    return min(times), out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--only", default=",".join(BENCHES))
    ap.add_argument("--no-build", action="store_true")
    ap.add_argument("--no-tree", action="store_true", help="skip the (slow) tree walker")
    ap.add_argument("--json", help="also write the results here")
    args = ap.parse_args()
    if not args.no_build:
        subprocess.run(["cargo", "build", "--release", "--quiet"], cwd=CRATE, check=True)
    native_ok = shutil.which("as") and shutil.which("ld")
    tmp = tempfile.mkdtemp(prefix="potato-bench-")
    rows = []
    for name in args.only.split(","):
        ptl = os.path.join(HERE, name + ".ptl")
        py = os.path.join(HERE, name + ".py")
        r = {"bench": name}
        r["vm"], out_vm = best([POTATO, "run", ptl], args.runs)
        outs = {"vm": out_vm}
        if not args.no_tree:
            r["tree"], outs["tree"] = best([POTATO, "run", "--tree", ptl], args.runs)
        r["python"], outs["python"] = best([sys.executable, py], args.runs)
        if native_ok:
            exe = os.path.join(tmp, name)
            subprocess.run([POTATO, "bake", ptl, "--to", "exe", "-o", exe], check=True, capture_output=True)
            r["native"], outs["native"] = best([exe], args.runs)
        r["outputs_match"] = len(set(outs.values())) == 1
        rows.append(r)
        print(json.dumps(r), flush=True)

    cols = [c for c in ["tree", "vm", "python", "native"] if any(c in r for r in rows)]
    print()
    print("| bench | " + " | ".join(cols) + " | VM vs tree | VM vs CPython |")
    print("|---|" + "---|" * (len(cols) + 2))
    for r in rows:
        cells = ["%.3f s" % r[c] if c in r else "-" for c in cols]
        vt = "%.1fx" % (r["tree"] / r["vm"]) if "tree" in r else "-"
        vp = "%.2fx" % (r["python"] / r["vm"])
        flag = "" if r["outputs_match"] else " (outputs differ!)"
        print("| %s%s | %s | %s | %s |" % (r["bench"], flag, " | ".join(cells), vt, vp))
    print()
    print("Machine: %s, %s, Python %s" % (platform.processor() or platform.machine(), platform.platform(), platform.python_version()))
    if args.json:
        with open(args.json, "w") as f:
            json.dump({"rows": rows, "machine": platform.platform(), "python": platform.python_version()}, f, indent=1)
    shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()

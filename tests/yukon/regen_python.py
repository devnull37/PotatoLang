#!/usr/bin/env python3
"""Regenerate (or check) the CPython-oracle outputs of the Yukon corpus (WP R5).

Every case whose NAME.expect.json says "oracle": "cpython" is converted to
Python with pyconv.py, run with CPython (3.13 preferred) on NAME.in, and its
stdout is written to NAME.out. The CPython exit code must equal "exit".

  regen_python.py            rewrite every stale .out
  regen_python.py --check    write nothing; exit 1 if any .out is stale or a
                             case does not convert or does not run in CPython
  regen_python.py --show F   print the Python program made from F
  --python PATH              the interpreter (default: python3.13, else python3)
  --filter TEXT              only cases whose id contains TEXT

PYTHONHASHSEED is fixed at 0 and the program runs in an empty temp directory.
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import pyconv  # noqa: E402


def cases(root):
    for dirpath, _, files in os.walk(root):
        for f in sorted(files):
            if f.endswith(".ptl"):
                path = os.path.join(dirpath, f)
                stem = path[:-4]
                if os.path.exists(stem + ".expect.json"):
                    yield os.path.relpath(stem, root).replace(os.sep, "/"), stem


def find_python(explicit):
    if explicit:
        return explicit
    return shutil.which("python3.13") or shutil.which("python3") or sys.executable


def run_python(python, code, stdin):
    with tempfile.TemporaryDirectory(prefix="ptl-r5-py-") as tmp:
        prog = os.path.join(tmp, "prog.py")
        with open(prog, "w", encoding="utf-8") as fh:
            fh.write(code)
        env = dict(os.environ, PYTHONHASHSEED="0", PYTHONIOENCODING="utf-8", PYTHONUTF8="1")
        p = subprocess.run([python, "-I", "-X", "utf8", prog], input=stdin.encode("utf-8"),
                           capture_output=True, cwd=tmp, env=env, timeout=60)
        return p.returncode, p.stdout.decode("utf-8"), p.stderr.decode("utf-8", "replace")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--show")
    ap.add_argument("--python")
    ap.add_argument("--filter", default="")
    a = ap.parse_args()
    if a.show:
        stem = a.show[:-4] if a.show.endswith(".ptl") else a.show
        meta = json.load(open(stem + ".expect.json")) if os.path.exists(stem + ".expect.json") else {}
        print(pyconv.convert(open(stem + ".ptl", encoding="utf-8").read(), meta.get("py_prelude", False)))
        return 0
    python = find_python(a.python)
    ver = subprocess.run([python, "--version"], capture_output=True, text=True).stdout.strip()
    total = stale = bad = 0
    for cid, stem in cases(HERE):
        if a.filter not in cid:
            continue
        meta = json.load(open(stem + ".expect.json", encoding="utf-8"))
        if meta.get("oracle") != "cpython":
            continue
        total += 1
        src = open(stem + ".ptl", encoding="utf-8").read()
        stdin = open(stem + ".in", encoding="utf-8").read() if os.path.exists(stem + ".in") else ""
        try:
            code = pyconv.convert(src, meta.get("py_prelude", False))
        except pyconv.ConvertError as e:
            print("NOCONV %s: %s" % (cid, e))
            bad += 1
            continue
        rc, out, err = run_python(python, code, stdin)
        if rc != meta.get("exit", 0):
            print("PYFAIL %s: exit %d (want %d)\n%s" % (cid, rc, meta.get("exit", 0), err.strip()[-600:]))
            bad += 1
            continue
        old = open(stem + ".out", encoding="utf-8").read() if os.path.exists(stem + ".out") else None
        if old != out:
            stale += 1
            if a.check:
                print("STALE  %s" % cid)
            else:
                with open(stem + ".out", "w", encoding="utf-8", newline="") as fh:
                    fh.write(out)
                print("WROTE  %s" % cid)
    verb = "stale" if a.check else "rewritten"
    print("%s: %d cpython-oracle cases, %d %s, %d broken" % (ver, total, stale, verb, bad))
    return 1 if bad or (a.check and stale) else 0


if __name__ == "__main__":
    sys.exit(main())

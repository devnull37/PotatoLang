#!/usr/bin/env python3
"""Run the NumPy mutant/fixed programs of every mutation task against its tests.

Checks: fixed_np.py passes every test; mutant_np.py fails at least one; the per-test outcome
(pass / silent / crash) equals task.json "mutation"."numpy". Needs a Python with NumPy:

usage: cd gen && python3 check_mutants.py --python /path/to/python-with-numpy
"""
import argparse
import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import harness  # noqa: E402


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--python", default=os.environ.get("BENCH_PYTHON", "python3"))
    args = ap.parse_args()
    os.environ["BENCH_PYTHON"] = args.python
    bad = 0
    for t in harness.load_tasks("all"):
        mut = t.meta.get("mutation")
        if not mut:
            continue
        problems = []
        for r in (harness.run_one("python", t.path / mut["files"]["fixed_py"], x, t.meta) for x in t.tests):
            if not r.ok:
                problems.append(f"fixed_np test {r.test}: {r.reason} {r.stderr.strip()[-200:]}")
        got = []
        for x in t.tests:
            r = harness.run_one("python", t.path / mut["files"]["mutant_py"], x, t.meta)
            got.append("pass" if r.ok else "crash" if r.exit_code != 0 else "silent")
        if all(g == "pass" for g in got):
            problems.append("mutant passes every test")
        if got != mut["numpy"]:
            problems.append(f"numpy outcome {got}, task.json says {mut['numpy']}")
        print(f"{'ok ' if not problems else 'BAD'} {t.id:<30} {mut['kind']:<34} numpy {got}")
        for p in problems:
            print("     ", p)
        bad += bool(problems)
    print("mutants ok" if not bad else f"{bad} bad mutation tasks")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())

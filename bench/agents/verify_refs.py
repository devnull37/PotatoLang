#!/usr/bin/env python3
"""Check that every task is well formed and that its ref.py passes all of its tests.

usage: python3 verify_refs.py [--tasks SELECTOR]
"""
import argparse
import sys

from harness import load_tasks, run_one

REQUIRED_SECTIONS = ("## Input", "## Output")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--tasks", default="all")
    args = ap.parse_args()
    tasks = load_tasks(args.tasks)
    bad = 0
    for t in tasks:
        problems = []
        for sec in REQUIRED_SECTIONS:
            if sec not in t.spec:
                problems.append(f"task.md lacks '{sec}'")
        if len(t.tests) < 3:
            problems.append(f"only {len(t.tests)} tests")
        ref = t.path / "ref.py"
        if not ref.exists():
            problems.append("no ref.py")
        else:
            for t_ in t.tests:
                r = run_one("python", ref, t_, t.meta)
                if not r.ok:
                    problems.append(f"test {r.test}: {r.reason} {r.stderr.strip()[-200:]}")
        status = "ok " if not problems else "BAD"
        print(f"{status} {t.id:<28} {t.category:<10} {len(t.tests)} tests")
        for p in problems:
            print("     ", p)
        bad += bool(problems)
    print(f"\n{len(tasks) - bad}/{len(tasks)} tasks ok")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())

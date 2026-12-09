#!/usr/bin/env python3
"""Check that the `## Example` input/output in every task.md matches what ref.py prints.

usage: cd gen && python3 check_examples.py [SELECTOR]
"""
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from harness import Test, load_tasks, run_one  # noqa: E402

EX = re.compile(r"## Example.*?Input:\s*```\n(.*?)```\s*Output:\s*```\n(.*?)```", re.S)


def main() -> int:
    bad = 0
    for t in load_tasks(sys.argv[1] if len(sys.argv) > 1 else "all"):
        m = EX.search(t.spec)
        if not m:
            print(f"BAD {t.id}: no example")
            bad += 1
            continue
        r = run_one("python", t.path / "ref.py", Test("example", m.group(1), m.group(2)), t.meta)
        if not r.ok:
            print(f"BAD {t.id}: {r.reason} {r.stderr.strip()[-200:]}")
            bad += 1
    print("examples ok" if not bad else f"{bad} bad examples")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""M8 CI gate: check, run twice, compare tiers, and execute every example test."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import time

EXAMPLES = ("linear_regression", "mlp", "cnn", "char_bigram", "kmeans")
HERE = Path(__file__).resolve().parent


def verify(potato, tiers, budget):
    started = time.perf_counter()
    env = dict(os.environ, PTL_THREADS="1", OMP_NUM_THREADS="1", OPENBLAS_NUM_THREADS="1")
    commands = []

    def call(args):
        remaining = budget - (time.perf_counter() - started)
        if remaining <= 0:
            raise AssertionError(f"M8 exceeded {budget:g}s total budget")
        tick = time.perf_counter()
        result = subprocess.run([str(potato), *args], cwd=HERE, env=env,
                                text=True, capture_output=True, timeout=remaining)
        elapsed = time.perf_counter() - tick
        commands.append({"args": args, "seconds": elapsed, "exit": result.returncode})
        if result.returncode != 0:
            raise AssertionError(f"{' '.join(args)} failed ({result.returncode})\n"
                                 f"{result.stdout}\n{result.stderr}")
        return result.stdout

    checked = json.loads(call(["check", *[f"{name}.ptl" for name in EXAMPLES], "--json"]))
    assert checked["ok"], checked
    assert not checked["diags"], checked  # Canonical examples also stay warning-free.
    examples = []
    for name in EXAMPLES:
        expected = None
        rows = []
        for tier in tiers:
            args = ["run", f"{name}.ptl", "--tier", tier, "--seed", "0"]
            output = call(args)
            repeated = call(args)
            assert output == repeated, f"{name}/{tier}: fixed seed output changed"
            assert output.startswith(f"{name} initial_loss="), (name, output)
            if expected is None:
                expected = output
            assert output == expected, f"{name}: tier output differs"
            events = [json.loads(line) for line in call(
                ["test", f"{name}.ptl", "--tier", tier, "--seed", "0", "--json"]
            ).splitlines() if line.strip()]
            summary = events[-1]
            assert summary.get("type") == "summary", events
            assert summary.get("ok", summary.get("failed") == 0), events
            assert summary["passed"] == 2 and summary["failed"] == 0, events
            assert summary["skipped"] == 0, events
            assert sum(event.get("type") == "pass" for event in events) == 2, events
            rows.append({"tier": tier, "passed": summary["passed"]})
        examples.append({"example": name, "stdout": expected, "tests": rows})
        print(expected, end="", flush=True)
    elapsed = time.perf_counter() - started
    assert elapsed < budget, f"M8 total {elapsed:.3f}s exceeds {budget:g}s"
    sources = {f"{name}.ptl": hashlib.sha256((HERE / f"{name}.ptl").read_bytes()).hexdigest()
               for name in EXAMPLES}
    binary_hash = hashlib.sha256(potato.read_bytes()).hexdigest() if potato.is_file() else None
    return {"work_package": "M8", "ok": True, "seconds": elapsed, "budget_seconds": budget,
            "source_sha256": sources, "potato_sha256": binary_hash,
            "threads": 1, "tiers": tiers, "examples": examples, "commands": commands}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--potato", type=Path, required=True)
    parser.add_argument("--tiers", default="vm,interp")
    parser.add_argument("--budget", type=float, default=60.0)
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    tiers = args.tiers.split(",")
    if not tiers or any(tier not in ("vm", "interp") for tier in tiers):
        parser.error("--tiers must be vm, interp, or vm,interp")
    if not 0 < args.budget <= 60:
        parser.error("--budget must be positive and at most 60 seconds")
    try:
        report = verify(args.potato.resolve(), tiers, args.budget)
    except (AssertionError, subprocess.TimeoutExpired, OSError, ValueError, KeyError) as error:
        print(f"M8 FAIL: {error}", file=sys.stderr)
        return 1
    if args.report:
        args.report.write_text(json.dumps(report, indent=2) + "\n")
    print(f"M8 PASS: {len(EXAMPLES)} examples, {2 * len(EXAMPLES) * len(tiers)} tests; "
          f"{report['seconds']:.3f}s / {args.budget:g}s")
    return 0


if __name__ == "__main__":
    sys.exit(main())

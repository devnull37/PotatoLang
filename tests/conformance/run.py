#!/usr/bin/env python3
"""Cross-engine Yukon differential tests, batching functions for C compilation."""
import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import time

from generate import batch_source, fault_program, program, sweep_program
from reduce import shrink, structural_key

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
SCRATCH = Path("/root/.cache/ptl-targets/conformance-scratch")
ENGINES = ("interp", "vm", "jit_default", "jit_eager", "native", "asm")
CODE = re.compile(r"\b(?:R2\d\d|X4\d\d|I7\d\d|[ET]\d{3})\b")


def invoke(cmd, env, timeout):
    child = subprocess.Popen([str(x) for x in cmd], stdin=subprocess.PIPE,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                             env=env, start_new_session=True)
    try:
        stdout, stderr = child.communicate(input=b"", timeout=timeout)
        status = child.returncode
    except subprocess.TimeoutExpired:
        # This session belongs only to the child we started and its compiler children.
        # Do not leave gcc/as running after a timed-out CLI process.
        try:
            os.killpg(child.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        stdout, stderr = child.communicate()
        status = 124
        stderr += b"\nconformance subprocess timeout"
    return status, stdout.decode("utf-8", "surrogateescape"), stderr.decode("utf-8", "surrogateescape")


def outcome(result, json_mode=True):
    status, stdout, stderr = result
    if json_mode:
        try:
            data = json.loads(stdout)
            if "stdout" in data and "exit" in data:
                error = data.get("error") or {}
                return {"status": status, "exit": data["exit"], "stdout": data["stdout"],
                        "code": error.get("code"), "phase": "run"}
        except (ValueError, TypeError):
            pass
    match = CODE.search(stderr)
    return {"status": status, "exit": status, "stdout": stdout,
            "code": match.group() if match else None, "phase": "run"}


def semantic(row):
    return tuple(row.get(k) for k in ("stdout", "status", "exit", "code"))


class Runner:
    def __init__(self, binary, engines=ENGINES, timeout=120):
        self.binary = Path(binary).resolve()
        self.engines = tuple(engines)
        self.timeout = timeout
        self.env = dict(os.environ, PTL_THREADS="1", PTL_JIT_THREADS="0", PTL_JIT_CACHE="0",
                        POTATO_NO_SLEEP="1", NO_COLOR="1", PTL_AOT_STATS="1")
        self.env.pop("PTL_TIER_AFTER", None)
        # Pin native linkage to this build rather than a different agent's runtime archive.
        archive = self.binary.parent / "libpotatolang.a"
        if archive.exists():
            self.env["PTL_AOT_RUNTIME"] = str(archive)
        self.counts = Counter()
        self.attempts = Counter()
        self.unsupported = Counter()
        self.native_entries = Counter()

    def check(self, path):
        rc, stdout, stderr = invoke([self.binary, "check", path, "--json"], self.env, self.timeout)
        try:
            data = json.loads(stdout)
            return not rc and data.get("ok", False), data.get("diags", [])
        except ValueError:
            return False, [{"raw": stdout + stderr}]

    def engine(self, engine, path):
        env = dict(self.env)
        env["TMPDIR"] = str(path.parent)
        if engine == "jit_eager":
            env["PTL_TIER_AFTER"] = "1,1"
        if engine in ("interp", "vm", "jit_default", "jit_eager"):
            tier = "jit" if engine.startswith("jit_") else engine
            return outcome(invoke([self.binary, "run", path, "--tier", tier,
                                   "--json", "--input", ""], env, self.timeout))
        exe = path.with_suffix("." + engine)
        if engine == "native":
            baked = invoke([self.binary, "bake", path, "--to", "exe", "-o", exe,
                            "--json"], env, self.timeout)
            for label in ("native", "fallback"):
                m = re.search(rf"{label}=\[(.*?)\]", baked[2])
                if m:
                    self.native_entries[label] += len(re.findall(r'"[^"\n]*"', m[1]))
        else:
            asm, obj = path.with_suffix(".s"), path.with_suffix(".o")
            baked = invoke([self.binary, "bake", path, "--to", "asm", "-o", asm], env, self.timeout)
            if baked[0] and "asm emission is not implemented for" in baked[2]:
                return {"phase": "unsupported", "reason": baked[2].strip()}
            if baked[0] == 0:
                baked = invoke(["as", asm, "-o", obj], env, self.timeout)
            if baked[0] == 0:
                baked = invoke(["ld", "-z", "noseparate-code", "--gc-sections", "-s",
                                "-e", "_start", obj, "-o", exe], env, self.timeout)
        if baked[0]:
            return dict(outcome(baked), phase="compile", detail=(baked[1] + baked[2])[:4000])
        return outcome(invoke([exe, "--json"] if engine == "native" else [exe], env, self.timeout),
                       json_mode=engine == "native")

    def all(self, source, directory):
        directory.mkdir(parents=True, exist_ok=True)
        path = directory / "case.ptl"
        path.write_text(source)
        try:
            return {e: self.engine(e, path) for e in self.engines}
        finally:
            for p in directory.iterdir():
                if p.is_file():
                    p.unlink()


def framed(stdout, cases):
    values = {}
    for case in cases:
        begin, end = f"@CONF_BEGIN:{case.index}\n", f"@CONF_END:{case.index}\n"
        if begin in stdout and end in stdout:
            values[case.index] = stdout.split(begin, 1)[1].split(end, 1)[0]
    return values


def batch_job(args):
    binary, engines, timeout, cases, directory = args
    runner = Runner(binary, engines, timeout)
    path = directory / "case.ptl"
    directory.mkdir(parents=True, exist_ok=True)
    path.write_text(cases[0].source if len(cases) == 1 else batch_source(cases))
    valid, diagnostics = runner.check(path)
    differences, invalid, oracle = [], [], []
    try:
        if not valid:
            # Isolate a checker rejection: never count invalid source as conformance coverage.
            if len(cases) > 1:
                totals = Counter(); attempts = Counter(); unsupported = Counter(); native = Counter()
                for case in cases:
                    part = batch_job((binary, engines, timeout, [case], directory))
                    differences += part[0]; invalid += part[1]; oracle += part[6]
                    totals.update(part[2]); attempts.update(part[3]); unsupported.update(part[4]); native.update(part[5])
                return differences, invalid, totals, attempts, unsupported, native, oracle
            return [], [{"case": asdict(cases[0]), "diags": diagnostics}], Counter(), Counter(), Counter(), Counter(), []
        rows = {e: runner.engine(e, path) for e in engines}
        if len(cases) == 1:
            for e, row in rows.items():
                runner.attempts[e] += 1
                if row["phase"] == "unsupported":
                    runner.unsupported[e] += 1
                elif row["phase"] == "run":
                    runner.counts[e] += 1
            reference = rows["interp"]
            case = cases[0]
            expected_exit = case.expected_exit if case.expected_exit is not None else int(case.expected_code is not None)
            if (reference.get("code") != case.expected_code or
                reference.get("status") != expected_exit or reference.get("exit") != expected_exit):
                oracle.append({"case": asdict(case), "interp": reference})
            for e, row in rows.items():
                if e != "interp" and row["phase"] != "unsupported" and semantic(row) != semantic(reference):
                    differences.append({"case": asdict(case), "engine": e, "reference": reference, "actual": row})
        else:
            reference = rows["interp"]
            ref_parts = framed(reference.get("stdout", ""), cases)
            for e, row in rows.items():
                runner.attempts[e] += len(cases)
                parts = framed(row.get("stdout", ""), cases)
                runner.counts[e] += len(parts)
                if row["phase"] == "unsupported":
                    # These templates always contain the same unsupported builtin,
                    # regardless of annotation, literal values or slice bounds.
                    homogeneous = len({c.family for c in cases}) == 1
                    if homogeneous and any(reason in row["reason"] for reason in (
                        "tensor matmul", "builtin tensor", "builtin tolist", "builtin parse_int",
                        "builtin parse_float", "builtin sorted", "builtin round",
                    )):
                        runner.unsupported[e] += len(cases)
                        continue
                    # Mixed batches may have one unsupported construct. Retry supported members.
                    for case in cases:
                        path.write_text(case.source)
                        actual = runner.engine(e, path)
                        if actual["phase"] == "unsupported":
                            runner.unsupported[e] += 1
                            continue
                        if actual["phase"] == "run":
                            runner.counts[e] += 1
                        expected = {"stdout": ref_parts.get(case.index), "status": 0, "exit": 0, "code": None}
                        if semantic(actual) != semantic(expected):
                            differences.append({"case": asdict(case), "engine": e, "reference": expected, "actual": actual})
                    continue
                # Healthy batches: exact process exit/code plus complete framed stdout.
                if semantic(row) == semantic(reference) and len(parts) == len(cases):
                    continue
                if (len(parts) == len(cases) == len(ref_parts) and
                    row.get("status") == reference.get("status") == 0 and
                    row.get("exit") == reference.get("exit") == 0 and
                    row.get("code") is None and reference.get("code") is None):
                    for case in cases:
                        if parts[case.index] != ref_parts[case.index]:
                            expected = dict(reference, stdout=ref_parts[case.index])
                            actual = dict(row, stdout=parts[case.index])
                            differences.append({"case": asdict(case), "engine": e,
                                                "reference": expected, "actual": actual})
                    continue
                bad = [c for c in cases if c.index not in ref_parts or c.index not in parts or
                       parts[c.index] != ref_parts[c.index]]
                if not bad:
                    bad = cases
                # Isolate independently: state/compile errors from a batch must not be mislabeled.
                for case in bad:
                    path.write_text(case.source)
                    expected = runner.engine("interp", path)
                    actual = runner.engine(e, path) if e != "interp" else expected
                    if actual["phase"] == "unsupported":
                        runner.unsupported[e] += 1
                        continue
                    if case.index not in parts and actual["phase"] == "run":
                        runner.counts[e] += 1
                    if e == "interp" and (expected.get("status") != 0 or expected.get("code")):
                        oracle.append({"case": asdict(case), "interp": expected,
                                       "reason": "success-template unexpectedly faulted"})
                    if actual["phase"] != "unsupported" and semantic(actual) != semantic(expected):
                        differences.append({"case": asdict(case), "engine": e, "reference": expected, "actual": actual})
    finally:
        for p in directory.iterdir():
            if p.is_file():
                p.unlink()
    return differences, invalid, runner.counts, runner.attempts, runner.unsupported, runner.native_entries, oracle


def digest(text):
    return hashlib.sha256(text.encode()).hexdigest()[:16]


def save_candidate(finding, cases_dir):
    case = finding["case"]
    source = case["declarations"] + case["function"] + case["call"]
    key = f"{finding['engine']}-{case['family']}-{digest(structural_key(source))}"
    path = cases_dir / (key + ".ptl")
    if not path.exists():
        path.write_text(source)
        path.with_suffix(".json").write_text(json.dumps(dict(finding, confirmed=False), indent=2) + "\n")
    return str(path.relative_to(HERE))


def recheck(a):
    runner = Runner(a.binary, timeout=a.timeout)
    confirmed, stale, invalid = [], [], []
    seen = {}
    binary_hash = hashlib.sha256(a.binary.read_bytes()).hexdigest()
    directory = a.scratch / "recheck"
    for path in sorted(a.cases.glob("*.ptl")):
        meta_path = path.with_suffix(".json")
        if not meta_path.exists():
            continue
        meta = json.loads(meta_path.read_text())
        engine = meta["engine"]
        runner.engines = ("interp", engine)
        source = path.read_text()
        directory.mkdir(parents=True, exist_ok=True)
        probe = directory / "case.ptl"

        def predicate(src):
            probe.write_text(src)
            ok, _ = runner.check(probe)
            if not ok:
                return False
            rows = runner.all(src, directory)
            # Do not reduce a runtime mismatch into a compiler rejection or another fault.
            ref, actual = rows["interp"], rows[engine]
            if actual["phase"] == "unsupported" or actual["phase"] != meta["actual"]["phase"]:
                return False
            if ref.get("code") != meta["reference"].get("code"):
                return False
            if actual.get("code") != meta["actual"].get("code"):
                return False
            return semantic(ref) != semantic(actual)

        if not predicate(source):
            meta["confirmed"] = False
            meta["stale_after_rebuild"] = True
            meta_path.write_text(json.dumps(meta, indent=2) + "\n")
            stale.append(str(path.relative_to(HERE)))
            continue
        source = shrink(source, predicate, a.reduce_budget)
        rows = runner.all(source, directory)
        key = (engine, rows["interp"].get("code"), rows[engine].get("code"), structural_key(source))
        if key in seen:
            meta.update(duplicate_of=seen[key], confirmed=True)
        else:
            meta.pop("duplicate_of", None)
            seen[key] = str(path.relative_to(HERE))
            confirmed.append(str(path.relative_to(HERE)))
        meta.update(confirmed=True, reference=rows["interp"], actual=rows[engine],
                    rechecked_binary_sha256=binary_hash)
        path.write_text(source)
        meta_path.write_text(json.dumps(meta, indent=2) + "\n")
        print(f"rechecked {path.name}: {len(source.splitlines())} lines", flush=True)
    report = {"confirmed": confirmed, "stale": stale, "invalid": invalid}
    (a.cases / "recheck.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report), flush=True)
    return bool(confirmed)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--binary", type=Path, required=True)
    ap.add_argument("--count", type=int, default=2000)
    ap.add_argument("--fault-count", type=int, default=32)
    ap.add_argument("--seed", type=int, default=20261013)
    ap.add_argument("--start", type=int, default=0)
    ap.add_argument("--batch-size", type=int, default=128)
    ap.add_argument("--mode", choices=("varied", "sweep"), default="varied")
    ap.add_argument("--jobs", type=int, choices=(1, 2), default=2)
    ap.add_argument("--timeout", type=int, default=180)
    ap.add_argument("--engines", nargs="+", choices=ENGINES, default=list(ENGINES))
    ap.add_argument("--scratch", type=Path, default=SCRATCH)
    ap.add_argument("--cases", type=Path, default=HERE / "cases")
    ap.add_argument("--report", type=Path, default=HERE / "results.json")
    ap.add_argument("--recheck", action="store_true", help="Run after rebuilding; reduce and regroup saved candidates.")
    ap.add_argument("--reduce-budget", type=int, default=80)
    a = ap.parse_args()
    if "interp" not in a.engines:
        ap.error("interp is required as the reference")
    max_batch = 2048 if a.mode == "sweep" else 512
    if not 1 <= a.batch_size <= max_batch or a.count < 0 or a.fault_count < 0:
        ap.error(f"batch size must be 1..{max_batch}; counts must be nonnegative")
    a.cases.mkdir(parents=True, exist_ok=True)
    a.scratch.mkdir(parents=True, exist_ok=True)
    if a.recheck:
        raise SystemExit(recheck(a))
    started = time.time()
    binary_hash = hashlib.sha256(a.binary.read_bytes()).hexdigest()
    counts, attempts, unsupported, native, families = Counter(), Counter(), Counter(), Counter(), Counter()
    invalid, oracle, candidates, seen, differing = [], [], [], {}, Counter()
    occurrences = Counter()
    jobs = []
    # Batch by family so an unsupported asm operation does not force every member to compile alone.
    for offset in range(a.start, a.start + a.count, a.batch_size * 16):
        buckets = {}
        for index in range(offset, min(offset + a.batch_size * 16, a.start + a.count)):
            case = (sweep_program if a.mode == "sweep" else program)(a.seed, index)
            families[case.family + ("_typed" if case.typed else "_untyped")] += 1
            buckets.setdefault(case.family, []).append(case)
        for cases in buckets.values():
            jobs.append((a.binary, a.engines, a.timeout, cases, a.scratch / f"batch-{cases[0].index}"))
    for index in range(a.fault_count):
        jobs.append((a.binary, a.engines, a.timeout, [fault_program(a.seed, index)], a.scratch / f"fault-{index}"))

    def report():
        data = {"schema": "ptl.conformance/1", "seed": a.seed, "start": a.start,
                "mode": a.mode,
                "requested_generated": a.count, "requested_faults": a.fault_count,
                "completed_jobs": completed, "total_jobs": len(jobs),
                "programs_executed": dict(counts), "programs_attempted": dict(attempts),
                "unsupported": dict(unsupported), "native_entries": dict(native),
                "families_requested": dict(families), "disagreements": dict(differing),
                "invalid_programs": invalid, "oracle_mismatches": oracle, "candidates": candidates,
                "candidate_occurrences": dict(occurrences),
                "seconds": round(time.time() - started, 3),
                "binary_sha256": binary_hash}
        a.report.parent.mkdir(parents=True, exist_ok=True)
        a.report.write_text(json.dumps(data, indent=2) + "\n")
        return data

    completed = 0
    with ThreadPoolExecutor(max_workers=a.jobs) as pool:
        for diffs, bad, executed, attempted, skipped, entries, mismatched in pool.map(batch_job, jobs):
            completed += 1
            counts.update(executed); attempts.update(attempted); unsupported.update(skipped); native.update(entries)
            invalid += bad; oracle += mismatched
            for finding in diffs:
                differing[finding["engine"]] += 1
                # Keep one representative per operation family/error class until reduction.
                c = finding["case"]
                shape = structural_key(c["declarations"] + c["function"] + c["call"])
                key = (finding["engine"], c["family"], finding["reference"].get("code"),
                       finding["actual"].get("code"), shape)
                if key not in seen:
                    seen[key] = save_candidate(finding, a.cases)
                    candidates.append(seen[key])
                occurrences[seen[key]] += 1
            data = report()
            print(json.dumps({k: data[k] for k in ("completed_jobs", "total_jobs", "programs_executed", "disagreements", "seconds")}), flush=True)
    print(json.dumps(report()), flush=True)
    raise SystemExit(bool(differing or invalid or oracle))


if __name__ == "__main__":
    main()

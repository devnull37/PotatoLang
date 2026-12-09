#!/usr/bin/env python3
"""Run the Yukon conformance corpus (WP R5) and report pass rates per tier.

  run.py [--potato PATH] [--tiers interp,vm,jit,asm] [--filter TEXT]
         [--category NAME] [--jobs N] [--json] [-v] [--bless TIER]

Each case is NAME.ptl with NAME.expect.json, optional NAME.out (expected
stdout) and optional NAME.in (stdin). See README.md for the format.

A case passes the "check" row when `potato check --json` reports exactly the
expected errors, at least the expected warnings, none of the "absent" codes,
and the expected fix level. A case passes a tier when it passes "check" and
the tier's run gives the expected exit code, error code and line, and stdout
(stdout is not compared for "pending" cases; they count as "pend").

A tier whose command the binary does not understand is reported as
unavailable. The 2.0-alpha binary is driven through the "legacy" commands of
tiers.json, so today's numbers are a baseline, not a verdict.

--bless TIER writes NAME.out for "pending" cases from TIER's stdout (only
when exit code and error already match) and marks them "oracle": "blessed".
Review the diff before you keep it.
"""
import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
AT_RE = re.compile(r"^(?P<file>.+):(?P<l>\d+):(?P<c>\d+)-(?:(?P<l2>\d+):)?(?P<c2>\d+)$")
CODE_RE = re.compile(r"\b([ERTXWAIP]\d{3})\b")
ERROR_LETTERS = "ERTXAI"


def is_error(code):
    return code[:1] in ERROR_LETTERS


# ---------------------------------------------------------------- cases

def load_cases(root, filt, category):
    out = []
    for dirpath, _, files in os.walk(root):
        for f in sorted(files):
            if not f.endswith(".ptl"):
                continue
            stem = os.path.join(dirpath, f[:-4])
            if not os.path.exists(stem + ".expect.json"):
                continue
            cid = os.path.relpath(stem, root).replace(os.sep, "/")
            cat = cid.split("/")[0]
            if filt and filt not in cid:
                continue
            if category and cat != category:
                continue
            meta = json.load(open(stem + ".expect.json", encoding="utf-8"))
            out.append({"id": cid, "cat": cat, "stem": stem, "meta": meta})
    out.sort(key=lambda c: c["id"])
    return out


def read_opt(path):
    return open(path, encoding="utf-8").read() if os.path.exists(path) else None


# ---------------------------------------------------------------- normalizing tool output

def line_of(d):
    if "at" in d and isinstance(d["at"], str):
        m = AT_RE.match(d["at"])
        if m:
            return int(m.group("l"))
    span = d.get("span")
    if isinstance(span, dict) and "line" in span:
        return span["line"]
    return None


def norm_diag(d):
    fixes = d.get("fixes")
    if fixes is None:  # 2.0-alpha: one optional fix, no level
        fixes = [{"app": "machine"}] if d.get("fix") else []
    return {"code": d.get("code"), "sev": d.get("sev") or d.get("severity"),
            "line": line_of(d), "apps": [f.get("app") for f in fixes]}


def parse_json_doc(text):
    text = text.strip()
    if not text:
        return None
    try:
        return json.loads(text)
    except ValueError:
        # NDJSON: the summary is the last line
        try:
            return json.loads(text.splitlines()[-1])
        except ValueError:
            return None


def norm_check(stdout):
    doc = parse_json_doc(stdout)
    if not isinstance(doc, dict):
        return None
    diags = doc.get("diags")
    if diags is None:
        diags = doc.get("diagnostics", [])
    return [norm_diag(d) for d in diags]


def norm_run_json(stdout, rc):
    doc = parse_json_doc(stdout)
    if not isinstance(doc, dict) or "stdout" not in doc:
        return None
    err = doc.get("error")
    if err is None:
        errs = [d for d in doc.get("diagnostics", []) if (d.get("severity") or d.get("sev")) == "error"]
        err = errs[0] if errs else None
    exit_code = doc.get("exit", doc.get("exit_code", rc))
    e = norm_diag(err) if err else None
    return {"stdout": doc.get("stdout", ""), "exit": exit_code,
            "error": {"code": e["code"], "line": e["line"]} if e else None}


def norm_run_raw(stdout, stderr, rc):
    err = None
    if rc != 0:
        m = CODE_RE.search(stderr)
        lm = re.search(r":(\d+):\d+-|\bline (\d+)", stderr)
        line = int(lm.group(1) or lm.group(2)) if lm else None
        if m or lm:
            err = {"code": m.group(1) if m else None, "line": line}
    return {"stdout": stdout, "exit": rc, "error": err}


# ---------------------------------------------------------------- running

def subst(args, file, tmp):
    return [a.replace("{file}", file).replace("{tmp}", tmp) for a in args]


def invoke(potato, args, stdin, timeout):
    with tempfile.TemporaryDirectory(prefix="ptl-r5-") as tmp:
        argv = [potato] + subst(args["argv"], args["file"], tmp)
        env = dict(os.environ, NO_COLOR="1", POTATO_NO_SLEEP="0")
        try:
            p = subprocess.run(argv, input=(stdin or "").encode("utf-8"), capture_output=True,
                               cwd=tmp, env=env, timeout=timeout)
        except subprocess.TimeoutExpired:
            return None, "", "timeout after %ss" % timeout
        return p.returncode, p.stdout.decode("utf-8", "replace"), p.stderr.decode("utf-8", "replace")


def probe_tiers(potato, cfg, wanted):
    """Decide which command (cmd or legacy) each tier uses, or None."""
    chosen = {}
    with tempfile.TemporaryDirectory(prefix="ptl-r5-probe-") as tmp:
        f = os.path.join(tmp, "probe.ptl")
        with open(f, "w") as fh:
            fh.write('print("hi")\n')
        for name in wanted:
            t = cfg["tiers"].get(name)
            chosen[name] = None
            if not t:
                continue
            for key in ("cmd", "legacy"):
                if key not in t:
                    continue
                rc, out, err = invoke(potato, {"argv": t[key], "file": f}, "", 60)
                if rc is None:
                    continue
                if t["mode"] == "json":
                    ok = norm_run_json(out, rc) is not None
                else:
                    text = (out + err).lower()
                    ok = rc != 127 and not (rc == 2 and ("usage" in text or "option" in text))
                if ok:
                    chosen[name] = (key, t[key], t["mode"])
                    break
    return chosen


def expected_of(meta):
    check = meta.get("check", [])
    errs = [d for d in check if is_error(d["code"])]
    error = meta.get("error")
    if error is None and errs:
        error = errs[0]
    exit_code = meta.get("exit", 1 if error else 0)
    return check, error, exit_code


def judge_check(case, diags):
    meta = case["meta"]
    check, _, _ = expected_of(meta)
    if diags is None:
        return "check output is not JSON"
    any_line = {d["code"] for d in check if d.get("line") is None}
    want_err = sorted((d["code"], d.get("line")) for d in check if is_error(d["code"]))
    got_err = sorted((d["code"], None if d["code"] in any_line else d["line"])
                     for d in diags if d["sev"] == "error")
    if want_err != got_err:
        return "errors: want %s, got %s" % (fmt_pairs(want_err), fmt_pairs(got_err))
    got_all = {(d["code"], d["line"]) for d in diags}
    for d in check:
        if not is_error(d["code"]) and (d["code"], d.get("line")) not in got_all and not (
                d.get("line") is None and any(c == d["code"] for c, _ in got_all)):
            return "missing %s at line %s (got %s)" % (d["code"], d.get("line"), fmt_pairs(sorted(got_all)))
    for code in meta.get("absent", []):
        if any(d["code"] == code for d in diags):
            return "%s must not be reported" % code
    if meta.get("fix") and check:
        first = check[0]
        hit = [d for d in diags if d["code"] == first["code"] and first.get("line") in (None, d["line"])]
        if not hit or meta["fix"] not in hit[0]["apps"]:
            return "%s has no %s fix" % (first["code"], meta["fix"])
    return None


def judge_run(case, res, expected_out):
    meta = case["meta"]
    _, error, exit_code = expected_of(meta)
    if res is None:
        return "run output is not a ptl.run document"
    if res["exit"] != exit_code:
        detail = " (%s)" % fmt_err(res["error"]) if res["error"] else ""
        return "exit: want %s, got %s%s" % (exit_code, res["exit"], detail)
    if error:
        got = res["error"]
        if not got or got["code"] != error["code"] or error.get("line") not in (None, got["line"]):
            return "error: want %s, got %s" % (fmt_err(error), fmt_err(got))
    elif res["error"] and exit_code == 0:
        return "unexpected error %s" % fmt_err(res["error"])
    if meta.get("oracle") != "pending" and expected_out is not None and res["stdout"] != expected_out:
        return "stdout differs:\n" + short_diff(expected_out, res["stdout"])
    return None


def fmt_pairs(pairs):
    return "[" + ", ".join("%s@%s" % (c, "?" if l is None else l) for c, l in pairs) + "]"


def fmt_err(e):
    return "%s@%s" % (e["code"], e.get("line", "?")) if e else "none"


def short_diff(want, got):
    w, g = want.splitlines(), got.splitlines()
    for i in range(max(len(w), len(g))):
        a = w[i] if i < len(w) else "<eof>"
        b = g[i] if i < len(g) else "<eof>"
        if a != b:
            return "    line %d: want %r\n    line %d: got  %r" % (i + 1, a[:160], i + 1, b[:160])
    return "    (trailing newline differs)"


def run_case(potato, cfg, tiers, case):
    stem = case["stem"]
    file = stem + ".ptl"
    stdin = read_opt(stem + ".in")
    out = read_opt(stem + ".out")
    timeout = case["meta"].get("timeout", 30)
    r = {"id": case["id"], "cat": case["cat"], "pending": case["meta"].get("oracle") == "pending",
         "check": None, "tiers": {}}
    rc, so, se = invoke(potato, {"argv": cfg["check"]["cmd"], "file": file}, stdin, timeout)
    r["check"] = se if rc is None else judge_check(case, norm_check(so))
    for name, how in tiers.items():
        if how is None:
            continue
        if case["meta"].get("run") is False:
            r["tiers"][name] = (None, None)
            continue
        _, argv, mode = how
        rc, so, se = invoke(potato, {"argv": argv, "file": file}, stdin, timeout)
        if rc is None:
            r["tiers"][name] = (se, None)
            continue
        res = norm_run_json(so, rc) if mode == "json" else norm_run_raw(so, se, rc)
        r["tiers"][name] = (judge_run(case, res, out), res)
    return r


# ---------------------------------------------------------------- report

def status(r, tier):
    if tier == "check":
        return "pass" if r["check"] is None else "fail"
    t = r["tiers"].get(tier)
    if t is None:
        return "skip"
    if r["check"] is not None or t[0] is not None:
        return "fail"
    return "pend" if r["pending"] else "pass"


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--potato", default=os.environ.get("POTATO"))
    ap.add_argument("--tiers", default="interp,vm,jit,asm")
    ap.add_argument("--filter", default="")
    ap.add_argument("--category", default="")
    ap.add_argument("--jobs", type=int, default=4)
    ap.add_argument("--json", action="store_true")
    ap.add_argument("-v", "--verbose", action="count", default=0)
    ap.add_argument("--bless")
    a = ap.parse_args()

    potato = a.potato
    if not potato:
        for cand in ("potato_lang/target/release/potato", "potato_lang/target/debug/potato"):
            if os.path.exists(os.path.join(ROOT, cand)):
                potato = os.path.join(ROOT, cand)
                break
        potato = potato or shutil.which("potato")
    if not potato:
        print("run.py: no potato binary (build it or pass --potato)", file=sys.stderr)
        return 2
    if os.path.exists(potato):
        potato = os.path.abspath(potato)
    cfg = json.load(open(os.path.join(HERE, "tiers.json")))
    wanted = [t for t in a.tiers.split(",") if t]
    if a.bless and a.bless not in wanted:
        wanted.append(a.bless)
    tiers = probe_tiers(potato, cfg, wanted)
    cases = load_cases(HERE, a.filter, a.category)
    t0 = time.time()
    with ThreadPoolExecutor(max_workers=max(1, a.jobs)) as pool:
        results = list(pool.map(lambda c: run_case(potato, cfg, tiers, c), cases))
    secs = time.time() - t0

    rows = ["check"] + wanted
    cats = sorted({r["cat"] for r in results})
    summary = {}
    for row in rows:
        counts = {"pass": 0, "fail": 0, "pend": 0, "skip": 0}
        for r in results:
            counts[status(r, row)] += 1
        n = len(results)
        avail = row == "check" or tiers.get(row) is not None
        summary[row] = dict(counts, total=n, available=avail,
                            via=(tiers[row][0] if row != "check" and tiers.get(row) else None),
                            rate=round(100.0 * counts["pass"] / n, 1) if n and avail else None)
    by_cat = {c: {row: sum(1 for r in results if r["cat"] == c and status(r, row) == "pass") for row in rows}
              for c in cats}
    cat_n = {c: sum(1 for r in results if r["cat"] == c) for c in cats}

    if a.bless:
        blessed = 0
        for r, c in zip(results, cases):
            t = r["tiers"].get(a.bless)
            if r["pending"] and t and t[0] is None and t[1] is not None:
                with open(c["stem"] + ".out", "w", encoding="utf-8", newline="") as fh:
                    fh.write(t[1]["stdout"])
                meta = dict(c["meta"], oracle="blessed", blessed_from=a.bless)
                with open(c["stem"] + ".expect.json", "w", encoding="utf-8") as fh:
                    fh.write(json.dumps(meta, ensure_ascii=False) + "\n")
                blessed += 1
        print("blessed %d pending case(s) from %s" % (blessed, a.bless), file=sys.stderr)

    failures = []
    for r in results:
        for row in rows:
            if status(r, row) != "fail":
                continue
            why = r["check"] if (row == "check" or r["check"] is not None) else r["tiers"][row][0]
            failures.append({"id": r["id"], "tier": row, "why": why})

    if a.json:
        print(json.dumps({"schema": "ptl.corpus-report/1", "potato": potato, "cases": len(results),
                          "seconds": round(secs, 1), "tiers": summary,
                          "categories": {c: dict(by_cat[c], total=cat_n[c]) for c in cats},
                          "failures": failures}, ensure_ascii=False, sort_keys=True))
        return 0 if all(s["fail"] == 0 for s in summary.values() if s["available"]) else 1

    print("Yukon conformance corpus: %d cases, potato = %s (%.1f s)" % (len(results), potato, secs))
    print("%-8s %6s %6s %6s %6s %7s  %s" % ("tier", "pass", "fail", "pend", "total", "rate", "note"))
    for row in rows:
        s = summary[row]
        if not s["available"]:
            print("%-8s %6s %6s %6s %6d %7s  %s" % (row, "-", "-", "-", s["total"], "-", "unavailable"))
            continue
        note = "front end (potato check)" if row == "check" else (
            "2.0-alpha legacy flags" if s["via"] == "legacy" else "")
        print("%-8s %6d %6d %6d %6d %6.1f%%  %s" % (row, s["pass"], s["fail"], s["pend"], s["total"],
                                                   s["rate"], note))
    print()
    print("%-10s %6s " % ("category", "cases") + " ".join("%7s" % r for r in rows))
    for c in cats:
        print("%-10s %6d " % (c, cat_n[c]) + " ".join(
            "%7s" % (by_cat[c][r] if summary[r]["available"] else "-") for r in rows))
    if a.verbose:
        print()
        limit = None if a.verbose > 1 else 40
        for f in failures[:limit]:
            print("FAIL %-6s %s: %s" % (f["tier"], f["id"], f["why"]))
        if limit and len(failures) > limit:
            print("... %d more (use -vv)" % (len(failures) - limit))
    return 0 if all(s["fail"] == 0 for s in summary.values() if s["available"]) else 1


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""Spec page tooling for ptl2 "Yukon" (work package F1).

The spec is SPEC.md (core) plus spec/{builtins,ml,errors,tools}.md. Every ```ptl code block in those
pages is a test. This script keeps them honest until `potato spec --check` exists.

  python3 scripts/spec.py extract          write examples/spec/<section>_<NN>.ptl + manifest.json
  python3 scripts/spec.py verify           blocks extracted and up to date, expected outputs present,
                                           "not Python" table covers DESIGN-YUKON 1.2 (no deps)
  uv run --no-project --with tiktoken python3 scripts/spec.py tokens
                                           o200k token counts; core must be <= 2,500
  python3 scripts/spec.py run [--potato BIN] [--update-xfail]
                                           run every block with a potato binary; blocks listed in
                                           examples/spec/xfail.txt may fail until F4/R3 land
  python3 scripts/spec.py all              verify + tokens (+ run when --potato is given)

Fence info strings choose how a block is checked (the info after `ptl` is not shown when rendered):
  ```ptl              run it; stdout must equal <name>.out (stdin from <name>.in when present)
  ```ptl test         `potato test` must pass
  ```ptl check        `potato check` must be clean (for blocks that need data files)
  ```ptl fail CODE    `potato check`/`run` must report CODE
"""

import argparse
import difflib
import json
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PAGES = [
    ("core", "SPEC.md"),
    ("builtins", "spec/builtins.md"),
    ("ml", "spec/ml.md"),
    ("errors", "spec/errors.md"),
    ("tools", "spec/tools.md"),
]
OUT_DIR = os.path.join(ROOT, "examples", "spec")
MANIFEST = os.path.join(OUT_DIR, "manifest.json")
XFAIL = os.path.join(OUT_DIR, "xfail.txt")
CORE_BUDGET = 2500
ML_TARGET = 600  # "about 600 tokens" (DESIGN-YUKON 3.9); reported, not enforced
MODES = ("run", "test", "check", "fail")

# DESIGN-YUKON 1.2 rows whose decision makes ptl mean something different from Python 3 / NumPy /
# PyTorch. Each one needs a row of the core "not Python" table; the regex must match that table.
# Rows of 1.2 that keep Python's meaning (print/return, f-strings, range, round, input, Python names,
# axis=, optional annotations, 4-space indent) or are not language semantics (GC, BLAS, asm role,
# diagnostics format, bakers, GPU, constrained decoding, contracts, borrow checker) are not listed.
NOT_PYTHON_ROWS = [
    ("`end` vs indentation", r"`end` closes every block"),
    ("one-line forms not adopted", r"no one-line blocks"),
    ("shared lists vs value semantics", r"assignment, arguments and returns copy"),
    ("value semantics: let / parameters immutable (E107)", r"E107"),
    ("Result/try vs abort", r"`fail\(\"m\"\)` aborts"),
    ("option spelling `T | None` (narrowing required)", r"narrow `T \\\| None`"),
    ("mutable default (defaults per call)", r"defaults are new on each call"),
    ("no async in 2.0 (and no class/try/yield)", r"`async`"),
    ("float('inf') idiom vs the finite rule", r"NaN and new inf abort"),
    ("tensor NaN aborts at source (X406)", r"X406"),
    ("strict broadcasting with the bias rule (X402)", r"X402"),
    ("no_grad removed; functional grad", r"`no_grad`"),
    # Not 1.2 rows, but required by 3.9 item (4) or by section 2 as meaning changes:
    ("3.9: let/var declarations (E109)", r"`let x = 1`"),
    ("3.9: no truthiness (T308)", r"T308"),
    ("3.9: int overflow is an error", r"`int` is 64-bit"),
    ("2.8: closures capture values", r"`lambda` keeps values"),
    ("2.3: `is` only for None", r"`is` only in `is None`"),
    ("2.5: `+` with a str converts", r"`\+` with a `str` converts"),
    ("2.9: imports load sibling files", r"`import util` loads `util.ptl`"),
]

FENCE_RE = re.compile(r"^```(\S*)[ \t]*(.*)$")


def read(path):
    with open(os.path.join(ROOT, path), encoding="utf-8") as f:
        return f.read()


def blocks():
    """Every ```ptl block of every page, in page order."""
    out = []
    for section, path in PAGES:
        lines = read(path).split("\n")
        i, n = 0, 0
        while i < len(lines):
            m = FENCE_RE.match(lines[i])
            if not m or m.group(1) == "":
                i += 1
                continue
            lang, info = m.group(1), m.group(2).split()
            start = i + 1
            j = start
            while j < len(lines) and lines[j].rstrip() != "```":
                j += 1
            if j == len(lines):
                sys.exit(f"{path}:{i + 1}: code block never closed")
            if lang == "ptl":
                n += 1
                mode = info[0] if info else "run"
                if mode not in MODES:
                    sys.exit(f"{path}:{i + 1}: unknown block mode {mode!r} (use {', '.join(MODES)})")
                code = info[1] if mode == "fail" and len(info) > 1 else None
                if mode == "fail" and not code:
                    sys.exit(f"{path}:{i + 1}: `ptl fail` needs a code, e.g. ```ptl fail X402")
                out.append({
                    "name": f"{section}_{n:02d}",
                    "section": section,
                    "source": f"{path}:{start + 1}",
                    "mode": mode,
                    "code": code,
                    "text": "\n".join(lines[start:j]) + "\n",
                })
            i = j + 1
    return out


def manifest_json(bs):
    items = []
    for b in bs:
        item = {"name": b["name"], "file": b["name"] + ".ptl", "source": b["source"], "mode": b["mode"]}
        if b["code"]:
            item["code"] = b["code"]
        if b["mode"] == "run":
            item["stdout"] = b["name"] + ".out"
            if os.path.exists(os.path.join(OUT_DIR, b["name"] + ".in")):
                item["stdin"] = b["name"] + ".in"
        items.append(item)
    return json.dumps({"schema": "ptl.spec-blocks/1", "blocks": items}, indent=1) + "\n"


def cmd_extract(_args):
    bs = blocks()
    os.makedirs(OUT_DIR, exist_ok=True)
    keep = {b["name"] + ".ptl" for b in bs}
    runs = {b["name"] for b in bs if b["mode"] == "run"}
    for f in sorted(os.listdir(OUT_DIR)):
        base, ext = os.path.splitext(f)
        if (ext == ".ptl" and f not in keep) or (ext in (".out", ".in") and base not in runs):
            os.remove(os.path.join(OUT_DIR, f))
            print(f"removed {f}")
    for b in bs:
        path = os.path.join(OUT_DIR, b["name"] + ".ptl")
        old = open(path, encoding="utf-8").read() if os.path.exists(path) else None
        if old != b["text"]:
            with open(path, "w", encoding="utf-8") as f:
                f.write(b["text"])
            print(f"wrote {b['name']}.ptl ({b['source']}, {b['mode']})")
    with open(MANIFEST, "w", encoding="utf-8") as f:
        f.write(manifest_json(bs))
    print(f"{len(bs)} blocks -> examples/spec/")
    return 0


def not_python_table():
    text = read("SPEC.md")
    m = re.search(r"^## Not Python\n(.*?)(?=^## )", text, re.S | re.M)
    if not m:
        return None
    return "\n".join(l for l in m.group(1).split("\n") if l.startswith("|"))


def cmd_verify(_args):
    problems = []
    bs = blocks()
    keep = set()
    for b in bs:
        keep.add(b["name"] + ".ptl")
        path = os.path.join(OUT_DIR, b["name"] + ".ptl")
        if not os.path.exists(path):
            problems.append(f"{b['source']}: block not extracted ({b['name']}.ptl missing)")
        elif open(path, encoding="utf-8").read() != b["text"]:
            problems.append(f"{b['source']}: {b['name']}.ptl is out of date")
        if b["mode"] == "run" and not os.path.exists(os.path.join(OUT_DIR, b["name"] + ".out")):
            problems.append(f"{b['source']}: {b['name']}.out (expected stdout) is missing")
    if os.path.isdir(OUT_DIR):
        for f in sorted(os.listdir(OUT_DIR)):
            base, ext = os.path.splitext(f)
            if (ext == ".ptl" and f not in keep) or (
                    ext in (".out", ".in") and base not in {b["name"] for b in bs if b["mode"] == "run"}):
                problems.append(f"examples/spec/{f}: no block in the spec makes this file")
    if not os.path.exists(MANIFEST) or open(MANIFEST, encoding="utf-8").read() != manifest_json(bs):
        problems.append("examples/spec/manifest.json is out of date")
    names = {b["name"] for b in bs}
    for name in read_xfail():
        if name not in names:
            problems.append(f"examples/spec/xfail.txt: {name} is not a block")
    table = not_python_table()
    if table is None:
        problems.append("SPEC.md: no '## Not Python' section")
    else:
        for row, pat in NOT_PYTHON_ROWS:
            if not re.search(pat, table):
                problems.append(f"SPEC.md: 'Not Python' table has no row for: {row}")
    for p in problems:
        print(p)
    print(f"verify: {len(bs)} blocks, {len(NOT_PYTHON_ROWS)} not-Python rows, "
          f"{'ok' if not problems else str(len(problems)) + ' problem(s)'}")
    return 1 if problems else 0


def cmd_tokens(_args):
    try:
        import tiktoken
    except ImportError:
        print("tiktoken is missing; run: uv run --no-project --with tiktoken python3 scripts/spec.py tokens")
        return 2
    enc = tiktoken.get_encoding("o200k_base")
    rc = 0
    for section, path in PAGES:
        n = len(enc.encode(read(path)))
        note = ""
        if section == "core":
            note = f"(budget {CORE_BUDGET})"
            if n > CORE_BUDGET:
                note += " OVER BUDGET"
                rc = 1
        elif section == "ml":
            note = f"(target about {ML_TARGET})"
        print(f"{path:20} {n:6} o200k tokens {note}")
    return rc


def read_xfail():
    if not os.path.exists(XFAIL):
        return []
    out = []
    for line in open(XFAIL, encoding="utf-8"):
        line = line.split("#", 1)[0].strip()
        if line:
            out.append(line)
    return out


def run_block(potato, b, timeout):
    """Returns (ok, detail)."""
    file = b["name"] + ".ptl"

    def call(*argv, stdin=None):
        try:
            p = subprocess.run([potato, *argv], cwd=OUT_DIR, input=stdin, capture_output=True,
                               text=True, timeout=timeout)
            return p.returncode, p.stdout, p.stderr
        except subprocess.TimeoutExpired:
            return None, "", "timeout"

    if b["mode"] == "run":
        inp = os.path.join(OUT_DIR, b["name"] + ".in")
        stdin = open(inp, encoding="utf-8").read() if os.path.exists(inp) else ""
        want = open(os.path.join(OUT_DIR, b["name"] + ".out"), encoding="utf-8").read()
        rc, out, err = call("run", file, stdin=stdin)
        if rc == 0 and out == want:
            return True, ""
        diff = "".join(difflib.unified_diff(want.splitlines(True), out.splitlines(True), "expected", "got"))
        return False, f"exit {rc}\n{diff}{err.strip()[:400]}"
    if b["mode"] in ("test", "check"):
        rc, out, err = call(b["mode"], file)
        return rc == 0, f"exit {rc}\n{(out + err).strip()[:400]}"
    # fail CODE: the code must be reported as a diagnostic code (JSON "code" field or the one-line
    # format "PATH:L:C-C2 CODE ..."), not merely appear in echoed source text.
    reported = re.compile(r'"code"\s*:\s*"%s"|^\S+:\d+:\d+-\S+ %s ' % (b["code"], b["code"]), re.M)
    rc, out, err = call("check", file, "--json")
    if rc != 0 and reported.search(out + err):
        return True, ""
    rc2, out2, err2 = call("run", file)
    if rc2 != 0 and reported.search(out2 + err2):
        return True, ""
    return False, f"{b['code']} not reported (check exit {rc}, run exit {rc2})\n{(out2 + err2).strip()[:400]}"


def cmd_run(args):
    potato = args.potato or os.environ.get("POTATO") or os.path.join(ROOT, "potato_lang/target/release/potato")
    if not os.path.exists(potato):
        print(f"no potato binary at {potato}; build it or pass --potato")
        return 2
    potato = os.path.abspath(potato)
    xfail = set(read_xfail())
    counts = {"PASS": 0, "FAIL": 0, "XFAIL": 0, "XPASS": 0}
    failing = []
    for b in blocks():
        ok, detail = run_block(potato, b, args.timeout)
        if not ok:
            failing.append(b["name"])
        status = ("XPASS" if ok else "XFAIL") if b["name"] in xfail else ("PASS" if ok else "FAIL")
        counts[status] += 1
        if status != "XFAIL" or args.verbose:
            print(f"{status:5} {b['name']:12} {b['source']} ({b['mode']}{' ' + b['code'] if b['code'] else ''})")
        if status == "FAIL" or (status == "XFAIL" and args.verbose):
            for line in detail.splitlines()[:20]:
                print(f"      {line}")
        if status == "XPASS":
            print("      passes now: remove it from examples/spec/xfail.txt")
    print("run: " + ", ".join(f"{v} {k}" for k, v in counts.items()))
    if args.update_xfail:
        with open(XFAIL, "w", encoding="utf-8") as f:
            f.write("# Spec blocks that fail on the current potato (expected until F4/R3 land).\n"
                    "# Regenerate: python3 scripts/spec.py run --update-xfail. Remove lines as blocks pass.\n")
            for name in failing:
                f.write(name + "\n")
        print(f"wrote examples/spec/xfail.txt ({len(failing)} blocks)")
        return 0
    return 1 if counts["FAIL"] else 0


def cmd_all(args):
    rc = cmd_verify(args)
    rc = max(rc, cmd_tokens(args))
    if args.potato:
        rc = max(rc, cmd_run(args))
    return rc


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("command", choices=["extract", "verify", "tokens", "run", "all"])
    ap.add_argument("--potato", help="potato binary (default: $POTATO or potato_lang/target/release/potato)")
    ap.add_argument("--timeout", type=float, default=10.0, help="seconds per block (run)")
    ap.add_argument("--update-xfail", action="store_true", help="run: write the failing blocks to xfail.txt")
    ap.add_argument("-v", "--verbose", action="store_true")
    args = ap.parse_args()
    return {"extract": cmd_extract, "verify": cmd_verify, "tokens": cmd_tokens, "run": cmd_run,
            "all": cmd_all}[args.command](args)


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""Unpack a case bundle into corpus files (authoring aid for WP R5).

  add_cases.py BUNDLE [--force]

A bundle is plain text. Each case starts with a header line:

  ### <category>/<name> [key=value ...]

followed by the program, then optional sections `--- in` (stdin) and
`--- out` (expected stdout, hand oracle). Keys:

  check=E107@2,W505@4   diagnostics `potato check --json` must give (CODE@LINE)
  error=R201@3          the run error (default: the first error in check)
  exit=N                exit code (default: 1 with an error, else 0)
  fix=machine           the first check diagnostic must offer this fix level
  absent=W504,W505      codes that must not be reported
  oracle=cpython|hand|pending
                        default: hand when there is an `--- out` section or an
                        error, else cpython (run regen_python.py afterwards)
  prelude=1             the CPython conversion adds spud/read_all/... helpers
  timeout=S             per-run limit in seconds (default 30)
  tags=a,b

Existing files are kept unless --force is given.
"""
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ERROR_LETTERS = "ERTXAI"


def parse_pairs(v):
    out = []
    for item in v.split(","):
        code, _, line = item.partition("@")
        out.append({"code": code, "line": int(line)})
    return out


def write_case(cid, opts, prog, stdin, out, force):
    stem = os.path.join(HERE, cid)
    if os.path.exists(stem + ".ptl") and not force:
        print("keep   " + cid)
        return
    os.makedirs(os.path.dirname(stem), exist_ok=True)
    meta = {}
    check = parse_pairs(opts["check"]) if "check" in opts else []
    error = parse_pairs(opts["error"])[0] if "error" in opts else None
    has_err = error or any(d["code"][0] in ERROR_LETTERS for d in check)
    oracle = opts.get("oracle") or ("hand" if (out is not None or has_err) else "cpython")
    meta["oracle"] = oracle
    if error is None and has_err:
        error = next(d for d in check if d["code"][0] in ERROR_LETTERS)
    meta["exit"] = int(opts["exit"]) if "exit" in opts else (1 if error else 0)
    if check:
        meta["check"] = check
    if error:
        meta["error"] = error
    if "fix" in opts:
        meta["fix"] = opts["fix"]
    if "absent" in opts:
        meta["absent"] = opts["absent"].split(",")
    if opts.get("prelude"):
        meta["py_prelude"] = True
    if "timeout" in opts:
        meta["timeout"] = int(opts["timeout"])
    if "tags" in opts:
        meta["tags"] = opts["tags"].split(",")
    with open(stem + ".ptl", "w", encoding="utf-8", newline="") as fh:
        fh.write(prog)
    with open(stem + ".expect.json", "w", encoding="utf-8") as fh:
        fh.write(json.dumps(meta, ensure_ascii=False) + "\n")
    if stdin is not None:
        with open(stem + ".in", "w", encoding="utf-8", newline="") as fh:
            fh.write(stdin)
    if oracle in ("hand",):
        with open(stem + ".out", "w", encoding="utf-8", newline="") as fh:
            fh.write(out or "")
    print("wrote  " + cid)


def main(argv):
    if not argv:
        print(__doc__)
        return 2
    force = "--force" in argv
    text = open(argv[0], encoding="utf-8").read()
    blocks = text.split("\n### ")
    blocks[0] = blocks[0][4:] if blocks[0].startswith("### ") else blocks[0]
    first = text.startswith("### ")
    for i, b in enumerate(blocks):
        if i == 0 and not first:
            continue
        head, _, rest = b.partition("\n")
        parts = head.split()
        cid, opts = parts[0], dict(p.split("=", 1) for p in parts[1:])
        sections = {"prog": [], "in": None, "out": None}
        cur = "prog"
        for line in rest.split("\n"):
            if line in ("--- in", "--- out"):
                cur = line[4:]
                sections[cur] = []
                continue
            sections[cur].append(line)

        def join(lines, keep_empty):
            while lines and lines[-1] == "":
                lines.pop()
            if lines is None:
                return None
            return "\n".join(lines) + "\n" if lines else ("" if keep_empty else "")

        prog = join(sections["prog"], False)
        stdin = join(sections["in"], True) if sections["in"] is not None else None
        out = join(sections["out"], True) if sections["out"] is not None else None
        write_case(cid, opts, prog, stdin, out, force)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

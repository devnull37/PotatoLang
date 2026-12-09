#!/usr/bin/env python3
"""A fake `potato` for testing run.py itself (not a Yukon implementation).

  run.py --potato tests/yukon/selftest_mock.py

`check` echoes the case's expected diagnostics as a ptl.check/2 document.
`run`/`bake --run` replay the expected outcome: CPython-oracle cases really run
through pyconv + CPython; the rest replay NAME.out and the expected error.
A correct runner must report 100% on every tier (pending cases count as pend).
"""
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import pyconv  # noqa: E402


def diag(code, line, file, apps=()):
    return {"code": code, "sev": "warning" if code[0] in "WP" else "error",
            "at": "%s:%d:1-2" % (file, line), "msg": "mock",
            "fixes": [{"id": code + ".mock", "app": a, "title": "mock", "edits": []} for a in apps]}


def main(argv):
    cmd, file = argv[0], argv[1]
    stem = file[:-4]
    meta = json.load(open(stem + ".expect.json")) if os.path.exists(stem + ".expect.json") else {"oracle": "cpython"}
    rel = os.path.basename(file)
    if cmd == "check":
        diags = [diag(d["code"], d.get("line", 1), rel, [meta["fix"]] if meta.get("fix") and i == 0 else [])
                 for i, d in enumerate(meta.get("check", []))]
        print(json.dumps({"schema": "ptl.check/2", "ok": not any(d["sev"] == "error" for d in diags),
                          "files": 1, "diags": diags, "truncated": None}))
        return 1 if any(d["sev"] == "error" for d in diags) else 0
    err = meta.get("error")
    exit_code = meta.get("exit", 1 if err else 0)
    if meta.get("oracle") == "cpython":
        code = pyconv.convert(open(file, encoding="utf-8").read(), meta.get("py_prelude", False))
        p = subprocess.run([sys.executable, "-I", "-c", code], input=sys.stdin.buffer.read(),
                           capture_output=True, env=dict(os.environ, PYTHONHASHSEED="0", PYTHONUTF8="1"))
        out, exit_code = p.stdout.decode("utf-8"), p.returncode
    else:
        out = open(stem + ".out", encoding="utf-8").read() if os.path.exists(stem + ".out") else "?"
    if cmd == "bake":  # raw mode, like the asm tier
        sys.stdout.write(out)
        if err:
            sys.stderr.write("%s:%d:1-2 %s mock\n" % (rel, err.get("line", 1), err["code"]))
        return exit_code
    print(json.dumps({"schema": "ptl.run/2", "ok": exit_code == 0, "exit": exit_code, "stdout": out,
                      "stdout_truncated": False, "ms": 0, "tier": "mock",
                      "error": diag(err["code"], err.get("line", 1), rel) if err else None}))
    return exit_code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

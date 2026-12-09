"""Authoring sources for the tasks. `cd gen && python3 b1.py` (... b8.py) rewrites tasks/; `python3 sets.py`
writes ../sets/. Expected outputs written here by hand are checked by verify_refs.py; the rest come from ref.py."""
import json, os, subprocess, sys, textwrap

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "tasks")


def emit(tid, category, md, ref, tests, compare="exact", tol=None, tags=(), extra=None, files=None):
    """extra: more task.json keys (e.g. "trap", "mutation"). files: {name: text} written next to ref.py."""
    d = os.path.join(ROOT, tid)
    os.makedirs(os.path.join(d, "tests"), exist_ok=True)
    for f in os.listdir(os.path.join(d, "tests")):
        os.remove(os.path.join(d, "tests", f))
    with open(os.path.join(d, "task.md"), "w") as f:
        f.write(textwrap.dedent(md).strip() + "\n")
    ref_path = os.path.join(d, "ref.py")
    with open(ref_path, "w") as f:
        f.write(textwrap.dedent(ref).strip() + "\n")
    meta = {"id": tid, "category": category, "compare": compare, "tags": list(tags)}
    if tol is not None:
        meta["tol"] = tol
    meta.update(extra or {})
    for name, text in (files or {}).items():
        with open(os.path.join(d, name), "w") as f:
            f.write(textwrap.dedent(text).strip() + "\n")
    with open(os.path.join(d, "task.json"), "w") as f:
        json.dump(meta, f, indent=2)
        f.write("\n")
    hand = 0
    for i, t in enumerate(tests, 1):
        inp, exp = t if isinstance(t, tuple) else (t, None)
        if not inp.endswith("\n"):
            inp += "\n"
        name = f"{i:02d}"
        with open(os.path.join(d, "tests", name + ".in"), "w") as f:
            f.write(inp)
        if exp is None:
            r = subprocess.run([sys.executable, ref_path], input=inp, capture_output=True, text=True, timeout=30, encoding="utf-8", env={**os.environ, "PYTHONUTF8": "1"})
            if r.returncode != 0:
                raise SystemExit(f"{tid}/{name}: ref failed: {r.stderr}")
            exp = r.stdout
        else:
            hand += 1
            if not exp.endswith("\n"):
                exp += "\n"
        with open(os.path.join(d, "tests", name + ".out"), "w") as f:
            f.write(exp)
    print(f"{tid}: {len(tests)} tests ({hand} hand-written expected)")

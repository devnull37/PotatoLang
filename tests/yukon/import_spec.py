#!/usr/bin/env python3
"""Import the spec code blocks of WP F1 into the corpus (spec/f1/).

  import_spec.py [SRC_DIR] [--force]     (default SRC_DIR: examples/spec)

For each SRC_DIR/NAME.ptl (with optional NAME.in / NAME.out next to it, and its
entry in SRC_DIR/manifest.json: mode run|test|check|fail, code):
  * mode "fail"              -> expects that code (static unless it is an R code;
                                the line is not compared)
  * mode "check"             -> "run": false (only `potato check` must be clean)
  * NAME.out exists          -> "oracle": "hand" with that stdout
  * pyconv can convert it    -> "oracle": "cpython" (run regen_python.py next)
  * otherwise                -> "oracle": "pending" (stdout not compared until
                                someone writes NAME.out or blesses a tier)
Existing corpus files are kept unless --force is given.
"""
import json
import os
import shutil
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, HERE)
import pyconv  # noqa: E402


def main(argv):
    force = "--force" in argv
    args = [a for a in argv if not a.startswith("--")]
    src = args[0] if args else os.path.join(ROOT, "examples", "spec")
    if not os.path.isdir(src):
        print("import_spec: %s does not exist yet (F1 has not landed)" % src)
        return 0
    dst = os.path.join(HERE, "spec", "f1")
    os.makedirs(dst, exist_ok=True)
    counts = {"hand": 0, "cpython": 0, "pending": 0, "kept": 0}
    manifest = {}
    mpath = os.path.join(src, "manifest.json")
    if os.path.exists(mpath):
        manifest = {b["name"]: b for b in json.load(open(mpath, encoding="utf-8")).get("blocks", [])}
    for f in sorted(os.listdir(src)):
        if not f.endswith(".ptl"):
            continue
        name = f[:-4]
        out = os.path.join(dst, name)
        if os.path.exists(out + ".ptl") and not force:
            counts["kept"] += 1
            continue
        prog = open(os.path.join(src, f), encoding="utf-8").read()
        meta = {"exit": 0, "tags": ["f1"]}
        block = manifest.get(name, {})
        mode = block.get("mode", "run")
        meta["tags"].append("mode:" + mode)
        if mode == "fail" and block.get("code"):
            code = block["code"]
            meta["exit"] = 1
            meta["error"] = {"code": code}
            if not code.startswith("R"):
                meta["check"] = [{"code": code}]
        if mode == "check":
            meta["run"] = False
        if mode in ("fail", "check", "test") and not os.path.exists(os.path.join(src, name + ".out")):
            meta["oracle"] = "hand"
            open(out + ".out", "w").close()
        elif os.path.exists(os.path.join(src, name + ".out")):
            meta["oracle"] = "hand"
            shutil.copy(os.path.join(src, name + ".out"), out + ".out")
        else:
            try:
                pyconv.convert(prog)
                meta["oracle"] = "cpython"
            except pyconv.ConvertError:
                meta["oracle"] = "pending"
        if os.path.exists(os.path.join(src, name + ".in")):
            shutil.copy(os.path.join(src, name + ".in"), out + ".in")
        with open(out + ".ptl", "w", encoding="utf-8", newline="") as fh:
            fh.write(prog)
        with open(out + ".expect.json", "w", encoding="utf-8") as fh:
            fh.write(json.dumps(dict(sorted(meta.items())), ensure_ascii=False) + "\n")
        counts[meta["oracle"]] += 1
    print("import_spec: %(hand)d hand, %(cpython)d cpython, %(pending)d pending, %(kept)d kept" % counts)
    print("next: python3 tests/yukon/regen_python.py --filter spec/f1")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

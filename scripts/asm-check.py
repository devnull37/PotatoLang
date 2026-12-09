#!/usr/bin/env python3
"""asm-check: does the x86-64 baker agree with the interpreter?

For each .ptl file: run it with the interpreter (`potato run --seed 42 --no-sleep`) and as a
native program baked with `--to asm` (POTATO_SEED=42, POTATO_NO_SLEEP=1, stdin from the
matching .in file). Compare stdout, the exit code, and the runtime error message, hint and line.

Usage:
  python3 scripts/asm-check.py [options] FILE.ptl...
Options:
  --only rt_text,rt_ops   use ONLY these runtime parts (+ rt_core) from src/backends/asm;
                          the others become empty, so their functions are stubs. Use this to
                          test your own part while other parts are still being written.
  --rt DIR                read the runtime parts from DIR instead of src/backends/asm
  --keep DIR              keep the .s files and binaries in DIR
  --loose-msg             do not fail on error-message differences
  --show                  print both outputs for every file
  -q                      only print the summary line per file
The runtime .s files are read straight from src/backends/asm/ (no cargo rebuild needed);
rebuild `potato` only after changing Rust code (asm.rs).
"""
import os, re, shutil, subprocess, sys, tempfile, difflib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CRATE = os.path.join(ROOT, "potato_lang")
RT_DIR = os.path.join(CRATE, "src", "backends", "asm")
PARTS = ["rt_core.s", "rt_gc.s", "rt_float.s", "rt_ops.s", "rt_text.s", "rt_list.s", "rt_misc.s"]
POTATO = os.path.join(CRATE, "target", "release", "potato")


def run(cmd, stdin=b"", env=None, timeout=60):
    e = dict(os.environ)
    e.update(env or {})
    if isinstance(stdin, str):
        stdin = stdin.encode()
    try:
        p = subprocess.run(cmd, input=stdin, capture_output=True, env=e, timeout=timeout)
        return p.stdout.decode("utf-8", "replace"), p.stderr.decode("utf-8", "replace"), p.returncode
    except subprocess.TimeoutExpired:
        return "", "TIMEOUT after %ds" % timeout, -999


def interp_msg(stderr):
    """(message, hint) from the interpreter's rendered error (NO_COLOR)."""
    lines = stderr.splitlines()
    msg = hint = None
    for i, l in enumerate(lines):
        if "= hint: " in l:
            hint = l.split("= hint: ", 1)[1]
    # message: after the caret run, or the line after the source excerpt, or "   msg"
    for l in lines[1:]:
        m = re.match(r"^\s*\|\s(?:\s*\^+\s)(.*)$", l)
        if m:
            msg = m.group(1)
            break
    if msg is None:
        cand = [l for l in lines[1:] if "= hint:" not in l]
        bar = [l for l in cand if re.match(r"^\s*\|\s\S", l)]
        if bar:
            msg = re.sub(r"^\s*\|\s", "", bar[-1])
        elif cand:
            msg = cand[-1].strip()
    return msg, hint


def err_line(stderr):
    """The line in an error header: "Potato problem in f.ptl, line N" or "Potato problem on line N"."""
    m = re.search(r"Potato problem (?:in [^\n]*?, line|on line) (\d+)", stderr)
    return int(m.group(1)) if m else None


def asm_msg(stderr):
    lines = stderr.splitlines()
    msg = lines[1].strip() if len(lines) > 1 else None
    hint = None
    for l in lines:
        if l.startswith("   = hint: "):
            hint = l[len("   = hint: "):]
    return msg, hint


def main():
    global RT_DIR
    args = sys.argv[1:]
    only = None
    keep = None
    loose = show = quiet = False
    files = []
    i = 0
    while i < len(args):
        a = args[i]
        if a == "--only":
            i += 1
            only = [x if x.endswith(".s") else x + ".s" for x in args[i].split(",")]
        elif a == "--rt":
            i += 1
            RT_DIR = args[i]
        elif a == "--keep":
            i += 1
            keep = args[i]
        elif a == "--loose-msg":
            loose = True
        elif a == "--show":
            show = True
        elif a == "-q":
            quiet = True
        elif a in ("-h", "--help"):
            print(__doc__)
            return 0
        else:
            files.append(a)
        i += 1
    if not files:
        print(__doc__)
        return 2
    if not os.path.exists(POTATO):
        print("build potato first: cd potato_lang && cargo build --release")
        return 2
    work = keep or tempfile.mkdtemp(prefix="asm-check-")
    os.makedirs(work, exist_ok=True)
    rt = os.path.join(work, "runtime")
    os.makedirs(rt, exist_ok=True)
    for part in PARTS:
        src = os.path.join(RT_DIR, part)
        use = only is None or part in ("rt_core.s", "rt_gc.s") or part in only
        with open(os.path.join(rt, part), "w") as f:
            f.write(open(src).read() if use else "# (left out by asm-check --only)\n")
    env_run = {"POTATO_SEED": "42", "POTATO_NO_SLEEP": "1"}
    fails = 0
    for path in files:
        name = os.path.splitext(os.path.basename(path))[0]
        inp = os.path.splitext(path)[0] + ".in"
        stdin = open(inp, "rb").read() if os.path.exists(inp) else b""  # raw bytes: CR, invalid UTF-8
        i_out, i_err, i_code = run([POTATO, "run", path, "--seed", "42", "--no-sleep", "--no-color"], stdin, {"NO_COLOR": "1"})
        s_path = os.path.join(work, name + ".s")
        o_path = os.path.join(work, name + ".o")
        b_path = os.path.join(work, name)
        out, err, code = run([POTATO, "bake", path, "--to", "asm", "-o", s_path], env={"POTATO_ASM_RUNTIME_DIR": rt})
        if code != 0:
            print("BAKEFAIL  %s\n%s%s" % (path, out, err))
            fails += 1
            continue
        _, aerr, acode = run(["as", s_path, "-o", o_path])
        if acode != 0:
            errs = "\n".join(aerr.splitlines()[:15])
            print("ASMFAIL   %s\n%s" % (path, errs))
            fails += 1
            continue
        _, lerr, lcode = run(["ld", "-z", "noseparate-code", "--gc-sections", "-s", "-e", "_start", o_path, "-o", b_path])
        if lcode != 0:
            print("LINKFAIL  %s\n%s" % (path, lerr))
            fails += 1
            continue
        a_out, a_err, a_code = run([b_path], stdin, env_run)
        status = []
        if "can't cook" in a_err:
            status.append("STUB(" + a_err.splitlines()[1].strip() + ")")
        if a_out != i_out:
            status.append("STDOUT")
        if a_code != i_code:
            status.append("EXIT(%s vs interp %s)" % (a_code, i_code))
        msg_note = ""
        if i_code == 1 and a_code == 1 and "can't cook" not in a_err:
            im, ih = interp_msg(i_err)
            am, ah = asm_msg(a_err)
            if (im, ih) != (am, ah):
                msg_note = "\n    interp: %r / hint %r\n    asm:    %r / hint %r" % (im, ih, am, ah)
                if not loose:
                    status.append("MSG")
            il, al = err_line(i_err), err_line(a_err)
            if il != al:
                msg_note += "\n    interp error on line %s, asm error on line %s" % (il, al)
                if not loose:
                    status.append("LINE")
        ok = not status
        if not ok:
            fails += 1
        print("%-9s %s %s%s" % ("PASS" if ok else "FAIL", path, " ".join(status), msg_note))
        if (not ok and not quiet and "STDOUT" in status) or show:
            diff = difflib.unified_diff(i_out.splitlines(), a_out.splitlines(), "interpreter", "asm", lineterm="", n=2)
            d = list(diff)
            print("\n".join(d[:60]) + ("\n    ... (%d more diff lines)" % (len(d) - 60) if len(d) > 60 else ""))
        if show or (not ok and a_err and not quiet):
            print("    asm stderr: " + a_err.strip().replace("\n", "\n                ")[:800])
    if not keep:
        shutil.rmtree(work, ignore_errors=True)
    print("\n%d/%d passed" % (len(files) - fails, len(files)))
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())

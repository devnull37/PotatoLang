#!/usr/bin/env python3
"""Binary-safe asm-check for the misc tests.

asm-check.py reads each .in file as text, and Python's text mode turns CRLF and lone CR into LF.
So the CR tests there never see their CR bytes. This runner does the same job (bake, assemble,
link, run, compare stdout, exit code, and the error message and hint) but feeds every .in file
as raw bytes to both the interpreter and the baked program.

Usage: python3 tests/asm/misc/h_bytes_check.py [FILE.ptl ...]     (default: every .ptl here)
Runtime parts are read from src/backends/asm/ (no cargo rebuild needed for .s changes).
"""
import importlib.util, glob, os, shutil, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
RT_DIR = os.path.join(CRATE, "src", "backends", "asm")
POTATO = os.path.join(CRATE, "target", "release", "potato")
ASM_CHECK = os.path.join(CRATE, "..", "scripts", "asm-check.py")
PARTS = ["rt_core.s", "rt_float.s", "rt_ops.s", "rt_text.s", "rt_list.s", "rt_misc.s"]


def load_asm_check():
    spec = importlib.util.spec_from_file_location("asm_check", ASM_CHECK)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def run_bytes(argv, data, env):
    p = subprocess.run(argv, input=data, capture_output=True, env=env, timeout=120)
    return p.stdout, p.stderr.decode("utf-8", "replace"), p.returncode


def main(argv):
    if not os.path.exists(POTATO):
        print("build potato first: cd potato_lang && cargo build --release")
        return 2
    ac = load_asm_check()
    files = argv or sorted(glob.glob(os.path.join(HERE, "*.ptl")))
    work = tempfile.mkdtemp(prefix="h-bytes-")
    try:
        rt = os.path.join(work, "runtime")
        os.makedirs(rt)
        for part in PARTS:
            shutil.copy(os.path.join(RT_DIR, part), os.path.join(rt, part))
        bake_env = dict(os.environ, POTATO_ASM_RUNTIME_DIR=rt)
        interp_env = dict(os.environ, NO_COLOR="1")
        native_env = dict(os.environ, POTATO_SEED="42", POTATO_NO_SLEEP="1")
        fails = 0
        for path in files:
            name = os.path.splitext(os.path.basename(path))[0]
            inp = os.path.splitext(path)[0] + ".in"
            data = open(inp, "rb").read() if os.path.exists(inp) else b""
            i_out, i_err, i_code = run_bytes([POTATO, "run", path, "--seed", "42", "--no-sleep", "--no-color"],
                                             data, interp_env)
            s_path = os.path.join(work, name + ".s")
            o_path = os.path.join(work, name + ".o")
            b_path = os.path.join(work, name)
            _, berr, bcode = run_bytes([POTATO, "bake", path, "--to", "asm", "-o", s_path], b"", bake_env)
            if bcode != 0:
                print("BAKEFAIL  %s %s" % (path, berr[-300:]))
                fails += 1
                continue
            _, aerr, acode = run_bytes(["as", s_path, "-o", o_path], b"", os.environ)
            if acode:
                print("ASMFAIL   %s %s" % (path, aerr[-300:]))
                fails += 1
                continue
            _, lerr, lcode = run_bytes(["ld", "-z", "noseparate-code", "--gc-sections", "-s", "-e", "_start",
                                        o_path, "-o", b_path], b"", os.environ)
            if lcode:
                print("LINKFAIL  %s %s" % (path, lerr[-300:]))
                fails += 1
                continue
            a_out, a_err, a_code = run_bytes([b_path], data, native_env)
            status = []
            if "can't cook" in a_err:
                status.append("STUB")
            if a_out != i_out:
                status.append("STDOUT")
            if a_code != i_code:
                status.append("EXIT(%s vs interp %s)" % (a_code, i_code))
            if i_code == 1 and a_code == 1 and "can't cook" not in a_err:
                if ac.interp_msg(i_err) != ac.asm_msg(a_err):
                    status.append("MSG")
            ok = not status
            fails += 0 if ok else 1
            print("%-9s %s %s" % ("PASS" if ok else "FAIL", path, " ".join(status)))
        total = len(files)
        print("\n%d/%d passed (raw bytes for every .in)" % (total - fails, total))
        return 1 if fails else 0
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

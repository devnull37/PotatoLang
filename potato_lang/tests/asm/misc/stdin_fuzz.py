#!/usr/bin/env python3
"""Byte-exact input checks for the misc runtime (rt_misc.s): input lines, UTF-8, and int parsing.

asm-check.py cannot feed invalid UTF-8 (its .in files must decode), so this script feeds raw
bytes to both the interpreter and the baked program, and compares stdout, the exit code, and
the error message and hint. It covers:
  - utf8:   one line of random bytes into `in con s text` (valid or not, the rules must agree)
  - int:    one line into `in con n int` (signs, spaces, digits, i64 limits, junk)
  - lines:  three text lines with CR/LF endings and lines around the 64 KiB stdin buffer,
            sometimes cut short (the input then ends in the middle of a line)

Usage: python3 tests/asm/misc/stdin_fuzz.py        (run from anywhere; needs the potato binary)
The runtime is read from src/backends/asm/ (no cargo rebuild needed for .s changes).
"""
import importlib.util, os, random, shutil, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
RT_DIR = os.path.join(CRATE, "src", "backends", "asm")
POTATO = os.path.join(CRATE, "target", "release", "potato")
ASM_CHECK = os.path.join(CRATE, "..", "scripts", "asm-check.py")
PARTS = ["rt_core.s", "rt_float.s", "rt_ops.s", "rt_text.s", "rt_list.s", "rt_misc.s"]

PROGRAMS = {
    "utf8_line": 'let s = ask("Enter input: \\n")\nsay "ok"\n',
    "int_line": 'let n = int(ask("Enter input: \\n"))\nsay n\n',
    "three_lines": 'let a = ask("Enter input: \\n")\nlet b = ask("Enter input: \\n")\nlet c = ask("Enter input: \\n")\nsay "<{a}><{b}><{c}>"\n',
}


def load_message_helpers():
    spec = importlib.util.spec_from_file_location("asm_check", ASM_CHECK)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def run_bytes(argv, data, env):
    p = subprocess.run(argv, input=data, capture_output=True, env=env, timeout=120)
    return p.stdout, p.stderr.decode("utf-8", "replace"), p.returncode


def compare(ac, ptl, binary, data, interp_env, native_env):
    i_out, i_err, i_code = run_bytes([POTATO, "run", ptl, "--seed", "42", "--no-sleep", "--no-color"], data, interp_env)
    n_out, n_err, n_code = run_bytes([binary], data, native_env)
    msg_ok = True
    if i_code == 1 and n_code == 1 and "can't cook" not in n_err:
        msg_ok = ac.interp_msg(i_err) == ac.asm_msg(n_err)
    ok = i_out == n_out and i_code == n_code and msg_ok
    return ok, (i_out, i_err, i_code), (n_out, n_err, n_code)


def random_utf8_cases(rng, count):
    pieces = [b"a", b" ", b"\t", b"\xc2\xa0", b"\xe2\x80\x83", b"\xf0\x9f\xa5\x94", b"\xc3\xa9", b"\x80", b"\xbf",
              b"\xc0", b"\xc1", b"\xc2", b"\xdf", b"\xe0", b"\xa0", b"\x9f", b"\xed", b"\xee", b"\xef", b"\xf0",
              b"\x8f", b"\x90", b"\xf4", b"\xf5", b"\xff", b"\xfe", b"\x00", b"\r"]
    fixed = [b"\xe0\x80\x80", b"\xe0\xa0\x80", b"\xed\x9f\xbf", b"\xed\xa0\x80", b"\xf0\x80\x80\x80",
             b"\xf0\x90\x80\x80", b"\xf4\x8f\xbf\xbf", b"\xf4\x90\x80\x80", b"\xf5\x80\x80\x80", b"\xc0\xaf",
             b"\xe0\x80", b"\xf0\x9f\xa5", b"\xef\xbb\xbf", b"x\xc3", b"\xc3\x28", b"\xa9"]
    cases = list(fixed)
    for _ in range(count):
        cases.append(b"".join(rng.choice(pieces) for _ in range(rng.randint(0, 7))))
    for _ in range(count // 3):
        cases.append(bytes(rng.randint(0, 255) for _ in range(rng.randint(1, 6))))
    return [c.replace(b"\n", b"") + b"\n" for c in cases]


def int_cases(rng):
    edge = ["9223372036854775807", "9223372036854775808", "-9223372036854775808", "-9223372036854775809",
            "+9223372036854775807", "00000000000000000000000000012", "-0", "+0", "-", "+", "", " ", "+-1",
            "1-", "1 2", "12abc", "1e3", "1.0", "1_000", "١٢", "　 42 　", "\t-7\t",
            "+ 5", "99999999999999999999", "-9223372036854775807", "18446744073709551616", "0x10", "1,000"]
    alphabet = "0123456789+- \t　a.e"
    cases = [s.encode("utf-8") + b"\n" for s in edge]
    for _ in range(300):
        s = "".join(rng.choice(alphabet) for _ in range(rng.randint(0, 22)))
        cases.append(s.encode("utf-8") + b"\n")
    for _ in range(120):
        v = rng.choice([2**63 - 1, 2**63, -(2**63), -(2**63) - 1, 2**62, -(2**62)]) + rng.randint(-5, 5)
        cases.append((str(v) + ("  " if rng.random() < 0.2 else "")).encode() + b"\n")
    return cases


def line_cases(rng, count):
    sizes = [0, 1, 2, 65534, 65535, 65536, 65537, 65538, 131071, 131072, 131073, 1000]

    def content(n):
        out = bytearray()
        while len(out) < n:
            c = rng.random()
            if c < 0.97:
                out.append(rng.choice(b"abcdefghijklmnopqrstuvwxyz "))
            elif c < 0.985:
                out += "é".encode()
            elif c < 0.99:
                out += "\U0001F954".encode()
            else:
                out.append(13)
        return bytes(out[:n])

    cases = []
    for _ in range(count):
        lines = []
        for k in range(3):
            n = rng.choice(sizes) if rng.random() < 0.7 else rng.randint(0, 150000)
            ending = rng.choice([b"\n", b"\n", b"\r\n", b"\r\r\n", b""])
            if k < 2 and ending == b"":
                ending = b"\n"
            lines.append(content(n) + ending)
        data = b"".join(lines)
        if rng.random() < 0.1:
            data = data[: rng.randint(0, len(data))]
        cases.append(data)
    return cases


def main():
    if not os.path.exists(POTATO):
        print("build potato first: cd potato_lang && cargo build --release")
        return 2
    ac = load_message_helpers()
    work = tempfile.mkdtemp(prefix="msc-stdin-")
    try:
        rt = os.path.join(work, "runtime")
        os.makedirs(rt)
        for part in PARTS:
            shutil.copy(os.path.join(RT_DIR, part), os.path.join(rt, part))
        bake_env = dict(os.environ, POTATO_ASM_RUNTIME_DIR=rt)
        interp_env = dict(os.environ, NO_COLOR="1")
        native_env = dict(os.environ, POTATO_SEED="42", POTATO_NO_SLEEP="1")
        rng = random.Random(20261008)
        groups = {
            "utf8_line": random_utf8_cases(rng, 700),
            "int_line": int_cases(rng),
            "three_lines": line_cases(rng, 60),
        }
        total_fail = 0
        for name, src in PROGRAMS.items():
            ptl = os.path.join(work, name + ".ptl")
            with open(ptl, "w") as f:
                f.write(src)
            s_path, o_path, bin_path = (os.path.join(work, name + ext) for ext in (".s", ".o", ""))
            out, err, code = run_bytes([POTATO, "bake", ptl, "--to", "asm", "-o", s_path], b"", bake_env)
            if code != 0:
                print("BAKEFAIL", name, err[-400:])
                return 1
            _, aerr, acode = run_bytes(["as", s_path, "-o", o_path], b"", os.environ)
            _, lerr, lcode = run_bytes(["ld", "-z", "noseparate-code", "--gc-sections", "-s", "-e", "_start",
                                        o_path, "-o", bin_path], b"", os.environ)
            if acode or lcode:
                print("ASM/LINK FAIL", name, aerr[-400:], lerr[-400:])
                return 1
            fails = 0
            for i, data in enumerate(groups[name]):
                ok, a, b = compare(ac, ptl, bin_path, data, interp_env, native_env)
                if not ok:
                    fails += 1
                    if fails <= 3:
                        print("MISMATCH %s case %d input=%r" % (name, i, data[:100]))
                        print("   interp: exit %s stdout=%r msg=%r" % (a[2], a[0][:80], ac.interp_msg(a[1])))
                        print("   native: exit %s stdout=%r msg=%r" % (b[2], b[0][:80], ac.asm_msg(b[1])))
            total_fail += fails
            print("%-12s %4d cases, %d mismatches" % (name, len(groups[name]), fails))
        print("PASS" if total_fail == 0 else "FAIL: %d mismatches" % total_fail)
        return 1 if total_fail else 0
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())

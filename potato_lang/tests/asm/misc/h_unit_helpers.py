#!/usr/bin/env python3
"""Unit checks for the internal helpers of rt_misc.s, against exact Python oracles.

The helpers are internal (msc_utf8_valid, msc_parse_i64, msc_to_u64, msc_round_int, msc_f2i),
so the PotatoLang tests cannot reach them directly. This script links rt_core.s + rt_float.s +
rt_misc.s with a small table-driven `potato_main` (a harness), runs it on thousands of cases,
and compares every answer with an oracle:

  utf8:     msc_utf8_valid        vs Python's strict UTF-8 decoder (same rules as Rust from_utf8)
  parse:    msc_parse_i64         vs "[+-]?[0-9]+ and fits in an i64" (Rust i64::from_str)
  to_u64:   msc_to_u64            vs Rust `as u64` (cut toward zero, saturating)
  round:    msc_round_int         vs exact rounding (fractions.Fraction): half away from zero,
                                  floor, ceil, for |f| < 2^63
  f2i:      msc_f2i               vs trunc(f), for |f| < 2^63

Usage: python3 tests/asm/misc/h_unit_helpers.py          (needs as and ld, no potato binary)
Scratch files go to a temp directory that is removed at the end.
"""
import math, os, random, re, shutil, struct, subprocess, sys, tempfile
from fractions import Fraction

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
RT_DIR = os.path.join(CRATE, "src", "backends", "asm")

TWO63 = 2 ** 63
TWO64 = 2 ** 64


def d2bits(x):
    return struct.unpack("<Q", struct.pack("<d", x))[0]


def bits2d(b):
    return struct.unpack("<d", struct.pack("<Q", b))[0]


# ----------------------------------------------------------------------------------
#  Harness pieces (assembly text)
# ----------------------------------------------------------------------------------

HARNESS_TAIL = """
    .section .rodata.h_nl,"a",@progbits
h_nl:
    .ascii "\\n"

# h_put(rdi = signed value): print it in decimal, then a newline
    .section .text.h_put,"ax",@progbits
h_put:
    push rbx
    push r12
    sub rsp, 8                        # entry rsp%16 == 8, so two pushes and 8 keep it aligned
    mov r12, rdi
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    mov rsi, r12
    call sb_int
    mov rdi, rbx
    call sb_finish
    mov rdi, rax
    call p_out_text
    lea rdi, [rip + h_nl]
    mov esi, 1
    call p_out_bytes
    add rsp, 8
    pop r12
    pop rbx
    ret

# h_put_u(rdi = unsigned value): print it in decimal, then a newline
    .section .text.h_put_u,"ax",@progbits
h_put_u:
    push rbx
    push r12
    sub rsp, 40                       # 8 + 16 + 40 keeps rsp%16 == 0 at the calls
    mov rbx, rdi
    lea rdi, [rsp + 32]               # the digits are written backwards, ending here
    mov rsi, rbx
    call p_fmt_u64                    # rax = first digit
    mov rdi, rax
    lea rsi, [rsp + 32]
    sub rsi, rax                      # the length
    call p_out_bytes
    lea rdi, [rip + h_nl]
    mov esi, 1
    call p_out_bytes
    add rsp, 40
    pop r12
    pop rbx
    ret

# potato_main: loop over the case table at h_cases (count, then records of RECSIZE bytes)
"""


def potato_main(record_size, body):
    """The table loop. `body` runs once per record with rbx = the record (it must not
    change rbx). Outputs are printed by the body."""
    head = """
    .section .text.potato_main,"ax",@progbits
    .globl potato_main
potato_main:
    push rbx
    push r12
    push r13
    push r14
    push r15                          # five pushes: the stack is aligned at the calls
    lea rbx, [rip + h_cases]
    mov r12, QWORD PTR [rbx]          # how many records
    add rbx, 8
    xor r13d, r13d                    # the index
1:  cmp r13, r12
    jae 2f
"""
    tail = """    add rbx, RECSIZE                  # on to the next record
    inc r13
    jmp 1b
2:  pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
""".replace("RECSIZE", str(record_size))
    return head + body + "\n" + tail


def table(records, record_quads):
    """A .rodata table: .quad count, then each record as a list of quads."""
    lines = ['    .section .rodata.h_cases,"a",@progbits', "    .balign 8", "h_cases:",
             "    .quad %d" % len(records)]
    for rec in records:
        assert len(rec) == record_quads
        for q in rec:
            lines.append("    .quad %d" % q)
    return "\n".join(lines) + "\n"


def bytes_quads(data, nquads):
    """Pack bytes (up to 8 * nquads) into little-endian quads, zero padded."""
    assert len(data) <= 8 * nquads
    padded = data + b"\x00" * (8 * nquads - len(data))
    return [int.from_bytes(padded[i:i + 8], "little") for i in range(0, len(padded), 8)]


# ----------------------------------------------------------------------------------
#  The five harnesses: each returns (asm text, expected output lines)
# ----------------------------------------------------------------------------------

def check_utf8(rng):
    alphabet = [0x00, 0x41, 0x7F, 0x80, 0x8F, 0x90, 0x9F, 0xA0, 0xAF, 0xBF, 0xC0, 0xC1, 0xC2, 0xDF,
                0xE0, 0xE1, 0xEC, 0xED, 0xEE, 0xEF, 0xF0, 0xF1, 0xF3, 0xF4, 0xF5, 0xFF]
    small = [0x41, 0x7F, 0x80, 0xBF, 0xC2, 0xE0, 0xED, 0xEF, 0xF0, 0xF4, 0xF5, 0xC0]
    seqs = []
    import itertools
    for n in (1, 2, 3):
        for combo in itertools.product(alphabet, repeat=n):
            seqs.append(bytes(combo))
    for combo in itertools.product(small, repeat=4):
        seqs.append(bytes(combo))
    for _ in range(20000):
        seqs.append(bytes(rng.randint(0, 255) for _ in range(rng.randint(1, 8))))
    records, expect = [], []
    for s in seqs:
        records.append([len(s)] + bytes_quads(s, 1))
        try:
            s.decode("utf-8")
            expect.append("1")
        except UnicodeDecodeError:
            expect.append("0")
    body = """    mov rsi, QWORD PTR [rbx]          # the length
    lea rdi, [rbx + 8]                # the bytes
    call msc_utf8_valid
    mov edi, eax
    call h_put"""
    asm = table(records, 2) + potato_main(16, body)
    return asm, expect


def oracle_parse(s):
    if re.fullmatch(r"[+-]?[0-9]+", s):
        v = int(s)
        if -TWO63 <= v <= TWO63 - 1:
            return (1, v)
    return (0, 0)


def check_parse(rng):
    strings = []
    import itertools
    for n in range(0, 6):
        for combo in itertools.product("+-09x", repeat=n):
            strings.append("".join(combo))
    edge = ["9223372036854775807", "9223372036854775808", "-9223372036854775808",
            "-9223372036854775809", "+9223372036854775807", "+9223372036854775808",
            "-9223372036854775807", "00000000000000000000000000012", "-00000000000000000000001",
            "+0", "-0", "-", "+", "", "18446744073709551616", "18446744073709551615",
            "1844674407370955161", "18446744073709551610", "9223372036854775800",
            "922337203685477580", "9223372036854775799", "-9223372036854775800",
            "-922337203685477580", "1" * 19, "9" * 19, "9" * 20, "-" + "9" * 19, "-" + "9" * 18,
            "0" * 30 + "9223372036854775807", "+" + "0" * 30 + "9223372036854775808"]
    strings += edge
    for _ in range(3000):
        v = rng.choice([TWO63 - 1, TWO63, -TWO63, -TWO63 - 1, 2 ** 62, -(2 ** 62)]) + rng.randint(-50, 50)
        strings.append(("+" if rng.random() < 0.2 else "") + str(v))
    for _ in range(1000):
        strings.append("".join(rng.choice("0123456789+-") for _ in range(rng.randint(0, 24))))
    records, expect = [], []
    for s in strings:
        raw = s.encode("ascii")
        assert len(raw) <= 64
        records.append([len(raw)] + bytes_quads(raw, 8))
        ok, val = oracle_parse(s)
        expect.append(str(ok))
        expect.append(str(val))
    body = """    mov rsi, QWORD PTR [rbx]          # the length
    lea rdi, [rbx + 8]                # the text bytes
    call msc_parse_i64                # rax = the value, edx = 1 when it fits
    mov r14, rax
    mov r15, rdx
    mov rdi, r15
    call h_put                        # the flag first
    mov rdi, r14
    call h_put                        # then the value"""
    asm = table(records, 9) + potato_main(72, body)
    return asm, expect


def oracle_u64(bits):
    x = bits2d(bits)
    if x >= float(TWO64) or x == float("inf"):
        return TWO64 - 1
    return int(Fraction(x))


def check_to_u64(rng):
    vals = [0.0, 1.0, 0.5, 2.5, 1e18, float(TWO63), float(TWO63) - 1024.0, float(TWO63) + 2048.0,
            float(TWO64), float(TWO64) - 4096.0, 1e19, 1.8446744073709550e19, 1e30, 1e300,
            5e-324, 2.2250738585072014e-308, float("inf"), 9.2233720368547758e18, 4503599627370496.5]
    bits = [d2bits(v) for v in vals]
    for _ in range(4000):
        e = rng.randint(0, 1086)                      # biased exponents up to 2^64 and beyond
        m = rng.getrandbits(52)
        bits.append((e << 52) | m)                    # sign bit 0: always 0 or more
    records, expect = [], []
    for b in bits:
        if (b >> 63) & 1:
            continue
        records.append([b])
        expect.append(str(oracle_u64(b)))
    body = """    mov rax, QWORD PTR [rbx]
    movq xmm0, rax
    call msc_to_u64
    mov rdi, rax
    call h_put_u"""
    asm = table(records, 1) + potato_main(8, body)
    return asm, expect


def random_bits_below_2_63(rng):
    """Random finite doubles with |x| < 2^63 (any sign), including subnormals and tiny numbers."""
    while True:
        e = rng.randint(0, 1085)
        sign = rng.getrandbits(1)
        b = (sign << 63) | (e << 52) | rng.getrandbits(52)
        x = bits2d(b)
        if abs(x) < float(TWO63):
            return b


def oracle_round(x, mode):
    q = Fraction(x)
    if mode == 0:
        if q >= 0:
            return int(math.floor(q + Fraction(1, 2)))
        return -int(math.floor(-q + Fraction(1, 2)))
    if mode == 1:
        return int(math.floor(q))
    return int(math.ceil(q))


def check_round(rng):
    bits = []
    specials = [0.0, -0.0, 0.5, -0.5, 1.5, -1.5, 2.5, -2.5, 0.49999999999999994, -0.49999999999999994,
                0.5000000000000001, -0.5000000000000001, 4503599627370495.5, -4503599627370495.5,
                4503599627370496.0, -4503599627370496.0, 4503599627370497.0, 2251799813685247.5,
                -2251799813685247.5, 1e-300, -1e-300, 5e-324, -5e-324, 1.0, -1.0, 0.9999999999999999,
                -0.9999999999999999, 2.0 ** 62, -(2.0 ** 62), 2.0 ** 62 + 1024.0, 9.2233720368547748e18,
                -9.2233720368547758e18, 4.6e18, -4.6e18]
    bits += [d2bits(v) for v in specials]
    for _ in range(12000):
        bits.append(random_bits_below_2_63(rng))
    for _ in range(6000):                             # exact halves of all sizes below 2^52
        k = rng.randint(-(2 ** 51), 2 ** 51)
        h = rng.choice([0.5, -0.5, 0.25, 0.75, 1.5, 0.0])
        x = float(k) + h
        if abs(x) < float(TWO63) and x == x:
            bits.append(d2bits(x))
    for _ in range(3000):                             # numbers with an ulp-sized fraction
        x = rng.uniform(-1e6, 1e6) * (1.0 + rng.random() * 1e-9)
        bits.append(d2bits(x))
    records, expect = [], []
    for b in bits:
        x = bits2d(b)
        for mode in (0, 1, 2):
            records.append([b, mode])
            expect.append(str(oracle_round(x, mode)))
    body = """    mov rdi, QWORD PTR [rbx]          # the float's bits
    mov rsi, QWORD PTR [rbx + 8]      # the mode: 0 round, 1 floor, 2 ceil
    call msc_round_int                # (rax = TAG_INT, rdx = the whole number)
    mov rdi, rdx
    call h_put"""
    asm = table(records, 2) + potato_main(16, body)
    return asm, expect


def check_f2i(rng):
    bits = []
    for _ in range(8000):
        bits.append(random_bits_below_2_63(rng))
    for v in [0.0, -0.0, 0.5, -0.5, 1.9999999999999998, -1.9999999999999998, 9.2233720368547748e18,
              -9.2233720368547758e18, 4503599627370495.5, 1e18]:
        bits.append(d2bits(v))
    records, expect = [], []
    for b in bits:
        x = bits2d(b)
        records.append([b])
        expect.append(str(int(Fraction(x))))
    body = """    mov rdi, QWORD PTR [rbx]
    call msc_f2i
    mov rdi, rdx
    call h_put"""
    asm = table(records, 1) + potato_main(8, body)
    return asm, expect


# ----------------------------------------------------------------------------------
#  Driver
# ----------------------------------------------------------------------------------

def read_part(name):
    with open(os.path.join(RT_DIR, name)) as f:
        return f.read()


def run_check(label, asm_text, expect, work):
    src = "\n".join([read_part("rt_core.s"), read_part("rt_float.s"), read_part("rt_misc.s"),
                     HARNESS_TAIL, asm_text])
    s_path = os.path.join(work, label + ".s")
    o_path = os.path.join(work, label + ".o")
    b_path = os.path.join(work, label)
    with open(s_path, "w") as f:
        f.write(src)
    a = subprocess.run(["as", s_path, "-o", o_path], capture_output=True, text=True)
    if a.returncode:
        print("ASM FAIL", label, a.stderr[:800])
        return False
    l = subprocess.run(["ld", "-z", "noseparate-code", "--gc-sections", "-s", "-e", "_start", o_path,
                        "-o", b_path], capture_output=True, text=True)
    if l.returncode:
        print("LINK FAIL", label, l.stderr[:800])
        return False
    r = subprocess.run([b_path], capture_output=True, timeout=600)
    got = r.stdout.decode("ascii", "replace").split("\n")
    if got and got[-1] == "":
        got.pop()
    bad = []
    if r.returncode != 0 or len(got) != len(expect):
        print("%s: exit %d, %d lines out, %d expected; stderr=%r" %
              (label, r.returncode, len(got), len(expect), r.stderr[:300]))
        return False
    for i, (g, e) in enumerate(zip(got, expect)):
        if g != e:
            bad.append((i, g, e))
    if bad:
        print("%s: %d of %d cases differ. First few (line, got, expected):" % (label, len(bad), len(expect)))
        for item in bad[:5]:
            print("   ", item)
        return False
    print("PASS %-10s %6d cases" % (label, len(expect)))
    return True


def main():
    rng = random.Random(20261008)
    work = tempfile.mkdtemp(prefix="h-unit-")
    try:
        ok = True
        for label, fn in [("utf8", check_utf8), ("parse_i64", check_parse), ("to_u64", check_to_u64),
                          ("round", check_round), ("f2i", check_f2i)]:
            asm_text, expect = fn(rng)
            ok = run_check(label, asm_text, expect, work) and ok
        print("PASS" if ok else "FAIL")
        return 0 if ok else 1
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())

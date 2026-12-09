#!/usr/bin/env python3
"""Unit test for msc_to_u64 (rt_misc.s): the saturating double -> u64 used by `sleep`.

Only `sleep` uses it, and a real sleep can never be that long, so this test calls the routine
directly. It links rt_core.s + rt_misc.s with a tiny harness (potato_main) and a few stubs for
the symbols the core and misc parts refer to but this test does not need (sb_float,
p_parse_number, p_text_upper, p_text_lower, p_text_chars). Exit code 0 means every case matched.

Usage: python3 tests/asm/misc/u64_unit.py
"""
import os, shutil, struct, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
RT_DIR = os.path.join(CRATE, "src", "backends", "asm")

# (the double, the u64 it must become: cut toward zero, u64::MAX when too big)
CASES = [
    (0.0, 0), (1.9, 1), (1e18, 10**18),
    (9223372036854774784.0, 9223372036854774784),   # largest double below 2^63
    (9223372036854775808.0, 2**63),                  # 2^63 itself
    (9223372036854777856.0, 2**63 + 2048),
    (18446744073709549568.0, 2**64 - 2048),          # largest double below 2^64
    (18446744073709551616.0, 2**64 - 1),             # 2^64: too big, saturates
    (float("inf"), 2**64 - 1),
    (1e300, 2**64 - 1),
    (4.0e18, 4 * 10**18),
]

STUBS = """
    .section .text.sb_float,"ax",@progbits
sb_float:
    ud2
    .section .text.p_parse_number,"ax",@progbits
p_parse_number:
    ud2
    .section .text.p_text_upper,"ax",@progbits
p_text_upper:
    ud2
    .section .text.p_text_lower,"ax",@progbits
p_text_lower:
    ud2
    .section .text.p_text_chars,"ax",@progbits
p_text_chars:
    ud2
"""

HARNESS = r"""
    .section .rodata.msc_unit_txt,"a",@progbits
msc_unit_bad_txt:
    .ascii "bad case\n"
msc_unit_bad_end:
msc_unit_ok_txt:
    .ascii "all msc_to_u64 cases ok\n"
msc_unit_ok_end:
    .section .text.potato_main,"ax",@progbits
    .globl potato_main
potato_main:
    push rbx
    push r12
    push r13                          # three pushes: aligned
    lea rbx, [rip + msc_unit_cases]
    mov r12, QWORD PTR [rip + msc_unit_count]
    xor r13d, r13d
.Lunit_loop:
    cmp r13, r12
    jae .Lunit_all_ok
    movq xmm0, QWORD PTR [rbx]
    call msc_to_u64
    cmp rax, QWORD PTR [rbx + 8]
    jne .Lunit_bad
    add rbx, 16
    inc r13
    jmp .Lunit_loop
.Lunit_bad:
    lea rdi, [rip + msc_unit_bad_txt]
    mov esi, msc_unit_bad_end - msc_unit_bad_txt
    call p_out_bytes
    call p_out_flush
    lea rdi, [r13 + 10]               # exit code = the index of the bad case, plus 10
    call p_exit_now
.Lunit_all_ok:
    lea rdi, [rip + msc_unit_ok_txt]
    mov esi, msc_unit_ok_end - msc_unit_ok_txt
    call p_out_bytes
    xor edi, edi
    call p_exit_now
"""


def build_source():
    import struct as st
    lines = ['    .section .rodata.msc_unit_cases,"a",@progbits', "    .balign 8", "msc_unit_cases:"]
    for x, want in CASES:
        bits = st.unpack("<Q", st.pack("<d", x))[0]
        lines.append("    .quad %d, %d" % (bits, want))
    lines.append('    .section .rodata.msc_unit_count,"a",@progbits\n    .balign 8\nmsc_unit_count:\n    .quad %d' % len(CASES))
    core = open(os.path.join(RT_DIR, "rt_core.s")).read()
    misc = open(os.path.join(RT_DIR, "rt_misc.s")).read()
    return "    .intel_syntax noprefix\n" + core + "\n" + misc + STUBS + HARNESS + "\n".join(lines) + "\n"


def main():
    work = tempfile.mkdtemp(prefix="msc-u64-")
    try:
        src = os.path.join(work, "unit.s")
        obj = os.path.join(work, "unit.o")
        binp = os.path.join(work, "unit")
        with open(src, "w") as f:
            f.write(build_source())
        for argv in (["as", src, "-o", obj], ["ld", "-z", "noseparate-code", "--gc-sections", "-e", "_start", obj, "-o", binp]):
            p = subprocess.run(argv, capture_output=True, text=True)
            if p.returncode != 0:
                print("BUILD FAILED:", " ".join(argv), "\n", p.stderr[-800:])
                return 1
        p = subprocess.run([binp], capture_output=True, text=True, timeout=60)
        print(p.stdout.strip())
        if p.returncode != 0:
            print("FAIL: case index %d" % (p.returncode - 10))
            return 1
        return 0
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())

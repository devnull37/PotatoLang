#!/usr/bin/env python3
"""EINTR checks for rt_misc.s: the retry paths that no PotatoLang program can reach.

A signal that has a handler (and no SA_RESTART) makes a blocked syscall return -EINTR.
This harness installs a do-nothing SIGALRM handler, then:
  1. p_sleep(2500 ms) with alarm(1): nanosleep is cut short at about 1 s, and p_sleep must
     sleep for the rest. The elapsed time must still be about 2500 ms.
  2. msc_read_line on a pipe: a forked child writes "hi" after 2 s, the parent's alarm(1)
     makes read(2) fail with EINTR, and msc_refill must read again. The line must be "hi".

It links rt_core.s + rt_float.s + rt_misc.s with its own potato_main (no PotatoLang program),
so it needs as, ld and a few seconds.  Usage: python3 tests/asm/misc/h_eintr_check.py
"""
import importlib.util, os, shutil, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
CRATE = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
RT_DIR = os.path.join(CRATE, "src", "backends", "asm")


def load_units():
    spec = importlib.util.spec_from_file_location("h_unit_helpers", os.path.join(HERE, "h_unit_helpers.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


PROGRAM = r"""
    .section .data.h_act,"aw",@progbits
    .balign 8
h_act:                                # struct sigaction: handler, flags, restorer, mask
    .quad h_noop
    .quad 0x04000000                  # SA_RESTORER only: no SA_RESTART, so a signal gives EINTR
    .quad h_restore
    .quad 0

    .section .rodata.h_eintr_data,"a",@progbits
    .balign 8
h_ts2:                                # timespec: 2 seconds
    .quad 2, 0
h_hi:
    .ascii "hi\n"

    .section .bss.h_fds,"aw",@nobits
    .balign 8
h_fds:
    .zero 8

    .section .text.h_noop,"ax",@progbits
h_noop:                               # the signal handler does nothing
    ret

    .section .text.h_restore,"ax",@progbits
h_restore:                            # the kernel returns here after the handler
    mov eax, 15                       # rt_sigreturn
    syscall
    hlt

    .section .text.h_put_text,"ax",@progbits
h_put_text:                           # h_put_text(rdi = text): print it and a newline
    push rbx                          # one push: the stack is aligned at the calls
    call p_out_text
    lea rdi, [rip + h_nl]
    mov esi, 1
    call p_out_bytes
    pop rbx
    ret

    .section .text.potato_main,"ax",@progbits
    .globl potato_main
potato_main:
    push rbx
    push r12
    push r13
    push r14
    push r15                          # five pushes: aligned
    mov eax, 13                       # rt_sigaction(SIGALRM, &h_act, NULL, 8)
    mov edi, 14
    lea rsi, [rip + h_act]
    xor edx, edx
    mov r10d, 8
    syscall
    # 1. p_sleep is cut short by the signal, and must sleep for the rest
    mov eax, 37                       # alarm(1)
    mov edi, 1
    syscall
    call p_now_ms
    mov r12, rax
    mov edi, 1                        # an int amount
    mov esi, 2500
    mov edx, 1                        # milliseconds
    call p_sleep
    call p_now_ms
    sub rax, r12
    mov rdi, rax
    call h_put                        # elapsed milliseconds (about 2500)
    # 2. msc_read_line waits on a pipe; the signal makes read(2) fail with EINTR
    lea rdi, [rip + h_fds]
    mov eax, 22                       # pipe(fds)
    syscall
    mov eax, 33                       # dup2(fds[0], 0): the pipe becomes stdin
    mov edi, DWORD PTR [rip + h_fds]
    xor esi, esi
    syscall
    mov eax, 57                       # fork
    syscall
    test rax, rax
    jz .Lh_child
    mov eax, 37                       # alarm(1), in the parent only
    mov edi, 1
    syscall
    call p_now_ms
    mov r12, rax
    call msc_read_line                # read(0) is interrupted, then retried
    mov r13, rax
    call p_now_ms
    sub rax, r12
    mov rdi, rax
    call h_put                        # elapsed milliseconds (about 2000)
    mov rdi, r13
    call h_put_text                   # the line: "hi"
    jmp .Lh_done
.Lh_child:
    mov eax, 35                       # nanosleep(2 s), then write "hi\n" into the pipe
    lea rdi, [rip + h_ts2]
    xor esi, esi
    syscall
    mov eax, 1                        # write(fds[1], "hi\n", 3)
    mov edi, DWORD PTR [rip + h_fds + 4]
    lea rsi, [rip + h_hi]
    mov edx, 3
    syscall
    mov eax, 231                      # exit_group(0)
    xor edi, edi
    syscall
.Lh_done:
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
"""


def main():
    units = load_units()
    work = tempfile.mkdtemp(prefix="h-eintr-")
    try:
        src = "\n".join([units.read_part("rt_core.s"), units.read_part("rt_float.s"),
                         units.read_part("rt_misc.s"), units.HARNESS_TAIL, PROGRAM])
        s_path = os.path.join(work, "eintr.s")
        o_path = os.path.join(work, "eintr.o")
        b_path = os.path.join(work, "eintr")
        with open(s_path, "w") as f:
            f.write(src)
        a = subprocess.run(["as", s_path, "-o", o_path], capture_output=True, text=True)
        if a.returncode:
            print("ASM FAIL", a.stderr[:800])
            return 1
        l = subprocess.run(["ld", "-z", "noseparate-code", "--gc-sections", "-s", "-e", "_start", o_path,
                            "-o", b_path], capture_output=True, text=True)
        if l.returncode:
            print("LINK FAIL", l.stderr[:800])
            return 1
        env = {k: v for k, v in os.environ.items() if k != "POTATO_NO_SLEEP"}   # real sleeps here
        r = subprocess.run([b_path], capture_output=True, timeout=120, env=env)
        lines = r.stdout.decode("utf-8", "replace").splitlines()
        ok = True
        if r.returncode != 0 or len(lines) != 3:
            print("FAIL: exit %d, output %r, stderr %r" % (r.returncode, r.stdout[:200], r.stderr[:200]))
            return 1
        sleep_ms, read_ms, line = int(lines[0]), int(lines[1]), lines[2]
        checks = [
            ("p_sleep after EINTR still sleeps the rest (2500 ms)", 2450 <= sleep_ms <= 2800, sleep_ms),
            ("msc_read_line retries after EINTR and gets the line (about 2000 ms)", 1900 <= read_ms <= 2800, read_ms),
            ("the line read after the retry is 'hi'", line == "hi", line),
        ]
        for label, good, value in checks:
            print("%s  %-68s value=%r" % ("PASS" if good else "FAIL", label, value))
            ok = ok and good
        print("PASS" if ok else "FAIL")
        return 0 if ok else 1
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())

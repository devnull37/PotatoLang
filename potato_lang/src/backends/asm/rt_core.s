# =====================================================================================
#  PotatoLang x86-64 runtime, part 1 of 6: THE CORE                              🥔
#
#  Hand-rolled assembly for Linux x86-64. No libc, no runtime library: just the kernel
#  (syscall), a bump allocator, and a lot of potatoes. The interpreter in src/interp.rs is
#  the source of truth; this runtime does exactly what it does.
#
#  Values are 16 bytes: (tag, payload). Tags: 0 nothing, 1 int, 2 float, 3 text, 4 truth,
#  5 list. Text objects are [len][utf-8 bytes]. List objects are [len][cap][items*].
#  Calling convention: System V AMD64. See src/backends/asm/ABI.md for the full contract.
# =====================================================================================

    .intel_syntax noprefix

    .equ TAG_NOTHING, 0
    .equ TAG_INT, 1
    .equ TAG_FLOAT, 2
    .equ TAG_TEXT, 3
    .equ TAG_TRUTH, 4
    .equ TAG_LIST, 5
    .equ TAG_UNSET, 6                    # a variable that has no value yet (never a real value)

    .equ TEXT_LEN, 0
    .equ TEXT_BYTES, 8
    .equ LIST_LEN, 0
    .equ LIST_CAP, 8
    .equ LIST_ITEMS, 16

    .equ SYS_READ, 0
    .equ SYS_WRITE, 1
    .equ SYS_MMAP, 9
    .equ SYS_IOCTL, 16
    .equ SYS_NANOSLEEP, 35
    .equ SYS_CLOCK_GETTIME, 228
    .equ SYS_EXIT_GROUP, 231

    .equ MAX_DEPTH, 3000
    .equ OUTBUF_SIZE, 65536
    .equ HEAP_CHUNK, 67108864            # the allocator grabs 64 MiB of field at a time

# TEXTLIT name, "string": a constant text object ([len][bytes]) in its own rodata section.
.macro TEXTLIT name, s
    .pushsection .rodata.\name,"a",@progbits
    .balign 8
\name:
    .quad 7772f - 7771f
7771:
    .ascii "\s"
7772:
    .popsection
.endm

# ----------------------------------------------------------------------------------
#  Texts the core needs
# ----------------------------------------------------------------------------------
    TEXTLIT p_txt_empty, ""
    TEXTLIT p_txt_true, "true"
    TEXTLIT p_txt_false, "false"
    TEXTLIT p_txt_nothing, "nothing"
    TEXTLIT p_txt_clear, "\033[2J\033[H"
    TEXTLIT p_txt_k_text, "text"
    TEXTLIT p_txt_k_list, "a list"
    TEXTLIT p_txt_k_int, "a whole number"
    TEXTLIT p_txt_k_number, "a number"
    TEXTLIT p_txt_count, "for"
    TEXTLIT p_txt_fail_head, "\360\237\245\224 Potato problem on line "
    TEXTLIT p_txt_fail_running, " (while running)\n   "
    TEXTLIT p_txt_fail_hint, "   = hint: "
    TEXTLIT p_txt_oom, "The potato field ran out of memory."
    TEXTLIT p_txt_too_big, "That number got too big for a potato."
    TEXTLIT p_txt_too_big_hint, "Whole numbers can go up to 9223372036854775807. Use a float (like 1.0) for bigger, rougher numbers."
    TEXTLIT p_txt_deep_tail, "' went 3000 calls deep and I ran out of room."
    TEXTLIT p_txt_deep_hint, "A function that calls itself needs an 'if' that makes it stop."
    TEXTLIT p_txt_undef_head, "There is no variable called '"
    TEXTLIT p_txt_undef_hint_head, "Make it first with:  var "
    TEXTLIT p_txt_undef_hint_tail, " = ..."
    TEXTLIT p_txt_quote_dot, "'."
    TEXTLIT p_txt_wants_mid, "' wants "
    TEXTLIT p_txt_but_got, ", but got "
    TEXTLIT p_txt_truth_head, "This needs to be true or false, but it was "
    TEXTLIT p_txt_truth_hint, "Compare it to something, like:  x > 0  or  name == \"Spud\""
    TEXTLIT p_txt_repeat_head, "'repeat' needs a whole number of times, not "
    TEXTLIT p_txt_count_zero, "Counting by 0 would never get anywhere."
    TEXTLIT p_txt_foreach_head, "'for' needs a list or text, not "
    TEXTLIT p_txt_the_number, "the number "
    TEXTLIT p_txt_the_text, "the text \""
    TEXTLIT p_txt_a_list_of, "a list of "
    TEXTLIT p_txt_item, " item"
    TEXTLIT p_txt_comma_sp, ", "
    TEXTLIT p_txt_env_seed, "POTATO_SEED="
    TEXTLIT p_txt_env_nosleep, "POTATO_NO_SLEEP="
    TEXTLIT p_txt_env_gcstress, "POTATO_GC_STRESS="
    TEXTLIT p_txt_env_gcstats, "POTATO_GC_STATS="

# ----------------------------------------------------------------------------------
#  Mutable state
# ----------------------------------------------------------------------------------
    .section .bss.p_state,"aw",@nobits
    .balign 16
    .globl p_line, p_depth, p_no_sleep, p_out_tty
p_line:      .zero 8          # the source line being run (for error messages)
p_depth:     .zero 8          # how many potato functions are running right now
p_heap_ptr:  .zero 8          # bump allocator: next free byte
p_heap_end:  .zero 8          # bump allocator: end of the current chunk
p_out_len:   .zero 8          # bytes waiting in p_out_buf
p_rng_state: .zero 8          # xorshift32 state (low 32 bits)
p_no_sleep:  .zero 1          # 1 when POTATO_NO_SLEEP=1
p_out_tty:   .zero 1          # 1 when stdout is a terminal (then we flush after each print)
    .balign 8
    .globl p_stack_top, p_gc_stress, p_gc_stats
p_stack_top: .zero 8          # rsp at _start: the top of the stack the collector scans
p_gc_stress: .zero 8          # POTATO_GC_STRESS=n: collect every n allocations (0 = off)
p_gc_stats:  .zero 8          # POTATO_GC_STATS=1: report the collector's work at exit
    .balign 16
p_termios:   .zero 64         # scratch for the "is it a terminal?" ioctl
    .section .data.p_sigign,"aw",@progbits
    .balign 8
p_sigign:    .quad 1, 0, 0, 0 # struct sigaction: handler = SIG_IGN, no flags, no mask
p_timespec:  .zero 16         # scratch for clock_gettime / nanosleep
    .section .bss.p_out_buf,"aw",@nobits
    .balign 64
p_out_buf:   .zero OUTBUF_SIZE

# ==================================================================================
#  Start here
# ==================================================================================

# _start: the kernel jumps here with rsp -> [argc][argv...][0][envp...][0].
#
# The potato program runs on a stack of its own: 512 MB, the same room the interpreter's
# thread has (main.rs, with_big_stack). The kernel's stack is 8 MB, and the recursive parts of
# the runtime (equality and printing of deeply nested lists take one frame per level) would
# overflow it at about 150,000 levels, where the interpreter goes on to millions. The new
# stack is reserved with MAP_NORESERVE, so it costs nothing until the program really uses it.
# If the mapping fails, the program keeps the kernel's stack. The collector scans from its
# own rsp up to p_stack_top, so p_stack_top moves to the top of the new stack.
    .section .text._start,"ax",@progbits
    .globl _start
_start:
    xor ebp, ebp
    mov rdi, rsp                          # p_init reads argc, argv and envp from here
    mov rbx, rsp                          # rbx = the kernel's stack pointer (for the fallback)
    mov QWORD PTR [rip + p_stack_top], rsp   # the collector scans up to here (until the switch)
    and rsp, -16
    call p_init
    # mmap(NULL, 512 MB, PROT_READ|PROT_WRITE, MAP_PRIVATE|MAP_ANONYMOUS|MAP_NORESERVE, -1, 0)
    mov eax, 9                            # SYS_mmap
    xor edi, edi
    mov rsi, 536870912                    # 512 MB
    mov edx, 3                            # PROT_READ | PROT_WRITE
    mov r10d, 0x4022                      # MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE
    mov r8, -1
    xor r9d, r9d
    syscall                               # rax = the new block, or -1 to -4095 (an error)
    cmp rax, -4096
    ja .Lstart_keep_kernel_stack          # an error: stay on the kernel's stack
    lea rsp, [rax + 536870912]            # the top of the new stack (page aligned, so 16-aligned)
    mov QWORD PTR [rip + p_stack_top], rsp
    jmp .Lstart_run
.Lstart_keep_kernel_stack:
    mov QWORD PTR [rip + p_stack_top], rbx   # rsp is still the aligned kernel stack
.Lstart_run:
    call potato_main
    call p_exit_ok

# p_init(rdi = the initial stack pointer). Reads POTATO_SEED / POTATO_NO_SLEEP, seeds the
# random numbers, and asks the kernel whether stdout is a terminal.
    .section .text.p_init,"ax",@progbits
p_init:
    push rbx
    push r12
    push r13
    push r14
    push r15                      # 5 pushes: rsp is 16-aligned again
    mov rax, QWORD PTR [rdi]      # argc
    lea rbx, [rdi + rax*8 + 16]   # envp = &argv[argc + 1]
    xor r12d, r12d                # r12 = seed
    xor r13d, r13d                # r13 = 1 when the seed is valid
.Lp_init_env:
    mov r14, QWORD PTR [rbx]      # r14 = "NAME=value\0"
    test r14, r14
    jz .Lp_init_env_done
    add rbx, 8
    # POTATO_SEED=<digits>
    mov rdi, r14
    lea rsi, [rip + p_txt_env_seed]
    call p_env_match              # rax = pointer to the value, or 0
    test rax, rax
    jz .Lp_init_not_seed
    mov rdi, rax
    call p_parse_u64_z            # rax = value, edx = 1 if valid
    test edx, edx
    jz .Lp_init_env
    mov r12, rax
    mov r13d, 1
    jmp .Lp_init_env
.Lp_init_not_seed:
    # POTATO_GC_STRESS=<n> (collector torture test) and POTATO_GC_STATS=1
    mov rdi, r14
    lea rsi, [rip + p_txt_env_gcstress]
    call p_env_match
    test rax, rax
    jz 1f
    mov rdi, rax
    call p_parse_u64_z
    test edx, edx
    jz .Lp_init_env
    mov QWORD PTR [rip + p_gc_stress], rax
    jmp .Lp_init_env
1:  mov rdi, r14
    lea rsi, [rip + p_txt_env_gcstats]
    call p_env_match
    test rax, rax
    jz 2f
    cmp BYTE PTR [rax], '1'
    jne .Lp_init_env
    mov QWORD PTR [rip + p_gc_stats], 1
    jmp .Lp_init_env
2:
    # POTATO_NO_SLEEP=1 (exactly)
    mov rdi, r14
    lea rsi, [rip + p_txt_env_nosleep]
    call p_env_match
    test rax, rax
    jz .Lp_init_env
    cmp BYTE PTR [rax], '1'
    jne .Lp_init_env
    cmp BYTE PTR [rax + 1], 0
    jne .Lp_init_env
    mov BYTE PTR [rip + p_no_sleep], 1
    jmp .Lp_init_env
.Lp_init_env_done:
    test r13d, r13d
    jnz .Lp_init_seeded
    call p_now_ms                 # no seed given: the clock ^ 0x5DEECE66D
    movabs r12, 0x5DEECE66D
    xor r12, rax
.Lp_init_seeded:
    mov rax, r12                  # state = low32 ^ high32, never 0
    shr rax, 32
    xor eax, r12d
    jnz 1f
    mov eax, 0x9E3779B9
1:  mov QWORD PTR [rip + p_rng_state], rax
    # Ignore SIGPIPE, like `potato run` does: `prog | head -1` must not kill us. Writes to a
    # closed pipe then just fail quietly. rt_sigaction(SIGPIPE, {SIG_IGN}, 0, 8)
    mov eax, 13
    mov edi, 13
    lea rsi, [rip + p_sigign]
    xor edx, edx
    mov r10d, 8
    syscall
    # Is stdout a terminal? ioctl(1, TCGETS, &termios) == 0 means yes.
    mov eax, SYS_IOCTL
    mov edi, 1
    mov esi, 0x5401
    lea rdx, [rip + p_termios]
    syscall
    test rax, rax
    jnz 1f
    mov BYTE PTR [rip + p_out_tty], 1
1:  call p_gc_init                # reserve the potato field (the heap)
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# p_env_match(rdi = "NAME=value" C string, rsi = text object "NAME=") -> rax = value or 0
    .section .text.p_env_match,"ax",@progbits
p_env_match:
    mov rcx, QWORD PTR [rsi]
    lea rsi, [rsi + 8]
    xor edx, edx
1:  cmp rdx, rcx
    je 2f
    movzx eax, BYTE PTR [rdi + rdx]
    cmp al, BYTE PTR [rsi + rdx]
    jne 3f
    inc rdx
    jmp 1b
2:  lea rax, [rdi + rdx]
    ret
3:  xor eax, eax
    ret

# p_parse_u64_z(rdi = C string) -> rax = value, edx = 1 if it is [+]digits and fits a u64
    .section .text.p_parse_u64_z,"ax",@progbits
p_parse_u64_z:
    xor eax, eax
    xor ecx, ecx                  # digits seen
    cmp BYTE PTR [rdi], '+'
    jne 1f
    inc rdi
1:  movzx r8d, BYTE PTR [rdi]
    test r8d, r8d
    jz 3f
    sub r8d, '0'
    cmp r8d, 9
    ja 4f
    mov r9d, 10
    mul r9                        # rdx:rax = rax * 10
    jc 4f
    add rax, r8
    jc 4f
    inc ecx
    inc rdi
    jmp 1b
3:  test ecx, ecx
    jz 4f
    mov edx, 1
    ret
4:  xor eax, eax
    xor edx, edx
    ret

# ==================================================================================
#  Memory: p_alloc / p_alloc_atomic live in rt_gc.s (the garbage collector).
# ==================================================================================

# p_text_new(rdi = byte length) -> rax = text object with that length (bytes zeroed)
    .section .text.p_text_new,"ax",@progbits
    .globl p_text_new
p_text_new:
    push rbx
    mov rbx, rdi
    lea rdi, [rdi + 8]
    call p_alloc_atomic           # text holds no pointers: the collector never scans it
    mov QWORD PTR [rax], rbx
    pop rbx
    ret

# p_text_from(rdi = bytes, rsi = length) -> rax = new text object with a copy of the bytes
    .section .text.p_text_from,"ax",@progbits
    .globl p_text_from
p_text_from:
    push rbx
    push r12
    sub rsp, 8
    mov rbx, rdi
    mov r12, rsi
    mov rdi, rsi
    call p_text_new
    lea rdi, [rax + 8]
    mov rsi, rbx
    mov rcx, r12
    rep movsb
    add rsp, 8
    pop r12
    pop rbx
    ret

# ==================================================================================
#  Output: stdout is buffered (64 KiB), stderr is not.
# ==================================================================================

# p_write_all(edi = fd, rsi = bytes, rdx = length): write everything (retry short writes)
    .section .text.p_write_all,"ax",@progbits
p_write_all:
    mov r8d, edi
1:  test rdx, rdx
    jz 3f
    mov eax, SYS_WRITE
    mov edi, r8d
    push rsi
    push rdx
    syscall
    pop rdx
    pop rsi
    cmp rax, -4                   # EINTR: try again
    je 1b
    test rax, rax
    jle 3f                        # error (like a closed pipe): stop writing
    add rsi, rax
    sub rdx, rax
    jmp 1b
3:  ret

# p_out_flush(): write the stdout buffer out
    .section .text.p_out_flush,"ax",@progbits
    .globl p_out_flush
p_out_flush:
    mov rdx, QWORD PTR [rip + p_out_len]
    test rdx, rdx
    jz 1f
    sub rsp, 8
    mov edi, 1
    lea rsi, [rip + p_out_buf]
    call p_write_all
    add rsp, 8
    mov QWORD PTR [rip + p_out_len], 0
1:  ret

# p_out_bytes(rdi = bytes, rsi = length): append to the stdout buffer
    .section .text.p_out_bytes,"ax",@progbits
    .globl p_out_bytes
p_out_bytes:
    push rbx
    push r12
    sub rsp, 8
    mov rbx, rdi
    mov r12, rsi
    mov rax, QWORD PTR [rip + p_out_len]
    add rax, rsi
    cmp rax, OUTBUF_SIZE
    jbe .Lp_out_bytes_copy
    call p_out_flush
    cmp r12, OUTBUF_SIZE
    jb .Lp_out_bytes_copy
    mov edi, 1                    # huge write: skip the buffer
    mov rsi, rbx
    mov rdx, r12
    call p_write_all
    jmp .Lp_out_bytes_done
.Lp_out_bytes_copy:
    lea rdi, [rip + p_out_buf]
    add rdi, QWORD PTR [rip + p_out_len]
    mov rsi, rbx
    mov rcx, r12
    rep movsb
    add QWORD PTR [rip + p_out_len], r12
.Lp_out_bytes_done:
    add rsp, 8
    pop r12
    pop rbx
    ret

# p_out_text(rdi = text object): append it to stdout
    .section .text.p_out_text,"ax",@progbits
    .globl p_out_text
p_out_text:
    mov rsi, QWORD PTR [rdi]
    add rdi, 8
    jmp p_out_bytes

# p_write_text(rdi = text object): write it, and flush when stdout is a terminal
# (used for `clear screen` and `draw potato`)
    .section .text.p_write_text,"ax",@progbits
    .globl p_write_text
p_write_text:
    sub rsp, 8
    call p_out_text
    add rsp, 8
    cmp BYTE PTR [rip + p_out_tty], 0
    jne p_out_flush
    ret

# p_err_text(rdi = text object): write it to stderr right away
    .section .text.p_err_text,"ax",@progbits
p_err_text:
    mov rdx, QWORD PTR [rdi]
    lea rsi, [rdi + 8]
    mov edi, 2
    jmp p_write_all

# ==================================================================================
#  Stopping: success, exit codes, and potato problems
# ==================================================================================

# p_exit_ok(): flush and exit with code 0
    .section .text.p_exit_ok,"ax",@progbits
    .globl p_exit_ok
p_exit_ok:
    xor edi, edi
    jmp p_exit_now

# p_exit_now(rdi = exit code): flush and exit
    .section .text.p_exit_now,"ax",@progbits
    .globl p_exit_now
p_exit_now:
    push rdi
    call p_out_flush
    call p_gc_report              # only talks when POTATO_GC_STATS=1
    pop rdi
    mov eax, SYS_EXIT_GROUP
    syscall
    hlt

# p_fail(rdi = message text, rsi = hint text or 0): print a potato problem, exit 1.
# Never allocates (so it also works when memory has run out).
    .section .text.p_fail,"ax",@progbits
    .globl p_fail
p_fail:
    and rsp, -16                  # we never return, so just get aligned
    mov rbx, rdi
    mov r12, rsi
    call p_out_flush
    lea rdi, [rip + p_txt_fail_head]
    call p_err_text
    sub rsp, 32                   # format the line number into a stack buffer
    lea rdi, [rsp + 32]
    mov rsi, QWORD PTR [rip + p_line]
    call p_fmt_u64                # rax = first digit
    lea rdx, [rsp + 32]
    sub rdx, rax
    mov rsi, rax
    mov edi, 2
    call p_write_all
    add rsp, 32
    lea rdi, [rip + p_txt_fail_running]
    call p_err_text
    mov rdi, rbx
    call p_err_text
    call p_err_newline
    test r12, r12
    jz 1f
    lea rdi, [rip + p_txt_fail_hint]
    call p_err_text
    mov rdi, r12
    call p_err_text
    call p_err_newline
1:  call p_gc_report              # POTATO_GC_STATS=1 reports on the way out too (never allocates)
    mov eax, SYS_EXIT_GROUP
    mov edi, 1
    syscall
    hlt

    .section .text.p_err_newline,"ax",@progbits
p_err_newline:
    sub rsp, 8
    mov BYTE PTR [rsp], 10
    mov rsi, rsp
    mov edi, 2
    mov edx, 1
    call p_write_all
    add rsp, 8
    ret

# p_fmt_u64(rdi = END of a buffer, rsi = unsigned value) -> rax = start of the digits
# (writes the decimal digits backwards, ending just before rdi)
    .section .text.p_fmt_u64,"ax",@progbits
p_fmt_u64:
    mov rax, rsi
    mov rcx, rdi
    mov r8d, 10
1:  xor edx, edx
    div r8
    add dl, '0'
    dec rcx
    mov BYTE PTR [rcx], dl
    test rax, rax
    jnz 1b
    mov rax, rcx
    ret

# p_too_big(): "That number got too big for a potato."
    .section .text.p_too_big,"ax",@progbits
    .globl p_too_big
p_too_big:
    lea rdi, [rip + p_txt_too_big]
    lea rsi, [rip + p_txt_too_big_hint]
    jmp p_fail

# p_fail_msg3(rdi = text, (rsi, rdx) = a value to describe, rcx = text, r8 = hint or 0):
# fails with  <text><describe value><text>  (a common shape for messages)
    .section .text.p_fail_msg3,"ax",@progbits
    .globl p_fail_msg3
p_fail_msg3:
    and rsp, -16
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov rbp, r8
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    mov rsi, r12
    call sb_text
    mov rdi, rbx
    mov rsi, r13
    mov rdx, r14
    call sb_desc
    mov rdi, rbx
    mov rsi, r15
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov rdi, rax
    mov rsi, rbp
    call p_fail

# p_fail_wants(rdi = function name text, rsi = kind text, (rdx, rcx) = the value it got):
# "'<name>' wants <kind>, but got <desc>."
    .section .text.p_fail_wants,"ax",@progbits
    .globl p_fail_wants
p_fail_wants:
    and rsp, -16
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    mov esi, 0x27                 # '
    call sb_byte
    mov rdi, rbx
    mov rsi, r12
    call sb_text
    mov rdi, rbx
    lea rsi, [rip + p_txt_wants_mid]
    call sb_text
    mov rdi, rbx
    mov rsi, r13
    call sb_text
    mov rdi, rbx
    lea rsi, [rip + p_txt_but_got]
    call sb_text
    mov rdi, rbx
    mov rsi, r14
    mov rdx, r15
    call sb_desc
    mov rdi, rbx
    mov esi, '.'
    call sb_byte
    mov rdi, rbx
    call sb_finish
    mov rdi, rax
    xor esi, esi
    call p_fail

# p_enter(rdi = function name text): one call deeper. Fails past 3000.
    .section .text.p_enter,"ax",@progbits
    .globl p_enter
p_enter:
    mov rax, QWORD PTR [rip + p_depth]
    inc rax
    mov QWORD PTR [rip + p_depth], rax
    cmp rax, MAX_DEPTH
    jg 1f
    ret
1:  and rsp, -16
    mov r12, rdi
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    mov esi, 0x27
    call sb_byte
    mov rdi, rbx
    mov rsi, r12
    call sb_text
    mov rdi, rbx
    lea rsi, [rip + p_txt_deep_tail]
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov rdi, rax
    lea rsi, [rip + p_txt_deep_hint]
    call p_fail

# p_undef(rdi = variable name text, rsi = hint text or 0):
# "There is no variable called '<name>'." (default hint: "Make it first with: ...")
    .section .text.p_undef,"ax",@progbits
    .globl p_undef
p_undef:
    and rsp, -16
    mov r12, rdi
    mov r14, rsi
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    lea rsi, [rip + p_txt_undef_head]
    call sb_text
    mov rdi, rbx
    mov rsi, r12
    call sb_text
    mov rdi, rbx
    lea rsi, [rip + p_txt_quote_dot]
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov r13, rax
    test r14, r14
    jz 1f
    mov rdi, r13
    mov rsi, r14
    call p_fail
1:  call sb_new
    mov rbx, rax
    mov rdi, rbx
    lea rsi, [rip + p_txt_undef_hint_head]
    call sb_text
    mov rdi, rbx
    mov rsi, r12
    call sb_text
    mov rdi, rbx
    lea rsi, [rip + p_txt_undef_hint_tail]
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov rdi, r13
    mov rsi, rax
    call p_fail

# p_used_before(rdi = local variable name text): a local read before its `new var` ran.
# "'<name>' is used before it gets a value."
    .section .text.p_used_before,"ax",@progbits
    .globl p_used_before
p_used_before:
    and rsp, -16
    mov r12, rdi
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    mov esi, 0x27
    call sb_byte
    mov rdi, rbx
    mov rsi, r12
    call sb_text
    mov rdi, rbx
    lea rsi, [rip + p_txt_used_before]
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov r13, rax
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    lea rsi, [rip + p_txt_used_hint_head]
    call sb_text
    mov rdi, rbx
    mov rsi, r12
    call sb_text
    mov rdi, rbx
    lea rsi, [rip + p_txt_used_hint_tail]
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov rdi, r13
    mov rsi, rax
    call p_fail
    TEXTLIT p_txt_used_before, "' is used before it gets a value."
    TEXTLIT p_txt_used_hint_head, "In this function, '"
    TEXTLIT p_txt_used_hint_tail, "' gets its value later with 'let' or 'var'. Move that line up."

# p_no_var_to_change(rdi = global variable name text): `x = 5` before x exists.
# "There is no variable called '<name>' to change yet."
    .section .text.p_no_var_to_change,"ax",@progbits
    .globl p_no_var_to_change
p_no_var_to_change:
    and rsp, -16
    mov r12, rdi
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    lea rsi, [rip + p_txt_undef_head]
    call sb_text
    mov rdi, rbx
    mov rsi, r12
    call sb_text
    mov rdi, rbx
    lea rsi, [rip + p_txt_to_change]
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov r13, rax
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    lea rsi, [rip + p_txt_undef_hint_head]
    call sb_text
    mov rdi, rbx
    mov rsi, r12
    call sb_text
    mov rdi, rbx
    lea rsi, [rip + p_txt_undef_hint_tail]
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov rdi, r13
    mov rsi, rax
    call p_fail
    TEXTLIT p_txt_to_change, "' to change yet."

# ==================================================================================
#  The string builder: grow a text object while we write into it.
#  Builder: [+0] len, [+8] cap, [+16] obj (a text object with room for cap bytes).
# ==================================================================================

# sb_new() -> rax = builder
    .section .text.sb_new,"ax",@progbits
    .globl sb_new
sb_new:
    push rbx
    mov edi, 24
    call p_alloc
    mov rbx, rax
    mov edi, 8 + 56
    call p_alloc_atomic
    mov QWORD PTR [rbx + 16], rax
    mov QWORD PTR [rbx + 8], 56
    mov rax, rbx
    pop rbx
    ret

# sb_reserve(rdi = builder, rsi = extra bytes): make sure there is room
    .section .text.sb_reserve,"ax",@progbits
sb_reserve:
    mov rax, QWORD PTR [rdi]
    add rax, rsi
    cmp rax, QWORD PTR [rdi + 8]
    ja 1f
    ret
1:  push rbx
    push r12
    push r13
    mov rbx, rdi
    mov r12, QWORD PTR [rdi + 8]
    add r12, r12                  # new cap = max(2 * cap, len + extra)
    cmp r12, rax
    cmovb r12, rax
    lea rdi, [r12 + 8]
    call p_alloc_atomic
    mov r13, rax
    lea rdi, [rax + 8]            # copy what we have so far
    mov rsi, QWORD PTR [rbx + 16]
    add rsi, 8
    mov rcx, QWORD PTR [rbx]
    rep movsb
    mov QWORD PTR [rbx + 16], r13
    mov QWORD PTR [rbx + 8], r12
    pop r13
    pop r12
    pop rbx
    ret

# sb_bytes(rdi = builder, rsi = bytes, rdx = length)
    .section .text.sb_bytes,"ax",@progbits
    .globl sb_bytes
sb_bytes:
    push rbx
    push r12
    push r13
    mov rbx, rdi
    mov r12, rsi
    mov r13, rdx
    mov rsi, rdx
    call sb_reserve
    mov rdi, QWORD PTR [rbx + 16]
    add rdi, 8
    add rdi, QWORD PTR [rbx]
    mov rsi, r12
    mov rcx, r13
    rep movsb
    add QWORD PTR [rbx], r13
    pop r13
    pop r12
    pop rbx
    ret

# sb_byte(rdi = builder, esi = one byte)
    .section .text.sb_byte,"ax",@progbits
    .globl sb_byte
sb_byte:
    push rbx
    push r12
    sub rsp, 8
    mov rbx, rdi
    mov r12d, esi
    mov esi, 1
    call sb_reserve
    mov rax, QWORD PTR [rbx + 16]
    mov rcx, QWORD PTR [rbx]
    mov BYTE PTR [rax + rcx + 8], r12b
    inc QWORD PTR [rbx]
    add rsp, 8
    pop r12
    pop rbx
    ret

# sb_text(rdi = builder, rsi = text object)
    .section .text.sb_text,"ax",@progbits
    .globl sb_text
sb_text:
    mov rdx, QWORD PTR [rsi]
    add rsi, 8
    jmp sb_bytes

# sb_int(rdi = builder, rsi = signed 64-bit integer): append it in decimal
    .section .text.sb_int,"ax",@progbits
    .globl sb_int
sb_int:
    push rbx
    sub rsp, 32
    mov rbx, rdi
    lea rdi, [rsp + 32]
    mov r8, rsi
    test rsi, rsi
    jns 1f
    neg rsi                       # works for i64::MIN too (as an unsigned number)
1:  push r8
    sub rsp, 8
    call p_fmt_u64
    add rsp, 8
    pop r8
    test r8, r8
    jns 2f
    dec rax
    mov BYTE PTR [rax], '-'
2:  lea rdx, [rsp + 32]
    sub rdx, rax
    mov rsi, rax
    mov rdi, rbx
    call sb_bytes
    add rsp, 32
    pop rbx
    ret

# sb_finish(rdi = builder) -> rax = the finished text object
    .section .text.sb_finish,"ax",@progbits
    .globl sb_finish
sb_finish:
    mov rax, QWORD PTR [rdi + 16]
    mov rcx, QWORD PTR [rdi]
    mov QWORD PTR [rax], rcx
    ret

# sb_value(rdi = builder, rsi = tag, rdx = payload): how `say` shows a value
    .section .text.sb_value,"ax",@progbits
    .globl sb_value
sb_value:
    cmp rsi, TAG_INT
    jne 1f
    mov rsi, rdx
    jmp sb_int
1:  cmp rsi, TAG_FLOAT
    jne 1f
    mov rsi, rdx
    jmp sb_float
1:  cmp rsi, TAG_TEXT
    jne 1f
    mov rsi, rdx
    jmp sb_text
1:  cmp rsi, TAG_TRUTH
    jne 1f
    lea rsi, [rip + p_txt_true]
    lea rax, [rip + p_txt_false]
    test rdx, rdx
    cmovz rsi, rax
    jmp sb_text
1:  cmp rsi, TAG_LIST
    jne 1f
    mov rsi, rdx
    jmp sb_list
1:  lea rsi, [rip + p_txt_nothing]
    jmp sb_text

# sb_repr(rdi = builder, rsi = tag, rdx = payload): like sb_value, but text gets "quotes"
    .section .text.sb_repr,"ax",@progbits
    .globl sb_repr
sb_repr:
    cmp rsi, TAG_TEXT
    jne sb_value
    push rbx
    push r12
    sub rsp, 8
    mov rbx, rdi
    mov r12, rdx
    mov esi, '"'
    call sb_byte
    mov rdi, rbx
    mov rsi, r12
    call sb_text
    mov rdi, rbx
    mov esi, '"'
    call sb_byte
    add rsp, 8
    pop r12
    pop rbx
    ret

# sb_list(rdi = builder, rsi = list object): [1, "two", [3]]
    .section .text.sb_list,"ax",@progbits
sb_list:
    push rbx
    push r12
    push r13
    mov rbx, rdi
    mov r12, rsi
    xor r13d, r13d                # item index
    mov esi, '['
    call sb_byte
1:  cmp r13, QWORD PTR [r12 + LIST_LEN]
    jae 3f
    test r13, r13
    jz 2f
    mov rdi, rbx
    lea rsi, [rip + p_txt_comma_sp]
    call sb_text
2:  mov rax, r13
    shl rax, 4
    add rax, QWORD PTR [r12 + LIST_ITEMS]
    mov rdi, rbx
    mov rsi, QWORD PTR [rax]
    mov rdx, QWORD PTR [rax + 8]
    call sb_repr
    inc r13
    jmp 1b
3:  mov rdi, rbx
    mov esi, ']'
    call sb_byte
    pop r13
    pop r12
    pop rbx
    ret

# sb_desc(rdi = builder, rsi = tag, rdx = payload): describe a value for an error message
    .section .text.sb_desc,"ax",@progbits
    .globl sb_desc
sb_desc:
    push rbx
    push r12
    push r13
    mov rbx, rdi
    mov r12, rsi
    mov r13, rdx
    cmp rsi, TAG_INT
    je .Lsb_desc_number
    cmp rsi, TAG_FLOAT
    je .Lsb_desc_number
    cmp rsi, TAG_TEXT
    je .Lsb_desc_text
    cmp rsi, TAG_LIST
    je .Lsb_desc_list
    call sb_value                 # true / false / nothing
    jmp .Lsb_desc_done
.Lsb_desc_number:
    lea rsi, [rip + p_txt_the_number]
    call sb_text
    mov rdi, rbx
    mov rsi, r12
    mov rdx, r13
    call sb_value
    jmp .Lsb_desc_done
.Lsb_desc_text:
    lea rsi, [rip + p_txt_the_text]
    call sb_text
    lea rdi, [r13 + 8]            # at most the first 30 characters
    mov rsi, QWORD PTR [r13]
    mov edx, 30
    call p_utf8_offset
    mov rdi, rbx
    lea rsi, [r13 + 8]
    mov rdx, rax
    call sb_bytes
    mov rdi, rbx
    mov esi, '"'
    call sb_byte
    jmp .Lsb_desc_done
.Lsb_desc_list:
    lea rsi, [rip + p_txt_a_list_of]
    call sb_text
    mov rdi, rbx
    mov rsi, QWORD PTR [r13 + LIST_LEN]
    call sb_int
    mov rdi, rbx
    lea rsi, [rip + p_txt_item]
    call sb_text
    cmp QWORD PTR [r13 + LIST_LEN], 1
    je .Lsb_desc_done
    mov rdi, rbx
    mov esi, 's'
    call sb_byte
.Lsb_desc_done:
    pop r13
    pop r12
    pop rbx
    ret

# p_to_text(rdi = tag, rsi = payload) -> rax = text object (Display form)
    .section .text.p_to_text,"ax",@progbits
    .globl p_to_text
p_to_text:
    cmp rdi, TAG_TEXT
    jne 1f
    mov rax, rsi
    ret
1:  push rbx
    push r12
    push r13
    mov r12, rdi
    mov r13, rsi
    call sb_new
    mov rbx, rax
    mov rdi, rax
    mov rsi, r12
    mov rdx, r13
    call sb_value
    mov rdi, rbx
    call sb_finish
    pop r13
    pop r12
    pop rbx
    ret

# p_cat(rdi = values, rsi = count) -> text value: "Hi {name}" interpolation
    .section .text.p_cat,"ax",@progbits
    .globl p_cat
p_cat:
    push rbx
    push r12
    push r13
    push r14
    sub rsp, 8
    mov r12, rdi
    mov r13, rsi
    call sb_new
    mov rbx, rax
    xor r14d, r14d
1:  cmp r14, r13
    jae 2f
    mov rax, r14
    shl rax, 4
    mov rdi, rbx
    mov rsi, QWORD PTR [r12 + rax]
    mov rdx, QWORD PTR [r12 + rax + 8]
    call sb_value
    inc r14
    jmp 1b
2:  mov rdi, rbx
    call sb_finish
    mov rdx, rax
    mov eax, TAG_TEXT
    add rsp, 8
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# p_print(rdi = values, rsi = count, edx = style): say / yell / whisper / write
    .section .text.p_print,"ax",@progbits
    .globl p_print
p_print:
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi
    mov r13, rsi
    mov r15d, edx
    call sb_new
    mov rbx, rax
    xor r14d, r14d
1:  cmp r14, r13
    jae 3f
    test r14, r14
    jz 2f
    mov rdi, rbx
    mov esi, ' '
    call sb_byte
2:  mov rax, r14
    shl rax, 4
    mov rdi, rbx
    mov rsi, QWORD PTR [r12 + rax]
    mov rdx, QWORD PTR [r12 + rax + 8]
    call sb_value
    inc r14
    jmp 1b
3:  mov rdi, rbx
    call sb_finish
    mov rdi, rax
    cmp r15d, 1
    jne 4f
    call p_text_upper
    mov rdi, rax
    jmp 5f
4:  cmp r15d, 2
    jne 5f
    call p_text_lower
    mov rdi, rax
5:  call p_out_text
    cmp r15d, 3
    je 6f
    sub rsp, 16                   # a one-byte "\n" on the (still aligned) stack
    mov BYTE PTR [rsp], 10
    mov rdi, rsp
    mov esi, 1
    call p_out_bytes
    add rsp, 16
6:  cmp BYTE PTR [rip + p_out_tty], 0
    je 7f
    call p_out_flush
7:  pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# ==================================================================================
#  Lists
# ==================================================================================

# p_list_new(rdi = capacity) -> rax = empty list object
    .section .text.p_list_new,"ax",@progbits
    .globl p_list_new
p_list_new:
    push rbx
    push r12
    sub rsp, 8
    mov r12, rdi
    cmp r12, 4
    jae 1f
    mov r12d, 4
1:  mov edi, 24
    call p_alloc
    mov rbx, rax
    mov rdi, r12
    shl rdi, 4
    call p_alloc
    mov QWORD PTR [rbx + LIST_ITEMS], rax
    mov QWORD PTR [rbx + LIST_CAP], r12
    mov rax, rbx
    add rsp, 8
    pop r12
    pop rbx
    ret

# p_list_push(rdi = list, rsi = tag, rdx = payload): add one item at the end
    .section .text.p_list_push,"ax",@progbits
    .globl p_list_push
p_list_push:
    mov rax, QWORD PTR [rdi + LIST_LEN]
    cmp rax, QWORD PTR [rdi + LIST_CAP]
    jb 1f
    push rbx
    push r12
    push r13
    push r14
    sub rsp, 8
    mov rbx, rdi
    mov r12, rsi
    mov r13, rdx
    mov r14, QWORD PTR [rbx + LIST_CAP]
    add r14, r14                  # double the room
    mov rdi, r14
    shl rdi, 4
    call p_alloc
    mov rdi, rax
    mov rsi, QWORD PTR [rbx + LIST_ITEMS]
    mov rcx, QWORD PTR [rbx + LIST_LEN]
    shl rcx, 4
    rep movsb
    mov QWORD PTR [rbx + LIST_ITEMS], rax
    mov QWORD PTR [rbx + LIST_CAP], r14
    mov rdi, rbx
    mov rsi, r12
    mov rdx, r13
    add rsp, 8
    pop r14
    pop r13
    pop r12
    pop rbx
    mov rax, QWORD PTR [rdi + LIST_LEN]
1:  mov rcx, rax
    shl rcx, 4
    add rcx, QWORD PTR [rdi + LIST_ITEMS]
    mov QWORD PTR [rcx], rsi
    mov QWORD PTR [rcx + 8], rdx
    inc rax
    mov QWORD PTR [rdi + LIST_LEN], rax
    ret

# p_list_from(rdi = values, rsi = count) -> list value holding copies of the values
    .section .text.p_list_from,"ax",@progbits
    .globl p_list_from
p_list_from:
    push rbx
    push r12
    push r13
    mov r12, rdi
    mov r13, rsi
    mov rdi, rsi
    call p_list_new
    mov rbx, rax
    mov rdi, QWORD PTR [rbx + LIST_ITEMS]
    mov rsi, r12
    mov rcx, r13
    shl rcx, 4
    rep movsb
    mov QWORD PTR [rbx + LIST_LEN], r13
    mov rdx, rbx
    mov eax, TAG_LIST
    pop r13
    pop r12
    pop rbx
    ret

# p_list_copy(rdi = list) -> rax = a new list object with the same items
    .section .text.p_list_copy,"ax",@progbits
    .globl p_list_copy
p_list_copy:
    push rbx
    mov rsi, QWORD PTR [rdi + LIST_LEN]
    mov rdi, QWORD PTR [rdi + LIST_ITEMS]
    call p_list_from
    mov rax, rdx
    pop rbx
    ret

# ==================================================================================
#  Truth, equality, and loop helpers
# ==================================================================================

# p_values_equal((rdi, rsi), (rdx, rcx)) -> eax = 1 if equal (2 == 2.0, lists deep)
    .section .text.p_values_equal,"ax",@progbits
    .globl p_values_equal
p_values_equal:
    cmp rdi, TAG_INT
    jne 1f
    cmp rdx, TAG_INT
    jne 1f
    xor eax, eax
    cmp rsi, rcx
    sete al
    ret
1:  lea rax, [rdi - 1]            # both numbers? (tag 1 or 2)
    cmp rax, 1
    ja .Lp_values_equal_same
    lea rax, [rdx - 1]
    cmp rax, 1
    ja .Lp_values_equal_same
    movq xmm0, rsi
    cmp rdi, TAG_INT
    jne 2f
    cvtsi2sd xmm0, rsi
2:  movq xmm1, rcx
    cmp rdx, TAG_INT
    jne 3f
    cvtsi2sd xmm1, rcx
3:  xor eax, eax
    ucomisd xmm0, xmm1
    jne 4f
    jp 4f
    mov eax, 1
4:  ret
.Lp_values_equal_same:
    xor eax, eax
    cmp rdi, rdx
    jne 4b                        # different types are never equal
    cmp rdi, TAG_NOTHING
    jne 5f
    mov eax, 1
    ret
5:  cmp rdi, TAG_TRUTH
    jne 6f
    cmp rsi, rcx
    sete al
    ret
6:  cmp rdi, TAG_TEXT
    jne 7f
    mov rdi, rsi
    mov rsi, rcx
    jmp p_text_eq
7:  cmp rdi, TAG_LIST
    jne 4b
    mov eax, 1
    cmp rsi, rcx                  # the very same list
    je 4b
    xor eax, eax
    mov r8, QWORD PTR [rsi + LIST_LEN]
    cmp r8, QWORD PTR [rcx + LIST_LEN]
    jne 4b
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, QWORD PTR [rsi + LIST_ITEMS]
    mov r13, QWORD PTR [rcx + LIST_ITEMS]
    mov r14, r8
    xor ebx, ebx
8:  mov eax, 1
    cmp rbx, r14
    jae 9f
    mov r15, rbx
    shl r15, 4
    mov rdi, QWORD PTR [r12 + r15]
    mov rsi, QWORD PTR [r12 + r15 + 8]
    mov rdx, QWORD PTR [r13 + r15]
    mov rcx, QWORD PTR [r13 + r15 + 8]
    call p_values_equal
    test eax, eax
    jz 9f
    inc rbx
    jmp 8b
9:  pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# p_truth(rdi = tag, rsi = payload) -> eax = 0/1. Anything but a truth is a problem.
    .section .text.p_truth,"ax",@progbits
    .globl p_truth
p_truth:
    cmp rdi, TAG_TRUTH
    jne 1f
    mov eax, esi
    ret
1:  mov rdx, rsi
    mov rsi, rdi
    lea rdi, [rip + p_txt_truth_head]
    lea rcx, [rip + p_txt_dot]
    lea r8, [rip + p_txt_truth_hint]
    jmp p_fail_msg3
    TEXTLIT p_txt_dot, "."

# p_not(rdi = tag, rsi = payload) -> truth value
    .section .text.p_not,"ax",@progbits
    .globl p_not
p_not:
    sub rsp, 8
    call p_truth
    add rsp, 8
    xor eax, 1
    mov edx, eax
    mov eax, TAG_TRUTH
    ret

# p_want_count_int(value) -> rax = the int, or "'for' wants a whole number, but got X."
    .section .text.p_want_count_int,"ax",@progbits
    .globl p_want_count_int
p_want_count_int:
    cmp rdi, TAG_INT
    jne 1f
    mov rax, rsi
    ret
1:  mov rdx, rdi
    mov rcx, rsi
    lea rdi, [rip + p_txt_count]
    lea rsi, [rip + p_txt_k_int]
    jmp p_fail_wants

# p_repeat_count(value) -> rax = how many times
    .section .text.p_repeat_count,"ax",@progbits
    .globl p_repeat_count
p_repeat_count:
    cmp rdi, TAG_INT
    jne 1f
    mov rax, rsi
    ret
1:  mov rdx, rsi
    mov rsi, rdi
    lea rdi, [rip + p_txt_repeat_head]
    lea rcx, [rip + p_txt_dot]
    xor r8d, r8d
    jmp p_fail_msg3

# p_count_zero(): "Counting by 0 would never get anywhere."
    .section .text.p_count_zero,"ax",@progbits
    .globl p_count_zero
p_count_zero:
    lea rdi, [rip + p_txt_count_zero]
    xor esi, esi
    jmp p_fail

# p_items(value) -> rax = a fresh list object to walk with `for each`
    .section .text.p_items,"ax",@progbits
    .globl p_items
p_items:
    cmp rdi, TAG_LIST
    jne 1f
    mov rdi, rsi
    jmp p_list_copy
1:  cmp rdi, TAG_TEXT
    jne 2f
    mov rdi, rsi
    jmp p_text_chars
2:  mov rdx, rsi
    mov rsi, rdi
    lea rdi, [rip + p_txt_foreach_head]
    lea rcx, [rip + p_txt_dot]
    xor r8d, r8d
    jmp p_fail_msg3

# ==================================================================================
#  UTF-8 and text helpers
# ==================================================================================

# p_utf8_decode(rdi = bytes, rsi = bytes left) -> eax = code point, edx = its length
    .section .text.p_utf8_decode,"ax",@progbits
    .globl p_utf8_decode
p_utf8_decode:
    movzx eax, BYTE PTR [rdi]
    cmp eax, 0x80
    jae 1f
    mov edx, 1
    ret
1:  cmp eax, 0xE0
    jae 2f
    and eax, 0x1F                 # 110xxxxx 10xxxxxx
    movzx ecx, BYTE PTR [rdi + 1]
    and ecx, 0x3F
    shl eax, 6
    or eax, ecx
    mov edx, 2
    ret
2:  cmp eax, 0xF0
    jae 3f
    and eax, 0x0F                 # 1110xxxx 10xxxxxx 10xxxxxx
    movzx ecx, BYTE PTR [rdi + 1]
    and ecx, 0x3F
    shl eax, 6
    or eax, ecx
    movzx ecx, BYTE PTR [rdi + 2]
    and ecx, 0x3F
    shl eax, 6
    or eax, ecx
    mov edx, 3
    ret
3:  and eax, 0x07                 # 11110xxx + three continuation bytes
    movzx ecx, BYTE PTR [rdi + 1]
    and ecx, 0x3F
    shl eax, 6
    or eax, ecx
    movzx ecx, BYTE PTR [rdi + 2]
    and ecx, 0x3F
    shl eax, 6
    or eax, ecx
    movzx ecx, BYTE PTR [rdi + 3]
    and ecx, 0x3F
    shl eax, 6
    or eax, ecx
    mov edx, 4
    ret

# p_utf8_count(rdi = bytes, rsi = length) -> rax = number of characters
    .section .text.p_utf8_count,"ax",@progbits
    .globl p_utf8_count
p_utf8_count:
    xor eax, eax
    xor ecx, ecx
1:  cmp rcx, rsi
    jae 2f
    movzx edx, BYTE PTR [rdi + rcx]
    and edx, 0xC0
    cmp edx, 0x80                 # continuation bytes do not start a character
    je 3f
    inc rax
3:  inc rcx
    jmp 1b
2:  ret

# p_utf8_offset(rdi = bytes, rsi = length, rdx = character index) -> rax = byte offset
# of that character (length when the index is at or past the end)
    .section .text.p_utf8_offset,"ax",@progbits
    .globl p_utf8_offset
p_utf8_offset:
    xor eax, eax                  # byte offset
    xor ecx, ecx                  # characters passed
1:  cmp rax, rsi
    jae 2f
    movzx r8d, BYTE PTR [rdi + rax]
    and r8d, 0xC0
    cmp r8d, 0x80
    je 3f
    cmp rcx, rdx
    je 4f
    inc rcx
3:  inc rax
    jmp 1b
2:  mov rax, rsi
4:  ret

# p_is_white(edi = code point) -> eax = 1 for Unicode White_Space (Rust char::is_whitespace)
    .section .text.p_is_white,"ax",@progbits
    .globl p_is_white
p_is_white:
    mov eax, 1
    cmp edi, 0x20
    je 9f
    lea ecx, [rdi - 9]            # \t \n \v \f \r
    cmp ecx, 4
    jbe 9f
    cmp edi, 0x85
    je 9f
    cmp edi, 0xA0
    je 9f
    cmp edi, 0x1680
    je 9f
    lea ecx, [rdi - 0x2000]       # U+2000 .. U+200A
    cmp ecx, 0x0A
    jbe 9f
    cmp edi, 0x2028
    je 9f
    cmp edi, 0x2029
    je 9f
    cmp edi, 0x202F
    je 9f
    cmp edi, 0x205F
    je 9f
    cmp edi, 0x3000
    je 9f
    xor eax, eax
9:  ret

# p_trim_bounds(rdi = bytes, rsi = length) -> rax = start, rdx = end (White_Space trimmed)
    .section .text.p_trim_bounds,"ax",@progbits
    .globl p_trim_bounds
p_trim_bounds:
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov rbx, rdi
    mov r12, rsi
    xor r13d, r13d                # start
1:  cmp r13, r12
    jae 2f
    lea rdi, [rbx + r13]
    mov rsi, r12
    sub rsi, r13
    call p_utf8_decode
    mov r15d, edx
    mov edi, eax
    call p_is_white
    test eax, eax
    jz 2f
    add r13, r15
    jmp 1b
2:  mov r14, r12                  # end
3:  cmp r14, r13
    jbe 5f
    mov r15, r14                  # find the start of the last character
4:  dec r15
    movzx eax, BYTE PTR [rbx + r15]
    and eax, 0xC0
    cmp eax, 0x80
    je 4b
    lea rdi, [rbx + r15]
    mov rsi, r14
    sub rsi, r15
    call p_utf8_decode
    mov edi, eax
    call p_is_white
    test eax, eax
    jz 5f
    mov r14, r15
    jmp 3b
5:  mov rax, r13
    mov rdx, r14
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# p_text_find(rdi = haystack text, rsi = needle text, rdx = start byte) -> rax = byte
# offset of the first match at or after start, or -1. Short needles: check every position.
# Long needles: Rabin-Karp with a rolling hash modulo the prime 2^61 - 1, so even nasty
# inputs like "aaaa...ab" stay fast; every hash hit is checked byte by byte.
    .section .text.p_text_find,"ax",@progbits
    .globl p_text_find
p_text_find:
    mov r8, QWORD PTR [rdi]       # haystack length
    mov r9, QWORD PTR [rsi]       # needle length
    lea r10, [rdi + 8]
    lea r11, [rsi + 8]
    mov rax, rdx
    cmp rax, r8
    ja .Lp_text_find_none
    mov rcx, r8
    sub rcx, r9
    jb .Lp_text_find_none         # needle longer than haystack
    cmp r9, 16
    ja p_text_find_rk
1:  cmp rax, rcx                  # the last position a match can start
    ja .Lp_text_find_none
    xor edx, edx                  # compare the needle at position rax
2:  cmp rdx, r9
    jae 9f
    lea rsi, [r10 + rax]
    movzx edi, BYTE PTR [rsi + rdx]
    cmp dil, BYTE PTR [r11 + rdx]
    jne 3f
    inc rdx
    jmp 2b
3:  inc rax
    jmp 1b
.Lp_text_find_none:
    mov rax, -1
9:  ret

# p_mulmod61(rdi = a, rsi = b) -> rax = a * b mod (2^61 - 1)   (a, b < 2^61 - 1)
    .section .text.p_mulmod61,"ax",@progbits
p_mulmod61:
    mov rax, rdi
    mul rsi                       # rdx:rax = a * b (< 2^122)
    mov rcx, rax
    shrd rax, rdx, 61             # rax = low 64 bits of (product >> 61)
    movabs r11, 0x1FFFFFFFFFFFFFFF
    and rcx, r11                  # product mod 2^61
    add rax, rcx                  # 2^61 = 1 (mod p), so fold the high part in
    mov rcx, rax
    sub rcx, r11
    cmovae rax, rcx               # one subtraction brings it below p
    ret

# p_text_find_rk: the long-needle half of p_text_find (same registers: r8 hay length,
# r9 needle length, r10 hay bytes, r11 needle bytes, rax start, rcx last start).
    .section .text.p_text_find_rk,"ax",@progbits
p_text_find_rk:
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15
    sub rsp, 40                   # [rsp] last start, [rsp+8] B^(m-1), [rsp+16] needle hash,
    mov QWORD PTR [rsp], rcx      # [rsp+24] needle bytes, [rsp+32] hay bytes
    mov QWORD PTR [rsp + 24], r11
    mov QWORD PTR [rsp + 32], r10
    mov r12, rax                  # r12 = position of the window
    mov r13, r9                   # r13 = needle length m
    movabs rbp, 0x1FFFFFFFFFFFFFFF  # rbp = p
    mov r15, 1000003              # r15 = the base B
    # B^(m-1)
    mov rbx, 1
    mov r14, r13
    dec r14
1:  test r14, r14
    jz 2f
    mov rdi, rbx
    mov rsi, r15
    call p_mulmod61
    mov rbx, rax
    dec r14
    jmp 1b
2:  mov QWORD PTR [rsp + 8], rbx
    # hash of the needle, and of the first window
    xor ebx, ebx                  # rbx = needle hash
    xor r14d, r14d                # r14 = window hash
    xor ecx, ecx
3:  cmp rcx, r13
    jae 4f
    push rcx
    sub rsp, 8
    mov rdi, rbx
    mov rsi, r15
    call p_mulmod61
    mov rcx, QWORD PTR [rsp + 8]
    mov rdx, QWORD PTR [rsp + 24 + 16]   # the needle (our frame moved down 16 bytes)
    movzx edx, BYTE PTR [rdx + rcx]
    add rax, rdx
    mov rcx, rax                  # keep hashes fully reduced so equal means equal
    sub rcx, rbp
    cmovae rax, rcx
    mov rbx, rax
    mov rdi, r14
    mov rsi, r15
    call p_mulmod61
    mov rcx, QWORD PTR [rsp + 8]
    mov rdx, QWORD PTR [rsp + 32 + 16]   # the haystack
    add rdx, r12
    movzx edx, BYTE PTR [rdx + rcx]
    add rax, rdx
    mov rcx, rax
    sub rcx, rbp
    cmovae rax, rcx
    mov r14, rax
    add rsp, 8
    pop rcx
    inc rcx
    jmp 3b
4:  mov QWORD PTR [rsp + 16], rbx
.Lp_text_find_rk_loop:
    cmp r14, QWORD PTR [rsp + 16]
    jne .Lp_text_find_rk_next
    mov rsi, QWORD PTR [rsp + 32]  # the hashes agree: compare the bytes for real
    add rsi, r12
    mov rdi, QWORD PTR [rsp + 24]
    mov rcx, r13
    repe cmpsb
    je .Lp_text_find_rk_found
.Lp_text_find_rk_next:
    cmp r12, QWORD PTR [rsp]
    jae .Lp_text_find_rk_none
    # roll: drop byte [r12], add byte [r12 + m]
    mov rdx, QWORD PTR [rsp + 32]
    movzx edi, BYTE PTR [rdx + r12]
    mov rsi, QWORD PTR [rsp + 8]
    call p_mulmod61               # old byte * B^(m-1)
    mov rcx, r14
    add rcx, rbp
    sub rcx, rax                  # window - old part (kept positive with + p)
    mov rax, rcx
    sub rcx, rbp
    cmovae rax, rcx
    mov rdi, rax
    mov rsi, r15
    call p_mulmod61
    mov rdx, QWORD PTR [rsp + 32]
    lea rcx, [r12 + r13]
    movzx edx, BYTE PTR [rdx + rcx]
    add rax, rdx
    mov rcx, rax
    sub rcx, rbp
    cmovae rax, rcx
    mov r14, rax
    inc r12
    jmp .Lp_text_find_rk_loop
.Lp_text_find_rk_found:
    mov rax, r12
    jmp 5f
.Lp_text_find_rk_none:
    mov rax, -1
5:  add rsp, 40
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret

# p_text_eq(rdi = text, rsi = text) -> eax = 1 when the bytes are the same
    .section .text.p_text_eq,"ax",@progbits
    .globl p_text_eq
p_text_eq:
    mov eax, 1
    cmp rdi, rsi
    je 9f
    xor eax, eax
    mov rcx, QWORD PTR [rdi]
    cmp rcx, QWORD PTR [rsi]
    jne 9f
    mov eax, 1
    test rcx, rcx                 # two empty texts are equal (and repe cmpsb would
    jz 9f                         # not touch the flags at all)
    xor eax, eax
    add rdi, 8
    add rsi, 8
    repe cmpsb
    jne 9f
    mov eax, 1
9:  ret

# p_text_cmp(rdi = text, rsi = text) -> eax = -1, 0 or 1 (alphabetical by code point)
    .section .text.p_text_cmp,"ax",@progbits
    .globl p_text_cmp
p_text_cmp:
    mov r8, QWORD PTR [rdi]
    mov r9, QWORD PTR [rsi]
    mov rcx, r8
    cmp rcx, r9
    cmova rcx, r9                 # the shorter length
    xor edx, edx
1:  cmp rdx, rcx
    jae 2f
    movzx eax, BYTE PTR [rdi + rdx + 8]
    movzx r10d, BYTE PTR [rsi + rdx + 8]
    cmp eax, r10d
    jb 3f
    ja 4f
    inc rdx
    jmp 1b
2:  cmp r8, r9                    # same start: the shorter one comes first
    jb 3f
    ja 4f
    xor eax, eax
    ret
3:  mov eax, -1
    ret
4:  mov eax, 1
    ret

# ==================================================================================
#  Chance and time
# ==================================================================================

# p_rng_next() -> eax = next xorshift32 number (same sequence in every PotatoLang backend)
    .section .text.p_rng_next,"ax",@progbits
    .globl p_rng_next
p_rng_next:
    mov eax, DWORD PTR [rip + p_rng_state]
    mov ecx, eax
    shl ecx, 13
    xor eax, ecx
    mov ecx, eax
    shr ecx, 17
    xor eax, ecx
    mov ecx, eax
    shl ecx, 5
    xor eax, ecx
    mov DWORD PTR [rip + p_rng_state], eax
    ret

# p_rng_range(rdi = a, rsi = b) -> rax = a whole number from a to b (a <= b)
    .section .text.p_rng_range,"ax",@progbits
    .globl p_rng_range
p_rng_range:
    push rdi
    push rsi
    sub rsp, 8
    call p_rng_next               # rax = r (zero-extended u32)
    add rsp, 8
    pop rsi
    pop rdi
    mov rcx, rsi
    sub rcx, rdi                  # rcx = b - a (as unsigned)
    mov edx, 0xFFFFFFFF
    cmp rcx, rdx
    jae 1f                        # span > 2^32: r is already in range
    inc rcx
    xor edx, edx
    div rcx                       # rdx = r % span
    mov rax, rdx
1:  add rax, rdi
    ret

# p_rng_float() -> rax = bits of a float in [0, 1)
    .section .text.p_rng_float,"ax",@progbits
    .globl p_rng_float
p_rng_float:
    sub rsp, 8
    call p_rng_next
    add rsp, 8
    cvtsi2sd xmm0, rax
    movabs rax, 0x3DF0000000000000    # 2^-32
    movq xmm1, rax
    mulsd xmm0, xmm1
    movq rax, xmm0
    ret

# p_now_ms() -> rax = milliseconds since 1970
    .section .text.p_now_ms,"ax",@progbits
    .globl p_now_ms
p_now_ms:
    mov eax, SYS_CLOCK_GETTIME
    xor edi, edi                  # CLOCK_REALTIME
    lea rsi, [rip + p_timespec]
    syscall
    mov rax, QWORD PTR [rip + p_timespec + 8]
    xor edx, edx
    mov ecx, 1000000
    div rcx
    mov rcx, rax
    imul rax, QWORD PTR [rip + p_timespec], 1000
    add rax, rcx
    ret

# ===================================== end of the core ==============================

# =====================================================================================
#  Test harness for rt_float.s: a line protocol on stdin (driven by tests/asm_float.rs)
#
#  Each input line is one request, each output line is one answer:
#    F <16 hex digits>        sb_float(bits)            -> the text, e.g. 0.1, 1e+16
#    P <text>                 p_parse_number(text)      -> I <decimal> | F <16 hex> | N
#    Q <hex digits>           p_parse_number(bytes)     -> I <decimal> | F <16 hex> | N
#                             (the bytes are the hex pairs: lets a test send any byte)
#    W <16 hex> <16 hex>      p_powf(a, b)              -> 16 lowercase hex digits
#    M <16 hex> <16 hex>      p_fmodf(a, b)             -> 16 lowercase hex digits
#  A blank input line gives a blank output line.
#
#  Every call goes through hx_guard, which checks the rules of the calling convention:
#  rbx, rbp and r12-r15 must come back unchanged, the x87 control word must still be 0x037F,
#  the x87 stack must be empty and TOP must be 0. A broken answer gets the mark " !GUARD" at
#  its end, so the Rust test reports it as a mismatch.
# =====================================================================================

    .intel_syntax noprefix

    .section .rodata.hx_nl,"a",@progbits
hx_nl:
    .ascii "\n"

    TEXTLIT t_hx_i, "I "
    TEXTLIT t_hx_f, "F "
    TEXTLIT t_hx_n, "N"
    TEXTLIT t_hx_guard, " !GUARD"

    .section .bss.hx_state,"aw",@nobits
    .balign 16
hx_fx:    .zero 512                  # FXSAVE area (must be 16-byte aligned)
hx_viol:  .zero 8                    # 1 when the last guarded call broke a rule

# hx_guard(rdi = function, rsi = first argument, rdx = second argument) -> (rax, rdx) = what
# the function returned. Canaries go into rbx, rbp and r12-r15 before the call. Afterwards
# they must still be there, and the x87 unit must look as it did at the start.
    .section .text.hx_guard,"ax",@progbits
hx_guard:
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15                             # 6 pushes: rsp % 16 == 8 again
    sub rsp, 8                           # aligned for the call
    mov r11, rdi                         # the function
    mov rdi, rsi
    mov rsi, rdx
    movabs rbx, 0x1111111111111111
    movabs rbp, 0x2222222222222222
    movabs r12, 0x3333333333333333
    movabs r13, 0x4444444444444444
    movabs r14, 0x5555555555555555
    movabs r15, 0x6666666666666666
    call r11
    # rax and rdx must survive the checks: only rcx and r8 are used from here on
    movabs rcx, 0x1111111111111111
    xor rbx, rcx                         # xor is 0 when the canary is unchanged
    movabs rcx, 0x2222222222222222
    xor rbp, rcx
    movabs rcx, 0x3333333333333333
    xor r12, rcx
    movabs rcx, 0x4444444444444444
    xor r13, rcx
    movabs rcx, 0x5555555555555555
    xor r14, rcx
    movabs rcx, 0x6666666666666666
    xor r15, rcx
    mov r8, rbx
    or r8, rbp
    or r8, r12
    or r8, r13
    or r8, r14
    or r8, r15
    fxsave [rip + hx_fx]                 # reads the x87 state without changing it
    movzx ecx, WORD PTR [rip + hx_fx]    # the control word: must be 0x037F
    cmp ecx, 0x37F
    jne 1f
    movzx ecx, WORD PTR [rip + hx_fx + 2] # the status word: TOP (bits 11-13) must be 0
    and ecx, 0x3800
    jnz 1f
    cmp BYTE PTR [rip + hx_fx + 4], 0    # the abridged tag word: no register in use
    jne 1f
    test r8, r8
    jz 2f
1:  mov QWORD PTR [rip + hx_viol], 1
2:  add rsp, 8
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret

# hx_hex_digit(edi = one character 0-9 a-f) -> eax = its value
    .section .text.hx_hex_digit,"ax",@progbits
hx_hex_digit:
    cmp edi, '9'
    jbe 1f
    lea eax, [rdi - 87]                  # 'a' = 97 is 10
    ret
1:  lea eax, [rdi - 48]                  # '0' = 48
    ret

# hx_parse16(rdi = 16 hex characters) -> rax = their value
    .section .text.hx_parse16,"ax",@progbits
hx_parse16:
    push rbx
    push r12
    push r13
    mov rbx, rdi
    xor r12d, r12d
    mov r13d, 16
1:  movzx edi, BYTE PTR [rbx]
    call hx_hex_digit
    shl r12, 4
    or r12, rax
    inc rbx
    dec r13d
    jnz 1b
    mov rax, r12
    pop r13
    pop r12
    pop rbx
    ret

# hx_put_hex16(rdi = builder, rsi = value): appends 16 lowercase hex digits
    .section .text.hx_put_hex16,"ax",@progbits
hx_put_hex16:
    push rbx
    push r12
    push r13
    mov rbx, rdi
    mov r12, rsi
    mov r13d, 60                         # the shift for the top nibble
1:  mov rax, r12
    mov ecx, r13d
    shr rax, cl
    and eax, 15
    mov esi, eax
    add esi, '0'
    cmp eax, 10
    jb 2f
    add esi, 'a' - '0' - 10
2:  mov rdi, rbx
    call sb_byte
    sub r13d, 4
    jns 1b
    pop r13
    pop r12
    pop rbx
    ret

# hx_emit_value(rdi = builder, rsi = tag, rdx = payload): "I <dec>", "F <hex>" or "N"
    .section .text.hx_emit_value,"ax",@progbits
hx_emit_value:
    push rbx
    push r12
    push r13
    mov rbx, rdi
    mov r12, rsi
    mov r13, rdx
    cmp r12, TAG_INT
    jne 1f
    mov rdi, rbx
    lea rsi, [rip + t_hx_i]
    call sb_text
    mov rdi, rbx
    mov rsi, r13
    call sb_int
    jmp 3f
1:  cmp r12, TAG_FLOAT
    jne 2f
    mov rdi, rbx
    lea rsi, [rip + t_hx_f]
    call sb_text
    mov rdi, rbx
    mov rsi, r13
    call hx_put_hex16
    jmp 3f
2:  mov rdi, rbx
    lea rsi, [rip + t_hx_n]
    call sb_text
3:  pop r13
    pop r12
    pop rbx
    ret

# hx_finish_line(rdi = builder): adds the guard mark when a rule was broken, then writes
# the text and a newline
    .section .text.hx_finish_line,"ax",@progbits
hx_finish_line:
    push rbx                             # rsp % 16 == 0 now
    mov rbx, rdi
    cmp QWORD PTR [rip + hx_viol], 0
    je 1f
    mov QWORD PTR [rip + hx_viol], 0
    mov rdi, rbx
    lea rsi, [rip + t_hx_guard]
    call sb_text
1:  mov rdi, rbx
    call sb_finish                       # rax = the text
    mov rdi, rax
    call p_out_text
    lea rdi, [rip + hx_nl]
    mov esi, 1
    call p_out_bytes
    pop rbx
    ret

# hx_do_float(rdi = bits): one "F" line
    .section .text.hx_do_float,"ax",@progbits
hx_do_float:
    push rbx
    push r12
    sub rsp, 8                           # rsp % 16 == 0 again
    mov r12, rdi
    call sb_new
    mov rbx, rax                         # the builder
    lea rdi, [rip + sb_float]
    mov rsi, rbx
    mov rdx, r12
    call hx_guard
    mov rdi, rbx
    call hx_finish_line
    add rsp, 8
    pop r12
    pop rbx
    ret

# hx_do_parse(rdi = bytes, rsi = length): one "P" or "Q" line
    .section .text.hx_do_parse,"ax",@progbits
hx_do_parse:
    push rbx
    push r12
    push r13                             # rsp % 16 == 0
    mov rdx, rsi                         # the second argument: the length
    mov rsi, rdi                         # the first argument: the bytes
    lea rdi, [rip + p_parse_number]
    call hx_guard                        # (rax, rdx) = the value
    mov rbx, rax
    mov r12, rdx
    call sb_new
    mov r13, rax
    mov rdi, r13
    mov rsi, rbx
    mov rdx, r12
    call hx_emit_value
    mov rdi, r13
    call hx_finish_line
    pop r13
    pop r12
    pop rbx
    ret

# hx_do_pow(rdi = a, rsi = b): one "W" line
    .section .text.hx_do_pow,"ax",@progbits
hx_do_pow:
    push rbx
    push r12
    push r13                             # rsp % 16 == 0
    mov rdx, rsi                         # the second argument: b
    mov rsi, rdi                         # the first argument: a
    lea rdi, [rip + p_powf]
    call hx_guard
    mov rbx, rax
    call sb_new
    mov r12, rax
    mov rdi, r12
    mov rsi, rbx
    call hx_put_hex16
    mov rdi, r12
    call hx_finish_line
    pop r13
    pop r12
    pop rbx
    ret

# hx_do_fmod(rdi = a, rsi = b): one "M" line
    .section .text.hx_do_fmod,"ax",@progbits
hx_do_fmod:
    push rbx
    push r12
    push r13                             # rsp % 16 == 0
    mov rdx, rsi
    mov rsi, rdi
    lea rdi, [rip + p_fmodf]
    call hx_guard
    mov rbx, rax
    call sb_new
    mov r12, rax
    mov rdi, r12
    mov rsi, rbx
    call hx_put_hex16
    mov rdi, r12
    call hx_finish_line
    pop r13
    pop r12
    pop rbx
    ret

# hx_decode_hex(rdi = hex digits, rsi = number of bytes, rdx = output)
    .section .text.hx_decode_hex,"ax",@progbits
hx_decode_hex:
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov rbx, rdi
    mov r12, rsi
    mov r13, rdx
    xor r14d, r14d
1:  cmp r14, r12
    jae 2f
    movzx edi, BYTE PTR [rbx]
    call hx_hex_digit
    mov r15d, eax
    shl r15d, 4
    movzx edi, BYTE PTR [rbx + 1]
    call hx_hex_digit
    or r15d, eax
    mov BYTE PTR [r13 + r14], r15b
    add rbx, 2
    inc r14
    jmp 1b
2:  pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# potato_main: read all of stdin, then answer every line
    .section .text.potato_main,"ax",@progbits
    .globl potato_main
potato_main:
    push rbx
    push r12
    push r13
    push r14
    push r15
    push rbp
    sub rsp, 8                           # aligned
    # ---- read all of stdin into a buffer that grows (rbx = buffer, r13 = length)
    mov r12, 1048576                     # capacity
    mov rdi, r12
    call p_alloc
    mov rbx, rax
    xor r13d, r13d
1:  cmp r13, r12
    jb 2f
    mov r14, r12                         # full: a buffer twice as big
    add r14, r12
    mov rdi, r14
    call p_alloc
    mov r15, rax
    mov rdi, r15
    mov rsi, rbx
    mov rcx, r13
    rep movsb
    mov rbx, r15
    mov r12, r14
2:  mov eax, 0                           # read(0, buffer + length, capacity - length)
    xor edi, edi
    lea rsi, [rbx + r13]
    mov rdx, r12
    sub rdx, r13
    syscall
    cmp rax, -4                          # EINTR: try again
    je 2b
    test rax, rax
    jle 3f                               # end of input (or an error)
    add r13, rax
    jmp 1b
3:  # ---- answer the lines: [r14, r15) is the current line
    xor r14d, r14d
4:  cmp r14, r13
    jae 9f
    mov r15, r14
5:  cmp r15, r13
    jae 6f
    cmp BYTE PTR [rbx + r15], 10
    je 6f
    inc r15
    jmp 5b
6:  lea rbp, [rbx + r14]                 # the line starts here
    cmp r15, r14
    je 7f                                # a blank line
    movzx ecx, BYTE PTR [rbp]
    cmp ecx, 'F'
    je .Lhx_F
    cmp ecx, 'P'
    je .Lhx_P
    cmp ecx, 'Q'
    je .Lhx_Q
    cmp ecx, 'W'
    je .Lhx_W
    cmp ecx, 'M'
    je .Lhx_M
7:  lea rdi, [rip + hx_nl]               # blank or unknown: an empty line
    mov esi, 1
    call p_out_bytes
    jmp .Lhx_next
.Lhx_F:
    lea rdi, [rbp + 2]
    call hx_parse16
    mov rdi, rax
    call hx_do_float
    jmp .Lhx_next
.Lhx_P:
    # the text after "P " (a bare "P" is the empty text)
    lea rdi, [rbp + 2]
    mov rsi, r15
    sub rsi, r14
    sub rsi, 2
    jns 8f
    xor esi, esi
8:  call hx_do_parse
    jmp .Lhx_next
.Lhx_Q:
    mov r12, r15
    sub r12, r14
    sub r12, 2
    jns 10f
    xor r12d, r12d
10: shr r12, 1                           # the number of bytes
    lea rdi, [r12 + 1]
    call p_alloc
    mov QWORD PTR [rsp], rax             # the decoded bytes (kept in the frame: r13 is the input length)
    lea rdi, [rbp + 2]
    mov rsi, r12
    mov rdx, rax
    call hx_decode_hex
    mov rdi, QWORD PTR [rsp]
    mov rsi, r12
    call hx_do_parse
    jmp .Lhx_next
.Lhx_W:
    lea rdi, [rbp + 2]
    call hx_parse16
    mov r12, rax                         # a
    lea rdi, [rbp + 19]
    call hx_parse16
    mov rdi, r12
    mov rsi, rax
    call hx_do_pow
    jmp .Lhx_next
.Lhx_M:
    lea rdi, [rbp + 2]
    call hx_parse16
    mov r12, rax                         # a
    lea rdi, [rbp + 19]
    call hx_parse16
    mov rdi, r12
    mov rsi, rax
    call hx_do_fmod
.Lhx_next:
    lea r14, [r15 + 1]                   # the next line starts after the newline
    jmp 4b
9:  add rsp, 8
    pop rbp
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# Yukon dynamic ABI extension. Baseline SSE2, Linux syscalls, no external runtime.
    .equ TAG_TUPLE, 7
    .equ TAG_DICT, 8
    .equ TAG_SET, 9
    .equ TAG_RECORD, 10
    .equ TAG_FUNC, 11
    .equ TAG_SLICE, 12
    .equ GC_SHARED, 8
    .equ Y_NONPRINTABLE_COUNT, 714
    .section .bss.y_diag,"aw",@nobits
    .balign 8
p_y_site: .zero 8
p_y_at: .zero 8
p_y_sym: .zero 8
p_y_src: .zero 8
    TEXTLIT p_y_R201, "R201"
    TEXTLIT p_y_R202, "R202"
    TEXTLIT p_y_R205, "R205"
    TEXTLIT p_y_R206, "R206"
    TEXTLIT p_y_R207, "R207"
    TEXTLIT p_y_R208, "R208"
    TEXTLIT p_y_R209, "R209"
    TEXTLIT p_y_R210, "R210"
    TEXTLIT p_y_R211, "R211"
    TEXTLIT p_y_R212, "R212"
    TEXTLIT p_y_R213, "R213"
    TEXTLIT p_y_R214, "R214"
    TEXTLIT p_y_R215, "R215"
    TEXTLIT p_y_R216, "R216"
    TEXTLIT p_y_R217, "R217"
    TEXTLIT p_y_none_msg, "None used in an operation"
    TEXTLIT p_y_domain_msg, "math domain error"
    TEXTLIT p_y_type_msg, "expected an int or float"
    TEXTLIT p_y_range_msg, "number out of range"
    TEXTLIT p_y_zero_msg, "division by zero"
    TEXTLIT p_y_bool_msg, "expected bool"
    TEXTLIT p_y_depth_msg, "maximum call depth exceeded"
    TEXTLIT p_y_index_msg, "index out of range"
    TEXTLIT p_y_key_msg, "key is not in the dict"
    TEXTLIT p_y_assert_msg, "assertion failed"
    TEXTLIT p_y_input_msg, "input ran out"
    TEXTLIT p_y_empty_msg, "empty sequence"
    TEXTLIT p_y_convert_msg, "bad numeric conversion"
    TEXTLIT p_y_remove_msg, "value is not in the list"
    TEXTLIT p_y_diag_head, "{\"schema\":\"ptl.diag/2\",\"code\":"
    TEXTLIT p_y_diag_sev, ",\"sev\":\"error\",\"msg\":"
    TEXTLIT p_y_diag_at, ",\"at\":"
    TEXTLIT p_y_diag_sym, ",\"sym\":"
    TEXTLIT p_y_diag_src, ",\"src\":"
    TEXTLIT p_y_diag_end, ",\"fixes\":[]}\n"
    TEXTLIT p_y_colon, ": "
    TEXTLIT p_y_set_empty, "set()"
    TEXTLIT p_y_none, "None"

    .macro Y_FUNC name
    .section .text.\name,"ax",@progbits
\name:
    .endm
    .macro Y_FAIL name, code, msg
    Y_FUNC \name
    lea rdi, [rip + p_y_\code]
    lea rsi, [rip + p_y_\msg]
    jmp p_y_fault
    .endm
    Y_FAIL p_y_type, R206, type_msg
    Y_FAIL p_y_range, R202, range_msg
    Y_FAIL p_y_zero, R201, zero_msg
    Y_FAIL p_y_depth, R208, depth_msg
    Y_FAIL p_y_bad_index, R205, index_msg
    Y_FAIL p_y_missing, R214, key_msg
    Y_FAIL p_y_empty, R212, empty_msg
    Y_FAIL p_y_conversion, R217, convert_msg
    Y_FAIL p_y_none_fault, R215, none_msg
    Y_FAIL p_y_domain, R213, domain_msg

# sb_json(builder,text): JSON double quoting, with byte-exact Unicode and escaped controls.
    Y_FUNC sb_y_json
    mov edx, '"' + 256              # bit 8 distinguishes JSON from Python repr
    jmp sb_y_quote
# ascii(value): repr first, then escape every non-ASCII Unicode scalar. Converting the
# resulting field to str also gives !a the text precision/alignment rules in f-strings.
    Y_FUNC p_y_repr
    push rbx
    push r12
    push r13
    mov r12, rdi
    mov r13, rsi
    call sb_new
    mov rbx, rax
    mov rdi, rax
    mov rsi, r12
    mov rdx, r13
    call sb_repr
    mov rdi, rbx
    call sb_finish
    mov rdx, rax
    mov eax, TAG_TEXT
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC p_y_ascii
    push rbx
    push r12
    push r13
    push r14
    push r15
    call p_y_repr
    mov r12, rdx
    xor r13d, r13d
    call sb_new
    mov rbx, rax
.Ly_ascii_next:
    cmp r13, QWORD PTR [r12]
    jae .Ly_ascii_done
    lea rdi, [r12 + r13 + 8]
    call p_utf8_decode
    add r13, rdx
    mov r14d, eax
    cmp eax, 128
    jb .Ly_ascii_byte
    mov rdi, rbx
    mov esi, '\\'
    call sb_byte
    mov esi, 'x'
    mov r15d, 4
    cmp r14d, 256
    jb .Ly_ascii_escape
    mov esi, 'u'
    mov r15d, 12
    cmp r14d, 65536
    jb .Ly_ascii_escape
    mov esi, 'U'
    mov r15d, 28
.Ly_ascii_escape:
    mov rdi, rbx
    call sb_byte
.Ly_ascii_hex:
    mov ecx, r15d
    mov esi, r14d
    shr esi, cl
    and esi, 15
    mov rdi, rbx
    call sb_y_hex
    sub r15d, 4
    jns .Ly_ascii_hex
    jmp .Ly_ascii_next
.Ly_ascii_byte:
    mov rdi, rbx
    mov esi, r14d
    call sb_byte
    jmp .Ly_ascii_next
.Ly_ascii_done:
    mov rdi, rbx
    call sb_finish
    mov rdx, rax
    mov eax, TAG_TEXT
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
# sb_y_quote(builder,text,edx=quote) escapes the selected quote, backslash and controls.
    Y_FUNC sb_y_quote
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 16
    mov rbx, rdi
    mov r12, rsi
    mov r15d, edx
    xor r13d, r13d
    mov esi, r15d
    call sb_byte
.Ly_quote_loop:
    cmp r13, QWORD PTR [r12]
    jae .Ly_quote_end
    movzx r14d, BYTE PTR [r12 + r13 + 8]
    inc r13
    cmp r14d, 128
    jae .Ly_quote_unicode
    mov eax, r15d
    and eax, 255
    cmp r14d, eax
    je .Ly_quote_escape
    cmp r14d, '\\'
    je .Ly_quote_escape
    cmp r14d, 10
    je .Ly_quote_n
    cmp r14d, 13
    je .Ly_quote_r
    cmp r14d, 9
    je .Ly_quote_t
    cmp r14d, 32
    jb .Ly_quote_hex
    cmp r14d, 127
    je .Ly_quote_hex
.Ly_quote_byte:
    mov rdi, rbx
    mov esi, r14d
    call sb_byte
    jmp .Ly_quote_loop
.Ly_quote_unicode:
    lea rdi, [r12 + r13 + 7]
    call p_utf8_decode
    mov QWORD PTR [rsp], rdx
    add r13, rdx
    dec r13
    mov r14d, eax
    test r15d, 256
    jnz .Ly_quote_utf8
    mov edi, r14d
    call p_y_printable
    test eax, eax
    jnz .Ly_quote_utf8
    mov rdi, rbx
    mov esi, r14d
    call sb_y_scalar_escape
    jmp .Ly_quote_loop
.Ly_quote_utf8:
    mov rsi, r12
    add rsi, r13
    add rsi, 8
    sub rsi, QWORD PTR [rsp]
    mov rdx, QWORD PTR [rsp]
    mov rdi, rbx
    call sb_bytes
    jmp .Ly_quote_loop
.Ly_quote_n: mov r14d, 'n'
    jmp .Ly_quote_escape
.Ly_quote_r: mov r14d, 'r'
    jmp .Ly_quote_escape
.Ly_quote_t: mov r14d, 't'
.Ly_quote_escape:
    mov rdi, rbx
    mov esi, '\\'
    call sb_byte
    jmp .Ly_quote_byte
.Ly_quote_hex:
    mov rdi, rbx
    mov esi, '\\'
    call sb_byte
    mov rdi, rbx
    test r15d, 256
    jz .Ly_quote_x
    mov esi, 'u'
    call sb_byte
    mov rdi, rbx
    mov esi, '0'
    call sb_byte
    mov rdi, rbx
    mov esi, '0'
    call sb_byte
    jmp .Ly_quote_digits
.Ly_quote_x:
    mov esi, 'x'
    call sb_byte
.Ly_quote_digits:
    mov esi, r14d
    shr esi, 4
    call sb_y_hex
    mov rdi, rbx
    mov esi, r14d
    and esi, 15
    call sb_y_hex
    jmp .Ly_quote_loop
.Ly_quote_end:
    mov rdi, rbx
    mov esi, r15d
    call sb_byte
    add rsp, 16
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# Python repr's Unicode escapes have two, four, or eight lowercase hexadecimal digits.
    Y_FUNC sb_y_scalar_escape
    push rbx
    push r12
    push r13
    mov rbx, rdi
    mov r12d, esi
    mov esi, '\\'
    call sb_byte
    mov esi, 'x'
    mov r13d, 4
    cmp r12d, 256
    jb 1f
    mov esi, 'u'
    mov r13d, 12
    cmp r12d, 65536
    jb 1f
    mov esi, 'U'
    mov r13d, 28
1:  mov rdi, rbx
    call sb_byte
2:  mov ecx, r13d
    mov esi, r12d
    shr esi, cl
    and esi, 15
    mov rdi, rbx
    call sb_y_hex
    sub r13d, 4
    jns 2b
    pop r13
    pop r12
    pop rbx
    ret

# Same CPython 3.13 C/Z-category table as ptl_rt::fmt::NONPRINTABLE.
    Y_FUNC p_y_printable
    xor edx, edx
    mov esi, Y_NONPRINTABLE_COUNT
    lea rcx, [rip + p_y_nonprintable]
1:  cmp edx, esi
    jae 4f
    lea eax, [rdx + rsi]
    shr eax, 1
    cmp edi, DWORD PTR [rcx + rax*8]
    jb 2f
    cmp edi, DWORD PTR [rcx + rax*8 + 4]
    jbe 3f
    lea edx, [rax + 1]
    jmp 1b
2:  mov esi, eax
    jmp 1b
3:  xor eax, eax
    ret
4:  mov eax, 1
    ret
    Y_FUNC sb_y_hex
    cmp esi, 10
    jb 1f
    add esi, 'a' - 10
    jmp sb_byte
1:  add esi, '0'
    jmp sb_byte

# Faults flush stdout before emitting exactly one diagnostic on stderr.
    Y_FUNC p_y_fault
    and rsp, -16
    mov r12, rdi
    mov r13, rsi
    mov rax, QWORD PTR [rip + p_y_site]
    test rax, rax
    jz .Ly_fault_site_done
    mov rcx, QWORD PTR [rax]
    mov QWORD PTR [rip + p_y_at], rcx
    mov rcx, QWORD PTR [rax + 8]
    mov QWORD PTR [rip + p_y_src], rcx
    mov rcx, QWORD PTR [rax + 16]
    mov QWORD PTR [rip + p_y_sym], rcx
.Ly_fault_site_done:
    call p_out_flush
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    lea rsi, [rip + p_y_diag_head]
    call sb_text
    mov rdi, rbx
    mov rsi, r12
    call sb_y_json
    mov rdi, rbx
    lea rsi, [rip + p_y_diag_sev]
    call sb_text
    mov rdi, rbx
    mov rsi, r13
    call sb_y_json
    mov rsi, QWORD PTR [rip + p_y_at]
    test rsi, rsi
    jz 1f
    mov rdi, rbx
    lea rsi, [rip + p_y_diag_at]
    call sb_text
    mov rdi, rbx
    mov rsi, QWORD PTR [rip + p_y_at]
    call sb_y_json
1:  mov rsi, QWORD PTR [rip + p_y_sym]
    test rsi, rsi
    jz 2f
    mov rdi, rbx
    lea rsi, [rip + p_y_diag_sym]
    call sb_text
    mov rdi, rbx
    mov rsi, QWORD PTR [rip + p_y_sym]
    call sb_y_json
2:  mov rsi, QWORD PTR [rip + p_y_src]
    test rsi, rsi
    jz 3f
    mov rdi, rbx
    lea rsi, [rip + p_y_diag_src]
    call sb_text
    mov rdi, rbx
    mov rsi, QWORD PTR [rip + p_y_src]
    call sb_y_json
3:  mov rdi, rbx
    lea rsi, [rip + p_y_diag_end]
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov rdx, QWORD PTR [rax]
    lea rsi, [rax + 8]
    mov edi, 2
    mov eax, SYS_WRITE
    syscall
    mov edi, 1
    jmp p_exit_now
# Legacy helper faults retain their useful message; identify shared numeric errors by object.
    Y_FUNC p_fail
    mov rsi, rdi
    lea rdi, [rip + p_y_R206]
    lea rax, [rip + t_ops_div_zero]
    cmp rsi, rax
    je p_y_zero
    lea rax, [rip + t_ops_mod_zero]
    cmp rsi, rax
    je p_y_zero
    lea rax, [rip + t_msc_neg_sqrt]
    cmp rsi, rax
    je p_y_domain
    lea rax, [rip + t_lst_range_zero]
    cmp rsi, rax
    je p_y_domain
    lea rax, [rip + p_txt_too_big]
    cmp rsi, rax
    je p_y_range
    jmp p_y_fault

# Boolean guards are strict, as in the reference interpreter.
    Y_FUNC p_y_truth
    cmp rdi, TAG_TRUTH
    jne 1f
    mov eax, TAG_TRUTH
    mov rdx, rsi
    ret
1:  lea rdi, [rip + p_y_R207]
    lea rsi, [rip + p_y_bool_msg]
    jmp p_y_fault
    Y_FUNC p_y_not
    sub rsp, 8
    call p_y_truth
    xor edx, 1
    add rsp, 8
    ret

# Normalize Python bool operands to integers; reject every other nonnumeric tag.
    .macro Y_NUM
    test rdi, rdi
    jz p_y_none_fault
    test rdx, rdx
    jz p_y_none_fault
    cmp rdi, TAG_TRUTH
    jne 1f
    mov edi, TAG_INT
1:  cmp rdx, TAG_TRUTH
    jne 2f
    mov edx, TAG_INT
2:  OPS_JNOTNUM rdi, p_y_type
    OPS_JNOTNUM rdx, p_y_type
    .endm
# Validate a float result in xmm0 against original operands xmm1, xmm2. Infinity written
# explicitly may propagate; finite inputs may not create infinity. No scalar NaN is legal.
    Y_FUNC p_y_float_result
    ucomisd xmm0, xmm0
    jp p_y_range
    movq rdx, xmm0
    mov rax, rdx
    btr rax, 63
    movabs r10, 0x7ff0000000000000
    cmp rax, r10
    jne 2f
    movq rax, xmm1
    btr rax, 63
    cmp rax, r10
    je 2f
    movq rax, xmm2
    btr rax, 63
    cmp rax, r10
    jne p_y_range
2:  mov eax, TAG_FLOAT
    ret

    .macro Y_ARITH name, instr, floatinstr, legacy
    Y_FUNC \name
    cmp rdi, TAG_TEXT
    je \legacy
    cmp rdx, TAG_TEXT
    je \legacy
    cmp rdi, TAG_LIST
    je \legacy
    cmp rdi, TAG_SET
    jne 9f
    mov r10d, 2
    jmp p_y_set_bin
9:  Y_NUM
    cmp rdi, TAG_INT
    jne 1f
    cmp rdx, TAG_INT
    jne 1f
    mov rax, rsi
    \instr rax, rcx
    jo p_y_range
    mov rdx, rax
    mov eax, TAG_INT
    ret
1:  OPS_DOUBLE xmm1, rdi, rsi
    OPS_DOUBLE xmm2, rdx, rcx
    movapd xmm0, xmm1
    \floatinstr xmm0, xmm2
    jmp p_y_float_result
    .endm
    Y_ARITH p_y_add_numeric, add, addsd, p_add
    Y_ARITH p_y_sub, sub, subsd, p_sub
    Y_ARITH p_y_mul_numeric, imul, mulsd, p_mul
    Y_FUNC p_y_div
    Y_NUM
    OPS_DOUBLE xmm1, rdi, rsi
    OPS_DOUBLE xmm2, rdx, rcx
    xorpd xmm0, xmm0
    ucomisd xmm2, xmm0
    je p_y_zero
    movapd xmm0, xmm1
    divsd xmm0, xmm2
    jmp p_y_float_result

# Integer divmod returns quotient in rdx, remainder in rcx. MIN/-1 is R202 for both ops.
    Y_FUNC p_y_int_divmod
    test rcx, rcx
    jz p_y_zero
    cmp rcx, -1
    jne 1f
    mov rax, rsi
    neg rax
    jo p_y_range
1:  mov r8, rcx
    mov rax, rsi
    cqo
    idiv r8
    test rdx, rdx
    jz 2f
    mov r9, rdx
    xor r9, r8
    jns 2f
    dec rax
    add rdx, r8
2:  mov rcx, rdx
    mov rdx, rax
    mov eax, TAG_INT
    ret
# Floating divmod follows CPython: fmod first, repair remainder sign, then floor the quotient
# with the division-rounding correction. SSE2 floor is implemented via the x87 control word.
    Y_FUNC p_y_float_divmod
    push rbx
    sub rsp, 48
    OPS_DOUBLE xmm0, rdi, rsi
    OPS_DOUBLE xmm1, rdx, rcx
    xorpd xmm2, xmm2
    ucomisd xmm1, xmm2
    je p_y_zero
    movq rax, xmm0
    btr rax, 63
    movabs r10, 0x7ff0000000000000
    cmp rax, r10
    jae p_y_range
    movq rax, xmm1
    btr rax, 63
    cmp rax, r10
    je .Ly_divmod_infinite_divisor
    movsd QWORD PTR [rsp], xmm0
    movsd QWORD PTR [rsp + 8], xmm1
    movq rdi, xmm0
    movq rsi, xmm1
    call p_fmodf
    movq xmm2, rax
    movsd xmm0, QWORD PTR [rsp]
    movsd xmm1, QWORD PTR [rsp + 8]
    subsd xmm0, xmm2
    divsd xmm0, xmm1
    xorpd xmm3, xmm3
    ucomisd xmm2, xmm3
    je .Ly_fmod_zero
    movq rax, xmm2
    movq rcx, xmm1
    xor rax, rcx
    jns .Ly_fmod_floor
    addsd xmm2, xmm1
    movabs rax, 0x3ff0000000000000
    movq xmm3, rax
    subsd xmm0, xmm3
    jmp .Ly_fmod_floor
.Ly_fmod_zero:
    movq rax, xmm1
    movabs rcx, 0x8000000000000000
    and rax, rcx
    movq xmm2, rax
.Ly_fmod_floor:
    movq rax, xmm0
    btr rax, 63
    movabs rcx, 0x7ff0000000000000
    cmp rax, rcx
    jae p_y_range
    test rax, rax
    jnz 9f
    movsd xmm0, QWORD PTR [rsp]
    divsd xmm0, QWORD PTR [rsp + 8]
    movq rax, xmm0
    movabs rcx, 0x8000000000000000
    and rax, rcx
    movq xmm0, rax
9:  movsd QWORD PTR [rsp + 16], xmm2
    movsd QWORD PTR [rsp + 24], xmm0
    fnstcw WORD PTR [rsp + 32]
    mov ax, WORD PTR [rsp + 32]
    and ax, 0xf3ff
    or ax, 0x400
    mov WORD PTR [rsp + 34], ax
    fldcw WORD PTR [rsp + 34]
    fld QWORD PTR [rsp + 24]
    frndint
    fstp QWORD PTR [rsp + 40]
    fldcw WORD PTR [rsp + 32]
    movsd xmm3, QWORD PTR [rsp + 40]
    subsd xmm0, xmm3
    movabs rax, 0x3fe0000000000000
    movq xmm4, rax
    ucomisd xmm0, xmm4
    jbe 1f
    movabs rax, 0x3ff0000000000000
    movq xmm4, rax
    addsd xmm3, xmm4
1:  movq rdx, xmm3
    mov rcx, QWORD PTR [rsp + 16]
    mov eax, TAG_FLOAT
    add rsp, 48
    pop rbx
    ret
# Finite a modulo explicit infinity follows R3's documented Python divmod repair.
.Ly_divmod_infinite_divisor:
    movq rdx, xmm0
    movq rcx, xmm1
    mov rax, rdx
    xor rax, rcx
    movabs r10, 0x8000000000000000
    and rax, r10
    test rax, rax
    jz 1f
    mov rax, rdx
    btr rax, 63
    test rax, rax
    jz 1f
    movabs rdx, 0xbff0000000000000
    jmp 2f
1:  mov rcx, rdx
    mov rax, rdx
    movq rdx, xmm1
    xor rdx, rax
    and rdx, r10
2:  mov eax, TAG_FLOAT
    add rsp, 48
    pop rbx
    ret
    Y_FUNC p_y_floor_div
    Y_NUM
    cmp rdi, TAG_INT
    jne p_y_float_divmod
    cmp rdx, TAG_INT
    jne p_y_float_divmod
    jmp p_y_int_divmod
    Y_FUNC p_y_mod
    Y_NUM
    sub rsp, 8
    cmp rdi, TAG_INT
    jne 1f
    cmp rdx, TAG_INT
    jne 1f
    call p_y_int_divmod
    jmp 2f
1:  call p_y_float_divmod
2:  mov rdx, rcx
    add rsp, 8
    ret

    Y_FUNC p_y_pow
    Y_NUM
    cmp rdi, TAG_INT
    jne .Ly_pow_float
    cmp rdx, TAG_INT
    jne .Ly_pow_float
    test rcx, rcx
    js .Ly_pow_float
    mov rdx, 1
    test rcx, rcx
    jz .Ly_pow_done
.Ly_pow_loop:
    test cl, 1
    jz 1f
    imul rdx, rsi
    jo p_y_range
1:  shr rcx, 1
    jz .Ly_pow_done
    imul rsi, rsi
    jo p_y_range
    jmp .Ly_pow_loop
.Ly_pow_done:
    mov eax, TAG_INT
    ret
.Ly_pow_float:
    push rbx
    sub rsp, 16
    OPS_DOUBLE xmm1, rdi, rsi
    OPS_DOUBLE xmm2, rdx, rcx
    movsd QWORD PTR [rsp], xmm1
    movsd QWORD PTR [rsp + 8], xmm2
    xorpd xmm0, xmm0
    ucomisd xmm1, xmm0
    jne 1f
    ucomisd xmm2, xmm0
    jb p_y_zero
1:  movq rdi, xmm1
    movq rsi, xmm2
    call p_powf
    movq xmm0, rax
    movsd xmm1, QWORD PTR [rsp]
    movsd xmm2, QWORD PTR [rsp + 8]
    call p_y_float_result
    add rsp, 16
    pop rbx
    ret
    Y_FUNC p_y_neg
    test rdi, rdi
    jz p_y_none_fault
    cmp rdi, TAG_TRUTH
    jne 1f
    mov edi, TAG_INT
1:  cmp rdi, TAG_INT
    jne 2f
    mov rdx, rsi
    neg rdx
    jo p_y_range
    mov eax, TAG_INT
    ret
2:  cmp rdi, TAG_FLOAT
    jne p_y_type
    mov rdx, rsi
    btc rdx, 63
    mov eax, TAG_FLOAT
    ret
    Y_FUNC p_y_pos
    test rdi, rdi
    jz p_y_none_fault
    cmp rdi, TAG_TRUTH
    jne 1f
    mov edi, TAG_INT
1:  OPS_JNOTNUM rdi, p_y_type
    mov rax, rdi
    mov rdx, rsi
    ret
    Y_FUNC p_y_invert
    cmp rdi, TAG_TRUTH
    jne 1f
    mov edi, TAG_INT
1:  cmp rdi, TAG_INT
    jne p_y_type
    mov rdx, rsi
    not rdx
    mov eax, TAG_INT
    ret
    .macro Y_BIT name, instr
    Y_FUNC \name
    cmp rdi, TAG_SET
    jne 9f
    .ifc \name,p_y_and
    mov r10d, 1
    .endif
    .ifc \name,p_y_or
    xor r10d, r10d
    .endif
    .ifc \name,p_y_xor
    mov r10d, 3
    .endif
    jmp p_y_set_bin
9:  Y_NUM
    cmp rdi, TAG_INT
    jne p_y_type
    cmp rdx, TAG_INT
    jne p_y_type
    mov rdx, rsi
    \instr rdx, rcx
    mov eax, TAG_INT
    ret
    .endm
    Y_BIT p_y_and, and
    Y_BIT p_y_or, or
    Y_BIT p_y_xor, xor
    Y_FUNC p_y_shl
    Y_NUM
    cmp rdi, TAG_INT
    jne p_y_type
    cmp rdx, TAG_INT
    jne p_y_type
    test rcx, rcx
    js p_y_range
    test rsi, rsi
    jz 2f
    cmp rcx, 64
    jae p_y_range
    mov rdx, rsi
    shl rdx, cl
    mov rax, rdx
    sar rax, cl
    cmp rax, rsi
    jne p_y_range
    mov eax, TAG_INT
    ret
2:  xor edx, edx
    mov eax, TAG_INT
    ret
    Y_FUNC p_y_shr
    Y_NUM
    cmp rdi, TAG_INT
    jne p_y_type
    cmp rdx, TAG_INT
    jne p_y_type
    test rcx, rcx
    js p_y_range
    cmp rcx, 63
    jbe 1f
    mov ecx, 63
1:  mov rdx, rsi
    sar rdx, cl
    mov eax, TAG_INT
    ret

# Assignment shares the object, and mutation copies only if a previous value still sees it.
# GC_SHARED is conservative: it may cause an extra copy after the other value dies, never aliasing.
    Y_FUNC p_y_share
    mov rax, rdi
    mov rdx, rsi
    cmp rdi, TAG_LIST
    je 1f
    cmp rdi, TAG_TUPLE
    jb 2f
    cmp rdi, TAG_RECORD
    ja 2f
1:  or QWORD PTR [rsi - 8], GC_SHARED
2:  ret
    Y_FUNC p_y_unique
    mov rax, rdi
    mov rdx, rsi
    cmp rdi, TAG_LIST
    je 1f
    cmp rdi, TAG_TUPLE
    jb 4f
    cmp rdi, TAG_RECORD
    ja 4f
1:  test QWORD PTR [rsi - 8], GC_SHARED
    jz 4f
    push rbx
    push r12
    push r13
    mov rbx, rdi
    mov r12, rsi
    mov rdi, rsi
    call p_list_copy
    mov r13, rax
    # All pointer children of the shallow copy become shared too.
    xor ecx, ecx
2:  cmp rcx, QWORD PTR [r13]
    jae 3f
    push rcx
    sub rsp, 8
    mov rax, QWORD PTR [r13 + 16]
    shl rcx, 4
    mov rdi, QWORD PTR [rax + rcx]
    mov rsi, QWORD PTR [rax + rcx + 8]
    call p_y_share
    add rsp, 8
    pop rcx
    inc rcx
    jmp 2b
3:  cmp rbx, TAG_RECORD
    jne 5f
    # Record name occupies an extra qword after the list descriptor.
    mov rdi, 32
    call p_alloc
    mov rdx, QWORD PTR [r13]
    mov QWORD PTR [rax], rdx
    mov rdx, QWORD PTR [r13 + 8]
    mov QWORD PTR [rax + 8], rdx
    mov rdx, QWORD PTR [r13 + 16]
    mov QWORD PTR [rax + 16], rdx
    mov rdx, QWORD PTR [r12 + 24]
    mov QWORD PTR [rax + 24], rdx
    mov r13, rax
5:  mov rdx, r13
    mov rax, rbx
    pop r13
    pop r12
    pop rbx
4:  ret

# Dicts and records store alternating key/value entries in insertion order. Linear lookup
# supplies correct semantics for small maps; a hash index can be added without ABI changes.
# p_y_lookup(dict,keytag,keypayload) -> rax = entry's key index, or -1.
    Y_FUNC p_y_lookup
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov rdi, r13
    mov rsi, r14
    call p_y_hashable
    xor ebx, ebx
1:  cmp rbx, QWORD PTR [r12]
    jae 3f
    mov r15, rbx
    shl r15, 4
    add r15, QWORD PTR [r12 + 16]
    mov rdi, QWORD PTR [r15]
    mov rsi, QWORD PTR [r15 + 8]
    mov rdx, r13
    mov rcx, r14
    call p_y_equal
    test eax, eax
    jnz 2f
    add rbx, 2
    jmp 1b
2:  mov rax, rbx
    jmp 4f
3:  mov rax, -1
4:  pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC p_y_dict_from
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi
    mov r13, rsi
    mov rdi, rsi
    call p_list_new
    mov rbx, rax
    xor r14d, r14d
1:  cmp r14, r13
    jae 2f
    mov r15, r14
    shl r15, 4
    add r15, r12
    mov edi, TAG_DICT
    mov rsi, rbx
    mov rdx, QWORD PTR [r15]
    mov rcx, QWORD PTR [r15 + 8]
    mov r8, QWORD PTR [r15 + 16]
    mov r9, QWORD PTR [r15 + 24]
    call p_y_set_index
    add r14, 2
    jmp 1b
2:  mov rdx, rbx
    mov eax, TAG_DICT
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC p_y_record_from
    push rbx
    push r12
    sub rsp, 8
    mov r12, rdx
    call p_y_dict_from
    mov rbx, rdx
    mov edi, 32
    call p_alloc
    mov rdx, QWORD PTR [rbx]
    mov QWORD PTR [rax], rdx
    mov rdx, QWORD PTR [rbx + 8]
    mov QWORD PTR [rax + 8], rdx
    mov rdx, QWORD PTR [rbx + 16]
    mov QWORD PTR [rax + 16], rdx
    mov QWORD PTR [rax + 24], r12
    mov rdx, rax
    mov eax, TAG_RECORD
    add rsp, 8
    pop r12
    pop rbx
    ret
    Y_FUNC p_y_index
    cmp rdx, TAG_SLICE
    je p_y_slice
    cmp rdi, TAG_DICT
    je .Ly_index_dict
    cmp rdi, TAG_RECORD
    je .Ly_index_dict
    cmp rdi, TAG_TUPLE
    jne p_index
    mov edi, TAG_LIST
    jmp p_index
.Ly_index_dict:
    push rbx
    mov rbx, rsi
    mov rdi, rsi
    mov rsi, rdx
    mov rdx, rcx
    call p_y_lookup
    cmp rax, -1
    je p_y_missing
    inc rax
    shl rax, 4
    add rax, QWORD PTR [rbx + 16]
    mov rdx, QWORD PTR [rax + 8]
    mov rax, QWORD PTR [rax]
    pop rbx
    ret
    Y_FUNC p_y_set_index
    cmp rdi, TAG_DICT
    je .Ly_set_dict
    cmp rdi, TAG_RECORD
    je .Ly_set_dict
    cmp rdx, TAG_SLICE
    je p_y_slice_set
    cmp rdi, TAG_LIST
    jne p_set_index
    cmp r8, TAG_TEXT
    je 8f
    cmp r8, TAG_LIST
    je 8f
    cmp r8, TAG_TUPLE
    jb p_set_index
8:  mov rax, QWORD PTR [rsi + 16]
    and QWORD PTR [rax - 8], -3
    jmp p_set_index
.Ly_set_dict:
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov rbx, rsi
    mov r12, rdx
    mov r13, rcx
    mov r14, r8
    mov r15, r9
    mov rdi, rbx
    mov rsi, r12
    mov rdx, r13
    call p_y_lookup
    cmp rax, -1
    jne 1f
    mov rdi, rbx
    mov rsi, r12
    mov rdx, r13
    call p_list_push
    mov rdi, rbx
    mov rsi, r14
    mov rdx, r15
    call p_list_push
    jmp 2f
1:  mov rcx, QWORD PTR [rbx + 16]
    and QWORD PTR [rcx - 8], -3
    inc rax
    shl rax, 4
    add rax, rcx
    mov QWORD PTR [rax], r14
    mov QWORD PTR [rax + 8], r15
2:  xor eax, eax
    xor edx, edx
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# Equality recurses through immutable and mutable containers alike.
    Y_FUNC p_y_equal
    cmp rdi, TAG_TRUTH
    jne 1f
    mov edi, TAG_INT
1:  cmp rdx, TAG_TRUTH
    jne 2f
    mov edx, TAG_INT
2:  cmp rdi, TAG_INT
    jne 7f
    cmp rdx, TAG_FLOAT
    je .Ly_equal_int_float
7:  cmp rdi, TAG_FLOAT
    jne 8f
    cmp rdx, TAG_INT
    je .Ly_equal_float_int
8:  cmp rdi, TAG_FUNC
    jne 9f
    cmp rdx, TAG_FUNC
    jne .Ly_equal_no
    cmp rsi, rcx
    je .Ly_equal_yes
    jmp .Ly_equal_no
9:  cmp rdi, TAG_LIST
    je .Ly_equal_seq
    cmp rdi, TAG_TUPLE
    jb ops_values_equal
    cmp rdi, TAG_RECORD
    ja ops_values_equal
.Ly_equal_seq:
    cmp rdi, rdx
    jne .Ly_equal_no
    cmp rsi, rcx
    je .Ly_equal_yes
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, rsi
    mov r13, rcx
    mov r14, rdi
    mov rax, QWORD PTR [r12]
    cmp rax, QWORD PTR [r13]
    jne .Ly_equal_pop_no
    cmp r14, TAG_RECORD
    jne 3f
    mov rdi, QWORD PTR [r12 + 24]
    mov rsi, QWORD PTR [r13 + 24]
    call p_text_eq
    test eax, eax
    jz .Ly_equal_pop_no
3:  xor ebx, ebx
.Ly_equal_loop:
    cmp rbx, QWORD PTR [r12]
    jae .Ly_equal_pop_yes
    mov r15, rbx
    shl r15, 4
    add r15, QWORD PTR [r12 + 16]
    cmp r14, TAG_DICT
    je .Ly_equal_dict
    cmp r14, TAG_SET
    je .Ly_equal_set
    mov rax, rbx
    shl rax, 4
    add rax, QWORD PTR [r13 + 16]
    mov rdi, QWORD PTR [r15]
    mov rsi, QWORD PTR [r15 + 8]
    mov rdx, QWORD PTR [rax]
    mov rcx, QWORD PTR [rax + 8]
    call p_y_equal
    test eax, eax
    jz .Ly_equal_pop_no
    inc rbx
    jmp .Ly_equal_loop
.Ly_equal_dict:
    mov rdi, r13
    mov rsi, QWORD PTR [r15]
    mov rdx, QWORD PTR [r15 + 8]
    call p_y_lookup
    cmp rax, -1
    je .Ly_equal_pop_no
    inc rax
    shl rax, 4
    add rax, QWORD PTR [r13 + 16]
    mov rdi, QWORD PTR [r15 + 16]
    mov rsi, QWORD PTR [r15 + 24]
    mov rdx, QWORD PTR [rax]
    mov rcx, QWORD PTR [rax + 8]
    call p_y_equal
    test eax, eax
    jz .Ly_equal_pop_no
    add rbx, 2
    jmp .Ly_equal_loop
.Ly_equal_set:
    mov rdi, QWORD PTR [r15]
    mov rsi, QWORD PTR [r15 + 8]
    mov edx, TAG_SET
    mov rcx, r13
    call p_y_in
    test edx, edx
    jz .Ly_equal_pop_no
    inc rbx
    jmp .Ly_equal_loop
.Ly_equal_pop_yes: mov eax, 1
    jmp .Ly_equal_pop
.Ly_equal_pop_no: xor eax, eax
.Ly_equal_pop:
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
.Ly_equal_yes: mov eax, 1
    ret
.Ly_equal_no: xor eax, eax
    ret
.Ly_equal_int_float:
    mov rdi, rsi
    mov rsi, rcx
    jmp .Ly_equal_mixed
.Ly_equal_float_int:
    mov rdi, rcx
.Ly_equal_mixed:
    sub rsp, 8
    call p_y_int_float_order
    test eax, eax
    sete al
    movzx eax, al
    add rsp, 8
    ret
    Y_FUNC p_y_eq
    sub rsp, 8
    call p_y_equal
    mov edx, eax
    mov eax, TAG_TRUTH
    add rsp, 8
    ret
    Y_FUNC p_y_ne
    sub rsp, 8
    call p_y_eq
    xor edx, 1
    add rsp, 8
    ret
    Y_FUNC p_y_in
    cmp rdx, TAG_DICT
    jne 1f
    mov rdx, rsi
    mov rsi, rdi
    mov rdi, rcx
    sub rsp, 8
    call p_y_lookup
    cmp rax, -1
    setne dl
    movzx edx, dl
    mov eax, TAG_TRUTH
    add rsp, 8
    ret
1:  cmp rdx, TAG_LIST
    je 2f
    cmp rdx, TAG_TUPLE
    je 2f
    cmp rdx, TAG_SET
    jne p_in
2:  push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi
    mov r13, rsi
    mov r14, rcx
    xor r15d, r15d
3:  cmp r15, QWORD PTR [r14]
    jae 5f
    mov rbx, r15
    shl rbx, 4
    add rbx, QWORD PTR [r14 + 16]
    mov rdi, r12
    mov rsi, r13
    mov rdx, QWORD PTR [rbx]
    mov rcx, QWORD PTR [rbx + 8]
    call p_y_equal
    test eax, eax
    jnz 4f
    inc r15
    jmp 3b
4:  mov edx, 1
    jmp 6f
5:  xor edx, edx
6:  mov eax, TAG_TRUTH
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC p_y_not_in
    sub rsp, 8
    call p_y_in
    xor edx, 1
    add rsp, 8
    ret

# Python representation: str leaves strings bare; containers always recurse with repr.
    Y_FUNC sb_value
    cmp rsi, TAG_TEXT
    jne sb_repr
    mov rsi, rdx
    jmp sb_text
    Y_FUNC sb_repr
    cmp rsi, TAG_TEXT
    jne .Ly_repr_other
    mov rsi, rdx
    mov edx, '\''
    xor ecx, ecx
    xor r8d, r8d
    xor r9d, r9d
1:  cmp rcx, QWORD PTR [rsi]
    jae 2f
    cmp BYTE PTR [rsi + rcx + 8], '\''
    sete al
    or r8b, al
    cmp BYTE PTR [rsi + rcx + 8], '"'
    sete al
    or r9b, al
    inc rcx
    jmp 1b
2:  test r8d, r8d
    jz 3f
    test r9d, r9d
    jnz 3f
    mov edx, '"'
3:  jmp sb_y_quote
.Ly_repr_other:
    cmp rsi, TAG_NOTHING
    jne 1f
    lea rsi, [rip + p_y_none]
    jmp sb_text
1:  cmp rsi, TAG_LIST
    je .Ly_repr_collection
    cmp rsi, TAG_TUPLE
    jb sb_legacy_value
    cmp rsi, TAG_RECORD
    ja sb_legacy_value
.Ly_repr_collection:
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov rbx, rdi
    mov r12, rdx
    mov r13, rsi
    xor r14d, r14d
    mov esi, '['
    cmp r13, TAG_LIST
    je .Ly_repr_open
    mov esi, '('
    cmp r13, TAG_TUPLE
    je .Ly_repr_open
    cmp r13, TAG_RECORD
    je .Ly_repr_record
    mov esi, '{'
    cmp r13, TAG_SET
    jne .Ly_repr_open
    cmp QWORD PTR [r12], 0
    jne .Ly_repr_open
    mov rdi, rbx
    lea rsi, [rip + p_y_set_empty]
    call sb_text
    jmp .Ly_repr_pop
.Ly_repr_record:
    mov rdi, rbx
    mov rsi, QWORD PTR [r12 + 24]
    call sb_text
    mov esi, '('
.Ly_repr_open:
    mov rdi, rbx
    call sb_byte
.Ly_repr_loop:
    cmp r14, QWORD PTR [r12]
    jae .Ly_repr_close
    test r14, r14
    jz 1f
    mov rdi, rbx
    lea rsi, [rip + p_txt_comma_sp]
    call sb_text
1:  mov r15, r14
    shl r15, 4
    add r15, QWORD PTR [r12 + 16]
    mov rdi, rbx
    mov rsi, QWORD PTR [r15]
    mov rdx, QWORD PTR [r15 + 8]
    cmp r13, TAG_RECORD
    jne 2f
    call sb_value
    mov rdi, rbx
    mov esi, '='
    call sb_byte
    jmp 3f
2:  call sb_repr
    cmp r13, TAG_DICT
    jne 4f
    mov rdi, rbx
    lea rsi, [rip + p_y_colon]
    call sb_text
3:  mov rdi, rbx
    mov rsi, QWORD PTR [r15 + 16]
    mov rdx, QWORD PTR [r15 + 24]
    call sb_repr
    inc r14
4:  inc r14
    jmp .Ly_repr_loop
.Ly_repr_close:
    cmp r13, TAG_TUPLE
    jne 1f
    cmp QWORD PTR [r12], 1
    jne 1f
    mov rdi, rbx
    mov esi, ','
    call sb_byte
1:  mov esi, ']'
    cmp r13, TAG_LIST
    je 2f
    mov esi, ')'
    cmp r13, TAG_TUPLE
    je 2f
    cmp r13, TAG_RECORD
    je 2f
    mov esi, '}'
2:  mov rdi, rbx
    call sb_byte
.Ly_repr_pop:
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# p_y_print(values,n,sep,end): Python print with distinct separator and terminator.
    Y_FUNC p_y_print
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    call sb_new
    mov rbx, rax
    xor ecx, ecx
1:  cmp rcx, r13
    jae 3f
    push rcx
    sub rsp, 8
    test rcx, rcx
    jz 2f
    mov rdi, rbx
    mov rsi, r14
    call sb_text
2:  mov rcx, QWORD PTR [rsp + 8]
    shl rcx, 4
    mov rdi, rbx
    mov rsi, QWORD PTR [r12 + rcx]
    mov rdx, QWORD PTR [r12 + rcx + 8]
    call sb_value
    add rsp, 8
    pop rcx
    inc rcx
    jmp 1b
3:  mov rdi, rbx
    mov rsi, r15
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov rdi, rax
    call p_out_text
    xor eax, eax
    xor edx, edx
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

    Y_FUNC bi_y_len
    mov rax, QWORD PTR [rdi]
    mov rdx, QWORD PTR [rdi + 8]
    cmp rax, TAG_DICT
    je 1f
    cmp rax, TAG_TUPLE
    je 2f
    cmp rax, TAG_SET
    je 2f
    jmp bi_length
1:  mov rdx, QWORD PTR [rdx]
    shr rdx, 1
    mov eax, TAG_INT
    ret
2:  mov rdx, QWORD PTR [rdx]
    mov eax, TAG_INT
    ret
    Y_FUNC bi_y_range
    cmp rsi, 1
    jne bi_range
    push rbp
    mov rbp, rsp
    sub rsp, 32
    mov QWORD PTR [rsp], TAG_INT
    mov QWORD PTR [rsp + 8], 0
    mov rax, QWORD PTR [rdi]
    mov QWORD PTR [rsp + 16], rax
    mov rax, QWORD PTR [rdi + 8]
    mov QWORD PTR [rsp + 24], rax
    mov rdi, rsp
    mov esi, 2
    call bi_range
    leave
    ret
    Y_FUNC bi_y_str
    test rsi, rsi
    jnz bi_text
    mov eax, TAG_TEXT
    lea rdx, [rip + p_txt_empty]
    ret
    Y_FUNC bi_y_repr
    push rbx
    push r12
    sub rsp, 8
    mov r12, rdi
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    mov rsi, QWORD PTR [r12]
    mov rdx, QWORD PTR [r12 + 8]
    call sb_repr
    mov rdi, rbx
    call sb_finish
    mov rdx, rax
    mov eax, TAG_TEXT
    add rsp, 8
    pop r12
    pop rbx
    ret
    Y_FUNC bi_y_round
    cmp rsi, 1
    je 8f
    cmp QWORD PTR [rdi + 16], TAG_NOTHING
    jne p_y_round_digits
8:  cmp QWORD PTR [rdi], TAG_TRUTH
    je 4f
    cmp QWORD PTR [rdi], TAG_INT
    je 4f
    cmp QWORD PTR [rdi], TAG_FLOAT
    jne p_y_type
    mov rax, QWORD PTR [rdi + 8]
    movq xmm0, rax
    movabs rcx, 0x4330000000000000
    btr rax, 63
    cmp rax, rcx
    jae 3f
    cvttsd2si rdx, xmm0
    cvtsi2sd xmm1, rdx
    subsd xmm0, xmm1
    movq rax, xmm0
    btr rax, 63
    movabs rcx, 0x3fe0000000000000
    cmp rax, rcx
    jb 2f
    ja 1f
    test dl, 1
    jz 2f
1:  movq rax, xmm0
    test rax, rax
    js 5f
    inc rdx
    jmp 2f
5:  dec rdx
2:  mov eax, TAG_INT
    ret
3:  mov rdi, QWORD PTR [rdi + 8]
    jmp msc_f2i
4:  mov rax, QWORD PTR [rdi]
    mov rdx, QWORD PTR [rdi + 8]
    ret
    Y_FUNC bi_y_pow
    cmp rsi, 3
    jb 1f
    cmp QWORD PTR [rdi + 32], TAG_NOTHING
    jne p_y_modpow
1:
    mov rcx, QWORD PTR [rdi + 24]
    mov rdx, QWORD PTR [rdi + 16]
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    jmp p_y_pow

# Exact signed-i64 modular powers. Unsigned 128-bit mul/div avoids intermediate overflow;
# modular Euclid keeps inverse coefficients in [0, abs(modulus)), including abs(MIN).
    Y_FUNC p_y_modpow
    mov rax, QWORD PTR [rdi]
    cmp rax, TAG_TRUTH
    je 1f
    cmp rax, TAG_INT
    jne p_y_type
1:  mov rax, QWORD PTR [rdi + 16]
    cmp rax, TAG_TRUTH
    je 2f
    cmp rax, TAG_INT
    jne p_y_type
2:  mov rax, QWORD PTR [rdi + 32]
    cmp rax, TAG_TRUTH
    je 3f
    cmp rax, TAG_INT
    jne p_y_type
3:  push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 32
    mov rbx, QWORD PTR [rdi + 40]
    test rbx, rbx
    jz p_y_domain
    mov QWORD PTR [rsp], rbx
    jns 4f
    neg rbx
4:  mov r13, QWORD PTR [rdi + 24]
    mov rax, QWORD PTR [rdi + 8]
    mov rcx, rax
    test rax, rax
    jns 5f
    neg rax
5:  xor edx, edx
    div rbx
    mov r12, rdx
    test rcx, rcx
    jns 6f
    test r12, r12
    jz 6f
    neg r12
    add r12, rbx
6:  test r13, r13
    jns .Ly_modpow_begin
    neg r13
    mov r14, rbx                     # r
    mov r15, r12                     # new r
    mov QWORD PTR [rsp + 8], 0       # t, modulo abs(m)
    mov QWORD PTR [rsp + 16], 1      # new t
.Ly_modpow_inverse:
    test r15, r15
    jz .Ly_modpow_inverse_done
    mov rax, r14
    xor edx, edx
    div r15
    mov r14, r15
    mov r15, rdx
    mul QWORD PTR [rsp + 16]
    div rbx                         # remainder = q * new t mod abs(m)
    mov rax, QWORD PTR [rsp + 8]
    sub rax, rdx
    jnc 7f
    add rax, rbx
7:  mov rcx, QWORD PTR [rsp + 16]
    mov QWORD PTR [rsp + 8], rcx
    mov QWORD PTR [rsp + 16], rax
    jmp .Ly_modpow_inverse
.Ly_modpow_inverse_done:
    cmp r14, 1
    jne p_y_domain
    mov r12, QWORD PTR [rsp + 8]
.Ly_modpow_begin:
    mov eax, 1
    xor edx, edx
    div rbx
    mov r14, rdx
.Ly_modpow_loop:
    test r13, r13
    jz .Ly_modpow_done
    test r13b, 1
    jz 8f
    mov rax, r14
    mul r12
    div rbx
    mov r14, rdx
8:  shr r13, 1
    jz .Ly_modpow_done
    mov rax, r12
    mul r12
    div rbx
    mov r12, rdx
    jmp .Ly_modpow_loop
.Ly_modpow_done:
    mov rdx, r14
    cmp QWORD PTR [rsp], 0
    jge 9f
    test rdx, rdx
    jz 9f
    sub rdx, rbx
9:  mov eax, TAG_INT
    add rsp, 32
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC bi_y_divmod
    push rbx
    sub rsp, 32
    mov rcx, QWORD PTR [rdi + 24]
    mov rdx, QWORD PTR [rdi + 16]
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    Y_NUM
    cmp rdi, TAG_INT
    jne 1f
    cmp rdx, TAG_INT
    jne 1f
    call p_y_int_divmod
    jmp 2f
1:  call p_y_float_divmod
2:  mov QWORD PTR [rsp], rax
    mov QWORD PTR [rsp + 8], rdx
    mov QWORD PTR [rsp + 16], rax
    mov QWORD PTR [rsp + 24], rcx
    mov rdi, rsp
    mov esi, 2
    call p_list_from
    mov eax, TAG_TUPLE
    add rsp, 32
    pop rbx
    ret

    Y_FUNC p_y_items
    cmp rdi, TAG_DICT
    jne 1f
    push rbx
    sub rsp, 16
    mov QWORD PTR [rsp], rdi
    mov QWORD PTR [rsp + 8], rsi
    mov rdi, rsp
    call bi_y_keys
    add rsp, 16
    pop rbx
    ret
1:  cmp rdi, TAG_TUPLE
    je 2f
    cmp rdi, TAG_SET
    jne 3f
2:  mov edi, TAG_LIST
3:  sub rsp, 8
    call p_items
    mov rdx, rax
    mov eax, TAG_LIST
    add rsp, 8
    ret
    Y_FUNC bi_y_list
    test rsi, rsi
    jz 1f
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    jmp p_y_items
1:  sub rsp, 8
    xor edi, edi
    call p_list_new
    mov rdx, rax
    mov eax, TAG_LIST
    add rsp, 8
    ret
    Y_FUNC bi_y_tuple
    sub rsp, 8
    call bi_y_list
    mov eax, TAG_TUPLE
    add rsp, 8
    ret
    Y_FUNC bi_y_set
    sub rsp, 8
    call bi_y_list
    mov rdi, rax
    mov rsi, rdx
    call p_y_set_from
    add rsp, 8
    ret
    Y_FUNC bi_y_dict
    test rsi, rsi
    jz 1f
    cmp QWORD PTR [rdi], TAG_DICT
    je bi_y_copy
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    call p_y_items
    mov r12, rdx
    xor edi, edi
    call p_list_new
    mov rbx, rax
    xor r13d, r13d
2:  cmp r13, QWORD PTR [r12]
    jae 3f
    mov rax, r13
    shl rax, 4
    add rax, QWORD PTR [r12 + 16]
    cmp QWORD PTR [rax], TAG_TUPLE
    je 4f
    cmp QWORD PTR [rax], TAG_LIST
    jne p_y_type
4:  mov rax, QWORD PTR [rax + 8]
    cmp QWORD PTR [rax], 2
    jne p_y_type
    mov rax, QWORD PTR [rax + 16]
    mov r8, QWORD PTR [rax + 16]
    mov r9, QWORD PTR [rax + 24]
    mov rdx, QWORD PTR [rax]
    mov rcx, QWORD PTR [rax + 8]
    mov edi, TAG_DICT
    mov rsi, rbx
    call p_y_set_index
    inc r13
    jmp 2b
3:  mov rdx, rbx
    mov eax, TAG_DICT
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
1:  sub rsp, 8
    xor edi, edi
    call p_list_new
    mov rdx, rax
    mov eax, TAG_DICT
    add rsp, 8
    ret
    Y_FUNC p_y_set_from
    push rbx
    push r12
    push r13
    mov r12, rsi
    xor edi, edi
    call p_list_new
    mov rbx, rax
    xor r13d, r13d
1:  cmp r13, QWORD PTR [r12]
    jae 2f
    mov rax, r13
    shl rax, 4
    add rax, QWORD PTR [r12 + 16]
    mov rdi, rbx
    mov rsi, QWORD PTR [rax]
    mov rdx, QWORD PTR [rax + 8]
    call p_y_set_add
    inc r13
    jmp 1b
2:  mov rdx, rbx
    mov eax, TAG_SET
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC p_y_set_add
    push rbx
    push r12
    push r13
    mov rbx, rdi
    mov r12, rsi
    mov r13, rdx
    mov rdi, rsi
    mov rsi, rdx
    call p_y_hashable
    mov rdi, r12
    mov rsi, r13
    mov edx, TAG_SET
    mov rcx, rbx
    call p_y_in
    test edx, edx
    jnz 1f
    mov rdi, rbx
    mov rsi, r12
    mov rdx, r13
    call p_list_push
1:  xor eax, eax
    xor edx, edx
    pop r13
    pop r12
    pop rbx
    ret

    Y_FUNC bi_y_append
    mov rdx, QWORD PTR [rdi + 24]
    mov rsi, QWORD PTR [rdi + 16]
    mov rdi, QWORD PTR [rdi + 8]
    sub rsp, 8
    call p_list_push
    xor eax, eax
    xor edx, edx
    add rsp, 8
    ret
    Y_FUNC bi_y_extend
    push rbx
    push r12
    push r13
    mov rbx, QWORD PTR [rdi + 8]
    mov rsi, QWORD PTR [rdi + 24]
    mov rdi, QWORD PTR [rdi + 16]
    call p_y_items
    mov r12, rdx
    xor r13d, r13d
1:  cmp r13, QWORD PTR [r12]
    jae 2f
    mov rax, r13
    shl rax, 4
    add rax, QWORD PTR [r12 + 16]
    mov rdi, rbx
    mov rsi, QWORD PTR [rax]
    mov rdx, QWORD PTR [rax + 8]
    call p_list_push
    inc r13
    jmp 1b
2:  xor eax, eax
    xor edx, edx
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC bi_y_clear
    mov rax, QWORD PTR [rdi + 8]
    mov QWORD PTR [rax], 0
    xor eax, eax
    xor edx, edx
    ret
    Y_FUNC bi_y_reverse
    mov rax, QWORD PTR [rdi + 8]
    mov rcx, QWORD PTR [rax]
    test rcx, rcx
    jz 2f
    mov rdi, QWORD PTR [rax + 16]
    dec rcx
    shl rcx, 4
    lea rsi, [rdi + rcx]
1:  cmp rdi, rsi
    jae 2f
    mov rax, QWORD PTR [rdi]
    mov rdx, QWORD PTR [rdi + 8]
    mov r8, QWORD PTR [rsi]
    mov r9, QWORD PTR [rsi + 8]
    mov QWORD PTR [rdi], r8
    mov QWORD PTR [rdi + 8], r9
    mov QWORD PTR [rsi], rax
    mov QWORD PTR [rsi + 8], rdx
    add rdi, 16
    sub rsi, 16
    jmp 1b
2:  xor eax, eax
    xor edx, edx
    ret
    Y_FUNC bi_y_pop
    cmp QWORD PTR [rdi], TAG_DICT
    je .Ly_pop_dict
    push rbx
    push r12
    sub rsp, 8
    mov rbx, QWORD PTR [rdi + 8]
    cmp QWORD PTR [rbx], 0
    je p_y_empty
    mov r12, QWORD PTR [rbx]
    dec r12
    cmp rsi, 1
    je 1f
    mov rsi, QWORD PTR [rdi + 24]
    mov rdx, QWORD PTR [rdi + 16]
    mov rdi, QWORD PTR [rbx]
    lea rax, [rip + t_ops_list]
    xchg rax, rsi
    mov rcx, rax
    call ops_resolve_index
    mov r12, rax
1:  mov rdi, rbx
    mov rsi, r12
    call p_y_remove_at
    add rsp, 8
    pop r12
    pop rbx
    ret
.Ly_pop_dict:
    push rbx
    push r12
    sub rsp, 24
    mov QWORD PTR [rsp], rdi
    mov QWORD PTR [rsp + 8], rsi
    mov rbx, QWORD PTR [rdi + 8]
    mov rsi, QWORD PTR [rdi + 16]
    mov rdx, QWORD PTR [rdi + 24]
    mov rdi, rbx
    call p_y_lookup
    cmp rax, -1
    je .Ly_pop_dict_default
    mov r12, rax
    inc rax
    mov rdi, rbx
    mov rsi, rax
    call p_y_remove_at
    push rdx
    push rax
    mov rdi, rbx
    mov rsi, r12
    call p_y_remove_at
    pop rax
    pop rdx
    add rsp, 24
    pop r12
    pop rbx
    ret
.Ly_pop_dict_default:
    cmp QWORD PTR [rsp + 8], 3
    jb p_y_missing
    mov rcx, QWORD PTR [rsp]
    mov rax, QWORD PTR [rcx + 32]
    mov rdx, QWORD PTR [rcx + 40]
    add rsp, 24
    pop r12
    pop rbx
    ret
# p_y_remove_at(list,index) -> removed value, shifting the tail in place.
    Y_FUNC p_y_remove_at
    mov r8, QWORD PTR [rdi + 16]
    mov rcx, rsi
    shl rsi, 4
    add rsi, r8
    mov rax, QWORD PTR [rsi]
    mov rdx, QWORD PTR [rsi + 8]
    dec QWORD PTR [rdi]
    mov r9, QWORD PTR [rdi]
    sub r9, rcx
    mov rdi, rsi
    add rsi, 16
    mov rcx, r9
    shl rcx, 1
    rep movsq
    mov QWORD PTR [rdi], 0
    mov QWORD PTR [rdi + 8], 0
    ret
    Y_FUNC p_y_delete
    push rbx
    sub rsp, 16
    mov QWORD PTR [rsp], rdi
    mov QWORD PTR [rsp + 8], rsi
    cmp rdi, TAG_DICT
    jne 1f
    mov rbx, rsi
    mov rdi, rsi
    mov rsi, rdx
    mov rdx, rcx
    call p_y_lookup
    cmp rax, -1
    je p_y_missing
    mov QWORD PTR [rsp], rax
    mov rdi, rbx
    mov rsi, rax
    call p_y_remove_at
    mov rdi, rbx
    mov rsi, QWORD PTR [rsp]
    call p_y_remove_at
    jmp .Ly_delete_done
1:  cmp rdi, TAG_LIST
    jne p_y_type
    mov rbx, rsi
    mov rdi, QWORD PTR [rbx]
    lea rsi, [rip + t_ops_list]
    call ops_resolve_index
    mov rdi, rbx
    mov rsi, rax
    call p_y_remove_at
.Ly_delete_done:
    xor eax, eax
    xor edx, edx
    add rsp, 16
    pop rbx
    ret
    Y_FUNC bi_y_remove
    mov r8d, 1
    cmp QWORD PTR [rdi], TAG_SET
    jne 1f
    mov r8d, 2
1:
    mov rdx, QWORD PTR [rdi + 24]
    mov rsi, QWORD PTR [rdi + 16]
    mov rdi, QWORD PTR [rdi + 8]
    jmp p_y_remove_value
    Y_FUNC bi_y_discard
    xor r8d, r8d
    mov rdx, QWORD PTR [rdi + 24]
    mov rsi, QWORD PTR [rdi + 16]
    mov rdi, QWORD PTR [rdi + 8]
    jmp p_y_remove_value
    Y_FUNC p_y_remove_value
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 16
    mov QWORD PTR [rsp], r8
    mov rbx, rdi
    mov r12, rsi
    mov r13, rdx
    xor r14d, r14d
1:  cmp r14, QWORD PTR [rbx]
    jae .Ly_remove_absent
    mov r15, r14
    shl r15, 4
    add r15, QWORD PTR [rbx + 16]
    mov rdi, QWORD PTR [r15]
    mov rsi, QWORD PTR [r15 + 8]
    mov rdx, r12
    mov rcx, r13
    call p_y_equal
    test eax, eax
    jnz 2f
    inc r14
    jmp 1b
2:  mov rdi, rbx
    mov rsi, r14
    call p_y_remove_at
    jmp 3f
.Ly_remove_absent:
    cmp QWORD PTR [rsp], 2
    je p_y_missing
    cmp QWORD PTR [rsp], 0
    je 3f
    lea rdi, [rip + p_y_R211]
    lea rsi, [rip + p_y_remove_msg]
    jmp p_y_fault
3:  xor eax, eax
    xor edx, edx
    add rsp, 16
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC bi_y_add
    mov rdx, QWORD PTR [rdi + 24]
    mov rsi, QWORD PTR [rdi + 16]
    mov rdi, QWORD PTR [rdi + 8]
    jmp p_y_set_add
    Y_FUNC bi_y_get
    push rbx
    push r12
    sub rsp, 8
    mov r12, rdi
    mov rbx, rsi
    mov rdx, QWORD PTR [rdi + 24]
    mov rsi, QWORD PTR [rdi + 16]
    mov rdi, QWORD PTR [rdi + 8]
    call p_y_lookup
    cmp rax, -1
    je 1f
    inc rax
    shl rax, 4
    mov rcx, QWORD PTR [r12 + 8]
    add rax, QWORD PTR [rcx + 16]
    mov rdx, QWORD PTR [rax + 8]
    mov rax, QWORD PTR [rax]
    jmp 2f
1:  xor eax, eax
    xor edx, edx
    cmp rbx, 3
    jne 2f
    mov rax, QWORD PTR [r12 + 32]
    mov rdx, QWORD PTR [r12 + 40]
2:  add rsp, 8
    pop r12
    pop rbx
    ret
    Y_FUNC bi_y_keys
    xor ecx, ecx
    jmp p_y_dict_view
    Y_FUNC bi_y_values
    mov ecx, 1
    jmp p_y_dict_view
    Y_FUNC bi_y_items
    mov ecx, 2
    jmp p_y_dict_view
    Y_FUNC p_y_dict_view
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, QWORD PTR [rdi + 8]
    mov r13d, ecx
    xor edi, edi
    call p_list_new
    mov rbx, rax
    xor r14d, r14d
1:  cmp r14, QWORD PTR [r12]
    jae 4f
    mov r15, r14
    shl r15, 4
    add r15, QWORD PTR [r12 + 16]
    cmp r13d, 2
    je 2f
    mov rax, r13
    shl rax, 4
    mov rsi, QWORD PTR [r15 + rax]
    mov rdx, QWORD PTR [r15 + rax + 8]
    jmp 3f
2:  mov rdi, r15
    mov esi, 2
    call p_list_from
    mov esi, TAG_TUPLE
3:  mov rdi, rbx
    call p_list_push
    add r14, 2
    jmp 1b
4:  mov rdx, rbx
    mov eax, TAG_LIST
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC bi_y_enumerate
    push rbx
    push r12
    push r13
    push r14
    push r15
    xor r15d, r15d
    cmp rsi, 2
    jne 1f
    mov r15, QWORD PTR [rdi + 24]
1:  mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    call p_y_items
    mov r12, rdx
    xor edi, edi
    call p_list_new
    mov rbx, rax
    xor r13d, r13d
2:  cmp r13, QWORD PTR [r12]
    jae 3f
    sub rsp, 32
    mov QWORD PTR [rsp], TAG_INT
    mov QWORD PTR [rsp + 8], r15
    mov rax, r13
    shl rax, 4
    add rax, QWORD PTR [r12 + 16]
    mov rdx, QWORD PTR [rax]
    mov QWORD PTR [rsp + 16], rdx
    mov rdx, QWORD PTR [rax + 8]
    mov QWORD PTR [rsp + 24], rdx
    mov rdi, rsp
    mov esi, 2
    call p_list_from
    add rsp, 32
    mov rdi, rbx
    mov esi, TAG_TUPLE
    call p_list_push
    inc r13
    inc r15
    jmp 2b
3:  mov rdx, rbx
    mov eax, TAG_LIST
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC bi_y_join
    push rbp
    mov rbp, rsp
    sub rsp, 32
    mov rax, QWORD PTR [rdi + 16]
    mov QWORD PTR [rsp], rax
    mov rax, QWORD PTR [rdi + 24]
    mov QWORD PTR [rsp + 8], rax
    mov rax, QWORD PTR [rdi]
    mov QWORD PTR [rsp + 16], rax
    mov rax, QWORD PTR [rdi + 8]
    mov QWORD PTR [rsp + 24], rax
    mov rdi, rsp
    mov esi, 2
    call bi_join
    leave
    ret
    Y_FUNC bi_y_exit
    test rsi, rsi
    jz 1f
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    jmp p_exit
1:  xor edi, edi
    jmp p_exit_now

# Numeric parsers accept absence; conversion builtins turn absence into R217.
    Y_FUNC bi_y_parse_int
    mov rax, QWORD PTR [rdi + 8]
    mov rsi, QWORD PTR [rax]
    lea rdi, [rax + 8]
    sub rsp, 8
    call p_parse_number
    cmp rax, TAG_INT
    je 1f
    xor eax, eax
    xor edx, edx
1:  add rsp, 8
    ret
    Y_FUNC bi_y_parse_float
    cmp QWORD PTR [rdi], TAG_TEXT
    jne p_y_type
    mov rdi, QWORD PTR [rdi + 8]
    jmp p_y_float_text
# input reads through the existing buffered reader, preserving spaces (no trim).
    Y_FUNC bi_y_input
    push rbx
    test rsi, rsi
    jz 1f
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    call p_to_text
    mov rdi, rax
    call p_out_text
1:  call p_out_flush
    call msc_read_line
    test rax, rax
    jz 2f
    mov rdx, rax
    mov eax, TAG_TEXT
    pop rbx
    ret
2:  lea rdi, [rip + p_y_R210]
    lea rsi, [rip + p_y_input_msg]
    jmp p_y_fault

# Normalize Python slice indices. rdi=len, rsi=optional tag, rdx=payload, rcx=step,
# r8=default -> rax. Negative explicit bounds differ from omitted bounds for reverse slices.
    Y_FUNC p_y_slice_bound
    mov rax, r8
    test rsi, rsi
    jz 3f
    cmp rsi, TAG_INT
    jne p_y_type
    mov rax, rdx
    test rax, rax
    jns 1f
    add rax, rdi
1:  test rcx, rcx
    js 2f
    test rax, rax
    jns 4f
    xor eax, eax
4:  cmp rax, rdi
    cmovg rax, rdi
    ret
2:  mov r9, -1
    cmp rax, -1
    cmovl rax, r9
    lea r9, [rdi - 1]
    cmp rax, rdi
    cmovge rax, r9
3:  ret
    Y_FUNC p_y_slice
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 32
    mov QWORD PTR [rsp], rdi
    mov r15, rcx
    mov r13, 1
    mov rax, QWORD PTR [r15 + 16]
    cmp QWORD PTR [rax + 32], TAG_NOTHING
    je 1f
    cmp QWORD PTR [rax + 32], TAG_INT
    jne p_y_type
    mov r13, QWORD PTR [rax + 40]
1:  test r13, r13
    jz p_y_bad_index
    call p_y_items
    mov r12, rdx
    mov rdi, QWORD PTR [r12]
    mov rax, QWORD PTR [r15 + 16]
    mov rsi, QWORD PTR [rax]
    mov rdx, QWORD PTR [rax + 8]
    mov rcx, r13
    xor r8d, r8d
    test r13, r13
    jns 2f
    lea r8, [rdi - 1]
2:  call p_y_slice_bound
    mov r14, rax
    mov rdi, QWORD PTR [r12]
    mov rax, QWORD PTR [r15 + 16]
    mov rsi, QWORD PTR [rax + 16]
    mov rdx, QWORD PTR [rax + 24]
    mov rcx, r13
    mov r8, rdi
    test r13, r13
    jns 3f
    mov r8, -1
3:  call p_y_slice_bound
    mov QWORD PTR [rsp + 8], rax
    xor edi, edi
    call p_list_new
    mov rbx, rax
.Ly_slice_loop:
    test r13, r13
    js 4f
    cmp r14, QWORD PTR [rsp + 8]
    jge .Ly_slice_done
    jmp 5f
4:  cmp r14, QWORD PTR [rsp + 8]
    jle .Ly_slice_done
5:  mov rax, r14
    shl rax, 4
    add rax, QWORD PTR [r12 + 16]
    mov rdi, rbx
    mov rsi, QWORD PTR [rax]
    mov rdx, QWORD PTR [rax + 8]
    call p_list_push
    add r14, r13
    jo .Ly_slice_done
    jmp .Ly_slice_loop
.Ly_slice_done:
    mov rdx, rbx
    mov eax, TAG_LIST
    cmp QWORD PTR [rsp], TAG_TUPLE
    jne 6f
    mov eax, TAG_TUPLE
6:  cmp QWORD PTR [rsp], TAG_TEXT
    jne 9f
    call sb_new
    mov r12, rax
    xor r13d, r13d
7:  cmp r13, QWORD PTR [rbx]
    jae 8f
    mov rax, r13
    shl rax, 4
    add rax, QWORD PTR [rbx + 16]
    mov rdi, r12
    mov rsi, QWORD PTR [rax + 8]
    call sb_text
    inc r13
    jmp 7b
8:  mov rdi, r12
    call sb_finish
    mov rdx, rax
    mov eax, TAG_TEXT
9:  add rsp, 32
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
# Slice assignment snapshots the replacement iterable. A unit step may resize; extended
# slices retain the list shape and require exactly one replacement per selected position.
    Y_FUNC p_y_slice_set
    cmp rdi, TAG_LIST
    jne p_y_type
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 64
    mov r12, rsi
    mov QWORD PTR [rsp], rcx
    mov rdi, r8
    mov rsi, r9
    call p_y_items
    mov r13, rdx
    mov rax, QWORD PTR [rsp]
    mov rax, QWORD PTR [rax + 16]
    mov r15d, 1
    cmp QWORD PTR [rax + 32], TAG_NOTHING
    je 1f
    cmp QWORD PTR [rax + 32], TAG_INT
    jne p_y_type
    mov r15, QWORD PTR [rax + 40]
1:  test r15, r15
    jz p_y_bad_index
    mov rdi, QWORD PTR [r12]
    mov rsi, QWORD PTR [rax]
    mov rdx, QWORD PTR [rax + 8]
    mov rcx, r15
    xor r8d, r8d
    test r15, r15
    jns 2f
    lea r8, [rdi - 1]
2:  call p_y_slice_bound
    mov r14, rax
    mov rax, QWORD PTR [rsp]
    mov rax, QWORD PTR [rax + 16]
    mov rdi, QWORD PTR [r12]
    mov rsi, QWORD PTR [rax + 16]
    mov rdx, QWORD PTR [rax + 24]
    mov rcx, r15
    mov r8, rdi
    test r15, r15
    jns 3f
    mov r8, -1
3:  call p_y_slice_bound
    mov QWORD PTR [rsp + 8], rax
    cmp r15, 1
    jne .Ly_slice_set_extended
    cmp rax, r14
    cmovl rax, r14
    mov QWORD PTR [rsp + 8], rax
    mov rdi, QWORD PTR [r12]
    sub rdi, rax
    add rdi, r14
    add rdi, QWORD PTR [r13]
    call p_list_new
    mov rbx, rax
    xor r15d, r15d
.Ly_slice_set_prefix:
    cmp r15, r14
    jae .Ly_slice_set_replacement
    mov rax, r15
    shl rax, 4
    add rax, QWORD PTR [r12 + 16]
    mov rsi, QWORD PTR [rax]
    mov rdx, QWORD PTR [rax + 8]
    mov rdi, rbx
    call p_list_push
    inc r15
    jmp .Ly_slice_set_prefix
.Ly_slice_set_replacement:
    xor r15d, r15d
1:  cmp r15, QWORD PTR [r13]
    jae 2f
    mov rax, r15
    shl rax, 4
    add rax, QWORD PTR [r13 + 16]
    mov rdi, QWORD PTR [rax]
    mov rsi, QWORD PTR [rax + 8]
    call p_y_share
    mov rdi, rbx
    mov rsi, rax
    call p_list_push
    inc r15
    jmp 1b
2:  mov r15, QWORD PTR [rsp + 8]
.Ly_slice_set_suffix:
    cmp r15, QWORD PTR [r12]
    jae .Ly_slice_set_commit
    mov rax, r15
    shl rax, 4
    add rax, QWORD PTR [r12 + 16]
    mov rsi, QWORD PTR [rax]
    mov rdx, QWORD PTR [rax + 8]
    mov rdi, rbx
    call p_list_push
    inc r15
    jmp .Ly_slice_set_suffix
.Ly_slice_set_commit:
    mov rax, QWORD PTR [rbx]
    mov QWORD PTR [r12], rax
    mov rax, QWORD PTR [rbx + 8]
    mov QWORD PTR [r12 + 8], rax
    mov rax, QWORD PTR [rbx + 16]
    mov QWORD PTR [r12 + 16], rax
    jmp .Ly_slice_set_done
.Ly_slice_set_extended:
    xor ebx, ebx
    mov rax, r14
1:  test r15, r15
    js 2f
    cmp rax, QWORD PTR [rsp + 8]
    jge 3f
    jmp 4f
2:  cmp rax, QWORD PTR [rsp + 8]
    jle 3f
4:  inc rbx
    add rax, r15
    jo 3f
    jmp 1b
3:  cmp rbx, QWORD PTR [r13]
    jne p_y_bad_index
    xor ebx, ebx
5:  cmp rbx, QWORD PTR [r13]
    jae .Ly_slice_set_done
    mov rax, rbx
    shl rax, 4
    add rax, QWORD PTR [r13 + 16]
    mov rdi, QWORD PTR [rax]
    mov rsi, QWORD PTR [rax + 8]
    call p_y_share
    mov r8, rax
    mov r9, rdx
    mov edi, TAG_LIST
    mov rsi, r12
    mov edx, TAG_INT
    mov rcx, r14
    call p_y_set_index
    add r14, r15
    inc rbx
    jmp 5b
.Ly_slice_set_done:
    xor eax, eax
    xor edx, edx
    add rsp, 64
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC p_y_matmul
    jmp p_y_type

# zip supports any number of list/tuple/str/dict/set iterables; stop at the shortest.
    Y_FUNC bi_y_zip
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi
    mov r13, rsi
    xor edi, edi
    call p_list_new
    mov rbx, rax
    test r13, r13
    jz .Ly_zip_done
    mov r15, r13
    shl r15, 4
    sub rsp, r15
    xor r14d, r14d
1:  cmp r14, r13
    jae 2f
    mov rax, r14
    shl rax, 4
    mov rdi, QWORD PTR [r12 + rax]
    mov rsi, QWORD PTR [r12 + rax + 8]
    call p_y_items
    mov rcx, r14
    shl rcx, 4
    mov QWORD PTR [rsp + rcx], rax
    mov QWORD PTR [rsp + rcx + 8], rdx
    inc r14
    jmp 1b
2:  mov r12, rsp
    xor r14d, r14d
.Ly_zip_loop:
    xor edi, edi
    call p_list_new
    push rax
    sub rsp, 8
    xor ecx, ecx
3:  cmp rcx, r13
    jae 5f
    mov rax, rcx
    shl rax, 4
    mov rdx, QWORD PTR [r12 + rax + 8]
    cmp r14, QWORD PTR [rdx]
    jae 6f
    mov rax, r14
    shl rax, 4
    add rax, QWORD PTR [rdx + 16]
    push rcx
    sub rsp, 8
    mov rdi, QWORD PTR [rsp + 24]
    mov rsi, QWORD PTR [rax]
    mov rdx, QWORD PTR [rax + 8]
    call p_list_push
    add rsp, 8
    pop rcx
    inc rcx
    jmp 3b
5:  mov rdi, rbx
    mov esi, TAG_TUPLE
    mov rdx, QWORD PTR [rsp + 8]
    call p_list_push
    add rsp, 16
    inc r14
    jmp .Ly_zip_loop
6:  add rsp, 16
    add rsp, r15
.Ly_zip_done:
    mov rdx, rbx
    mov eax, TAG_LIST
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# Set algebra uses r10 = 0 union, 1 intersection, 2 difference, 3 symmetric difference.
    Y_FUNC p_y_set_bin
    cmp rdx, TAG_SET
    jne p_y_type
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 16
    mov r12, rsi
    mov r13, rcx
    mov QWORD PTR [rsp], r10
    xor edi, edi
    call p_list_new
    mov rbx, rax
    xor r14d, r14d
.Ly_set_bin_loop:
    cmp r14, QWORD PTR [r12]
    jae .Ly_set_bin_second
    mov r15, r14
    shl r15, 4
    add r15, QWORD PTR [r12 + 16]
    mov rdi, QWORD PTR [r15]
    mov rsi, QWORD PTR [r15 + 8]
    mov edx, TAG_SET
    mov rcx, r13
    call p_y_in
    cmp QWORD PTR [rsp], 0
    je .Ly_set_bin_keep
    cmp QWORD PTR [rsp], 1
    je 1f
    test edx, edx
    jnz .Ly_set_bin_next
    jmp .Ly_set_bin_keep
1:  test edx, edx
    jz .Ly_set_bin_next
.Ly_set_bin_keep:
    mov rdi, rbx
    mov rsi, QWORD PTR [r15]
    mov rdx, QWORD PTR [r15 + 8]
    call p_y_set_add
.Ly_set_bin_next:
    inc r14
    jmp .Ly_set_bin_loop
.Ly_set_bin_second:
    cmp QWORD PTR [rsp], 0
    je 2f
    cmp QWORD PTR [rsp], 3
    jne .Ly_set_bin_done
2:  xor r14d, r14d
3:  cmp r14, QWORD PTR [r13]
    jae .Ly_set_bin_done
    mov r15, r14
    shl r15, 4
    add r15, QWORD PTR [r13 + 16]
    cmp QWORD PTR [rsp], 3
    jne 4f
    mov rdi, QWORD PTR [r15]
    mov rsi, QWORD PTR [r15 + 8]
    mov edx, TAG_SET
    mov rcx, r12
    call p_y_in
    test edx, edx
    jnz 5f
4:  mov rdi, rbx
    mov rsi, QWORD PTR [r15]
    mov rdx, QWORD PTR [r15 + 8]
    call p_y_set_add
5:  inc r14
    jmp 3b
.Ly_set_bin_done:
    mov rdx, rbx
    mov eax, TAG_SET
    add rsp, 16
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# Format fields are independent builders, so their padding never changes surrounding text.
# Current mini-language handles text/repr and integer decimal/hex/octal/binary with width,
# fill, alignment and zero padding. Unsupported formats fault explicitly.
    Y_FUNC p_y_format
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 96
    mov rbx, rdi
    mov r12, rsi
    mov r13, rdx
    mov r14, rcx
    mov QWORD PTR [rsp], r8
    mov QWORD PTR [rsp + 8], ' '
    mov QWORD PTR [rsp + 16], '>'
    mov QWORD PTR [rsp + 24], 0
    mov QWORD PTR [rsp + 32], -1
    mov QWORD PTR [rsp + 40], 0
    mov QWORD PTR [rsp + 48], 0
    mov QWORD PTR [rsp + 56], 0
    mov QWORD PTR [rsp + 64], 0
    mov QWORD PTR [rsp + 72], 0
    mov QWORD PTR [rsp + 80], 0
    cmp r12, TAG_TEXT
    jne 1f
    mov QWORD PTR [rsp + 16], '<'
1:  xor ecx, ecx
    cmp QWORD PTR [r14], 0
    je .Ly_fmt_render
    movzx eax, BYTE PTR [r14 + 8]
    cmp eax, '<'
    je .Ly_fmt_parse_align
    cmp eax, '>'
    je .Ly_fmt_parse_align
    cmp eax, '^'
    je .Ly_fmt_parse_align
    cmp eax, '='
    je .Ly_fmt_parse_align
    cmp QWORD PTR [r14], 2
    jb .Ly_fmt_parse_sign
    movzx edx, BYTE PTR [r14 + 9]
    cmp edx, '<'
    je .Ly_fmt_parse_fill
    cmp edx, '>'
    je .Ly_fmt_parse_fill
    cmp edx, '^'
    je .Ly_fmt_parse_fill
    cmp edx, '='
    jne .Ly_fmt_parse_sign
.Ly_fmt_parse_fill:
    mov QWORD PTR [rsp + 8], rax
    mov eax, edx
    inc rcx
.Ly_fmt_parse_align:
    mov QWORD PTR [rsp + 16], rax
    inc rcx
.Ly_fmt_parse_sign:
    cmp rcx, QWORD PTR [r14]
    jae .Ly_fmt_render
    movzx eax, BYTE PTR [r14 + rcx + 8]
    cmp eax, '+'
    je 1f
    cmp eax, '-'
    je 1f
    cmp eax, ' '
    jne 2f
1:  mov QWORD PTR [rsp + 48], rax
    inc rcx
2:  cmp rcx, QWORD PTR [r14]
    jae .Ly_fmt_render
    cmp BYTE PTR [r14 + rcx + 8], '#'
    jne 3f
    mov QWORD PTR [rsp + 64], 1
    inc rcx
3:  cmp rcx, QWORD PTR [r14]
    jae .Ly_fmt_render
    cmp BYTE PTR [r14 + rcx + 8], '0'
    jne .Ly_fmt_parse_width
    mov QWORD PTR [rsp + 8], '0'
    mov QWORD PTR [rsp + 72], 1
    cmp QWORD PTR [rsp + 16], '>'
    jne .Ly_fmt_parse_width
    mov QWORD PTR [rsp + 16], '='
.Ly_fmt_parse_width:
    xor r8d, r8d
1:  cmp rcx, QWORD PTR [r14]
    jae 2f
    movzx eax, BYTE PTR [r14 + rcx + 8]
    sub eax, '0'
    cmp eax, 9
    ja 2f
    imul r8, r8, 10
    add r8, rax
    inc rcx
    jmp 1b
2:  mov QWORD PTR [rsp + 24], r8
    cmp rcx, QWORD PTR [r14]
    jae .Ly_fmt_render
    movzx eax, BYTE PTR [r14 + rcx + 8]
    cmp eax, ','
    je 3f
    cmp eax, '_'
    jne 4f
3:  mov QWORD PTR [rsp + 56], rax
    inc rcx
4:  cmp rcx, QWORD PTR [r14]
    jae .Ly_fmt_render
    cmp BYTE PTR [r14 + rcx + 8], '.'
    jne .Ly_fmt_parse_type
    inc rcx
    xor r8d, r8d
5:  cmp rcx, QWORD PTR [r14]
    jae 6f
    movzx eax, BYTE PTR [r14 + rcx + 8]
    sub eax, '0'
    cmp eax, 9
    ja 6f
    imul r8, r8, 10
    add r8, rax
    inc rcx
    jmp 5b
6:  mov QWORD PTR [rsp + 32], r8
.Ly_fmt_parse_type:
    cmp rcx, QWORD PTR [r14]
    jae .Ly_fmt_render
    movzx eax, BYTE PTR [r14 + rcx + 8]
    mov QWORD PTR [rsp + 40], rax
.Ly_fmt_render:
    cmp QWORD PTR [rsp], 0
    je 1f
    call sb_new
    mov r15, rax
    mov rdi, r15
    mov rsi, r12
    mov rdx, r13
    call sb_repr
    mov rdi, r15
    call sb_finish
    mov r13, rax
    mov r12d, TAG_TEXT
1:  cmp r12, TAG_TEXT
    je .Ly_fmt_text
    cmp r12, TAG_INT
    je .Ly_fmt_int
    cmp r12, TAG_TRUTH
    jne .Ly_fmt_float
    cmp QWORD PTR [r14], 0
    je .Ly_fmt_repr
.Ly_fmt_int:
    mov rax, QWORD PTR [rsp + 40]
    cmp eax, 'f'
    je .Ly_fmt_int_float
    cmp eax, 'e'
    je .Ly_fmt_int_float
    cmp eax, 'E'
    je .Ly_fmt_int_float
    cmp eax, 'g'
    je .Ly_fmt_int_float
    cmp eax, 'G'
    je .Ly_fmt_int_float
    cmp eax, '%'
    je .Ly_fmt_int_float
    mov rdi, r13
    mov rsi, QWORD PTR [rsp + 40]
    mov rdx, QWORD PTR [rsp + 48]
    mov rcx, QWORD PTR [rsp + 64]
    call p_y_int_format
    mov r15, rax
    jmp .Ly_fmt_group
.Ly_fmt_int_float:
    cvtsi2sd xmm0, r13
    movq r13, xmm0
    mov r12d, TAG_FLOAT
.Ly_fmt_float:
    cmp r12, TAG_FLOAT
    jne .Ly_fmt_repr
    mov rax, QWORD PTR [rsp + 40]
    test eax, eax
    jnz 1f
    cmp QWORD PTR [rsp + 32], -1
    je .Ly_fmt_repr
    mov eax, 'g'
1:  cmp eax, 'f'
    je .Ly_fmt_fixed
    cmp eax, '%'
    je .Ly_fmt_percent
    mov rdi, r13
    mov rsi, QWORD PTR [rsp + 32]
    mov edx, eax
    mov rcx, QWORD PTR [rsp + 64]
    call p_y_scientific
    mov r15, rax
    jmp .Ly_fmt_float_sign
.Ly_fmt_percent:
    movq xmm0, r13
    movabs rax, 0x4059000000000000
    movq xmm1, rax
    mulsd xmm0, xmm1
    movq r13, xmm0
.Ly_fmt_fixed:
    mov rdi, r13
    mov rsi, QWORD PTR [rsp + 32]
    cmp rsi, -1
    jne 2f
    mov esi, 6
2:  call p_y_fixed
    mov r15, rax
    cmp QWORD PTR [rsp + 40], '%'
    jne .Ly_fmt_float_sign
    call sb_new
    mov r14, rax
    mov rdi, r14
    mov rsi, r15
    call sb_text
    mov rdi, r14
    mov esi, '%'
    call sb_byte
    mov rdi, r14
    call sb_finish
    mov r15, rax
.Ly_fmt_float_sign:
    test r13, r13
    js .Ly_fmt_group
    mov rsi, QWORD PTR [rsp + 48]
    cmp esi, '+'
    je 3f
    cmp esi, ' '
    jne .Ly_fmt_group
3:  call sb_new
    mov r14, rax
    mov rdi, r14
    mov esi, DWORD PTR [rsp + 48]
    call sb_byte
    mov rdi, r14
    mov rsi, r15
    call sb_text
    mov rdi, r14
    call sb_finish
    mov r15, rax
    jmp .Ly_fmt_group
.Ly_fmt_repr:
    mov rdi, r12
    mov rsi, r13
    call p_to_text
    mov r15, rax
    jmp .Ly_fmt_group
.Ly_fmt_text:
    mov r15, r13
    cmp QWORD PTR [rsp + 32], -1
    je .Ly_fmt_pad
    lea rdi, [r15 + 8]
    mov rsi, QWORD PTR [r15]
    mov rdx, QWORD PTR [rsp + 32]
    call p_utf8_count
    cmp rax, QWORD PTR [rsp + 32]
    jbe .Ly_fmt_pad
    lea rdi, [r15 + 8]
    mov rsi, QWORD PTR [r15]
    mov rdx, QWORD PTR [rsp + 32]
    call p_utf8_offset
    mov rsi, rax
    lea rdi, [r15 + 8]
    call p_text_from
    mov r15, rax
    jmp .Ly_fmt_pad
.Ly_fmt_group:
    cmp QWORD PTR [rsp + 56], 0
    je .Ly_fmt_pad
    mov rdi, r15
    mov rsi, QWORD PTR [rsp + 56]
    mov rdx, QWORD PTR [rsp + 40]
    call p_y_group_digits
    mov r15, rax
.Ly_fmt_pad:
    lea rdi, [r15 + 8]
    mov rsi, QWORD PTR [r15]
    call p_utf8_count
    mov r13, QWORD PTR [rsp + 24]
    sub r13, rax
    jle .Ly_fmt_emit
    mov r12, r13
    cmp QWORD PTR [rsp + 16], '<'
    je .Ly_fmt_emit_then_pad
    cmp QWORD PTR [rsp + 16], '='
    jne 1f
    cmp QWORD PTR [r15], 0
    je 1f
    movzx eax, BYTE PTR [r15 + 8]
    cmp eax, '-'
    je .Ly_fmt_zero_sign
    cmp eax, '+'
    je .Ly_fmt_zero_sign
    cmp eax, ' '
    je .Ly_fmt_zero_sign
    jmp .Ly_fmt_prefix
.Ly_fmt_zero_sign:
    mov rdi, rbx
    mov esi, eax
    call sb_byte
    mov QWORD PTR [rsp + 80], 1
    jmp .Ly_fmt_prefix
.Ly_fmt_prefix:
    mov rax, QWORD PTR [rsp + 80]
    cmp QWORD PTR [rsp + 64], 0
    je .Ly_fmt_left
    cmp BYTE PTR [r15 + rax + 8], '0'
    jne .Ly_fmt_left
    movzx esi, BYTE PTR [r15 + rax + 9]
    cmp esi, 'x'
    je 8f
    cmp esi, 'X'
    je 8f
    cmp esi, 'o'
    je 8f
    cmp esi, 'b'
    jne .Ly_fmt_left
8:  mov rdi, rbx
    lea rsi, [r15 + rax + 8]
    mov edx, 2
    call sb_bytes
    add QWORD PTR [rsp + 80], 2
    jmp .Ly_fmt_left
1:  mov QWORD PTR [rsp + 80], 0
    cmp QWORD PTR [rsp + 16], '^'
    jne .Ly_fmt_left
    shr r12, 1
.Ly_fmt_left:
    sub r13, r12
2:  test r12, r12
    jz .Ly_fmt_emit_then_pad
    mov rdi, rbx
    mov esi, DWORD PTR [rsp + 8]
    call sb_byte
    dec r12
    jmp 2b
.Ly_fmt_emit_then_pad:
    mov rax, QWORD PTR [rsp + 80]
    lea rsi, [r15 + rax + 8]
    mov rdx, QWORD PTR [r15]
    sub rdx, rax
    mov rdi, rbx
    call sb_bytes
4:  test r13, r13
    jz .Ly_fmt_done
    mov rdi, rbx
    mov esi, DWORD PTR [rsp + 8]
    call sb_byte
    dec r13
    jmp 4b
.Ly_fmt_emit:
    mov rdi, rbx
    mov rsi, r15
    call sb_text
.Ly_fmt_done:
    add rsp, 96
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# Closure descriptor = [code pointer, parameter count, capture count, capture values pointer].
    Y_FUNC p_y_closure_from
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov edi, 32
    call p_alloc
    mov rbx, rax
    mov QWORD PTR [rbx], r12
    mov QWORD PTR [rbx + 8], r13
    mov QWORD PTR [rbx + 16], r15
    mov rdi, r15
    shl rdi, 4
    call p_alloc
    mov QWORD PTR [rbx + 24], rax
    mov rdi, rax
    mov rsi, r14
    mov rcx, r15
    shl rcx, 1
    rep movsq
    xor r12d, r12d
1:  cmp r12, r15
    jae 2f
    mov rax, r12
    shl rax, 4
    add rax, QWORD PTR [rbx + 24]
    mov rdi, QWORD PTR [rax]
    mov rsi, QWORD PTR [rax + 8]
    call p_y_share
    inc r12
    jmp 1b
2:  mov rdx, rbx
    mov eax, TAG_FUNC
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
# Reentrant call: user functions and closures use the same argument array convention.
    Y_FUNC p_y_call
    cmp rsi, QWORD PTR [rdx + 8]
    ja p_y_type
    jmp QWORD PTR [rdx]

# Lexicographic ordering for list/tuple. All other kinds use the audited legacy primitive.
    Y_FUNC p_order
    cmp rdi, TAG_TRUTH
    jne 7f
    mov edi, TAG_INT
7:  cmp rdx, TAG_TRUTH
    jne 8f
    mov edx, TAG_INT
8:  cmp rdi, TAG_INT
    jne 9f
    cmp rdx, TAG_FLOAT
    je .Ly_order_int_float
9:  cmp rdi, TAG_FLOAT
    jne 7f
    cmp rdx, TAG_INT
    je .Ly_order_float_int
7:  cmp rdi, TAG_TUPLE
    je 1f
    cmp rdi, TAG_LIST
    jne p_legacy_order
1:  cmp rdi, rdx
    jne p_y_type
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, rsi
    mov r13, rcx
    xor ebx, ebx
2:  cmp rbx, QWORD PTR [r12]
    jae 4f
    cmp rbx, QWORD PTR [r13]
    jae 5f
    mov r14, rbx
    shl r14, 4
    mov r15, r14
    add r14, QWORD PTR [r12 + 16]
    add r15, QWORD PTR [r13 + 16]
    mov rdi, QWORD PTR [r14]
    mov rsi, QWORD PTR [r14 + 8]
    mov rdx, QWORD PTR [r15]
    mov rcx, QWORD PTR [r15 + 8]
    call p_order
    test eax, eax
    jnz 6f
    inc rbx
    jmp 2b
4:  xor eax, eax
    cmp rbx, QWORD PTR [r13]
    je 6f
    mov eax, -1
    jmp 6f
5:  mov eax, 1
6:  pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
.Ly_order_int_float:
    mov rdi, rsi
    mov rsi, rcx
    jmp p_y_int_float_order
.Ly_order_float_int:
    mov rdi, rcx
    sub rsp, 8
    call p_y_int_float_order
    neg eax
    add rsp, 8
    ret
# Compare i64/binary64 using trunc(b) before converting any integer to float.
    Y_FUNC p_y_int_float_order
    movq xmm0, rsi
    movabs rax, 0x43e0000000000000
    movq xmm1, rax
    ucomisd xmm0, xmm1
    jae 4f
    movabs rax, 0xc3e0000000000000
    movq xmm1, rax
    ucomisd xmm0, xmm1
    jb 5f
    cvttsd2si rcx, xmm0
    cmp rdi, rcx
    jl 4f
    jg 5f
    cvtsi2sd xmm1, rcx
    ucomisd xmm1, xmm0
    jb 4f
    ja 5f
    xor eax, eax
    ret
4:  mov eax, -1
    ret
5:  mov eax, 1
    ret
    .macro Y_COMPARE name, cc
    Y_FUNC \name
    sub rsp, 8
    call p_order
    test eax, eax
    \cc dl
    movzx edx, dl
    mov eax, TAG_TRUTH
    add rsp, 8
    ret
    .endm
    Y_COMPARE p_y_lt, setl
    Y_COMPARE p_y_le, setle
    Y_COMPARE p_y_gt, setg
    Y_COMPARE p_y_ge, setge

# Stable insertion sort. Keys are evaluated once, in source order, before any comparisons.
    Y_FUNC bi_y_sorted
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 48
    mov r12, rdi
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    call p_y_items
    mov rbx, rdx
    mov rdi, QWORD PTR [rbx]
    call p_list_new
    mov r13, rax
    xor r14d, r14d
.Ly_sort_keys:
    cmp r14, QWORD PTR [rbx]
    jae .Ly_sort_start
    mov r15, r14
    shl r15, 4
    add r15, QWORD PTR [rbx + 16]
    cmp QWORD PTR [r12 + 16], TAG_NOTHING
    je 1f
    mov rdi, r15
    mov esi, 1
    mov rdx, QWORD PTR [r12 + 24]
    call p_y_call
    mov rsi, rax
    jmp 2f
1:  mov rsi, QWORD PTR [r15]
    mov rdx, QWORD PTR [r15 + 8]
2:  mov rdi, r13
    call p_list_push
    inc r14
    jmp .Ly_sort_keys
.Ly_sort_start:
    mov r14, 1
.Ly_sort_outer:
    cmp r14, QWORD PTR [rbx]
    jae .Ly_sort_done
    mov r15, r14
.Ly_sort_inner:
    test r15, r15
    jz .Ly_sort_next
    mov rax, r15
    shl rax, 4
    add rax, QWORD PTR [r13 + 16]
    mov rdi, QWORD PTR [rax - 16]
    mov rsi, QWORD PTR [rax - 8]
    mov rdx, QWORD PTR [rax]
    mov rcx, QWORD PTR [rax + 8]
    call p_order
    cmp QWORD PTR [r12 + 40], 0
    je 1f
    neg eax
1:  test eax, eax
    jle .Ly_sort_next
    mov rcx, r15
    shl rcx, 4
    mov rax, QWORD PTR [r13 + 16]
    add rax, rcx
    movdqu xmm0, XMMWORD PTR [rax - 16]
    movdqu xmm1, XMMWORD PTR [rax]
    movdqu XMMWORD PTR [rax], xmm0
    movdqu XMMWORD PTR [rax - 16], xmm1
    mov rax, QWORD PTR [rbx + 16]
    add rax, rcx
    movdqu xmm0, XMMWORD PTR [rax - 16]
    movdqu xmm1, XMMWORD PTR [rax]
    movdqu XMMWORD PTR [rax], xmm0
    movdqu XMMWORD PTR [rax - 16], xmm1
    dec r15
    jmp .Ly_sort_inner
.Ly_sort_next:
    inc r14
    jmp .Ly_sort_outer
.Ly_sort_done:
    mov rdx, rbx
    mov eax, TAG_LIST
    add rsp, 48
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC bi_y_sort
    push rbx
    mov rbx, QWORD PTR [rdi + 8]
    call bi_y_sorted
    mov rax, QWORD PTR [rdx]
    mov QWORD PTR [rbx], rax
    mov rax, QWORD PTR [rdx + 8]
    mov QWORD PTR [rbx + 8], rax
    mov rax, QWORD PTR [rdx + 16]
    mov QWORD PTR [rbx + 16], rax
    xor eax, eax
    xor edx, edx
    pop rbx
    ret
    Y_FUNC bi_y_map
    xor ecx, ecx
    jmp p_y_map_filter
    Y_FUNC bi_y_filter
    mov ecx, 1
    jmp p_y_map_filter
    Y_FUNC p_y_map_filter
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 16
    mov QWORD PTR [rsp], rcx
    mov r12, QWORD PTR [rdi + 8]
    mov rsi, QWORD PTR [rdi + 24]
    mov rdi, QWORD PTR [rdi + 16]
    call p_y_items
    mov r13, rdx
    xor edi, edi
    call p_list_new
    mov rbx, rax
    xor r14d, r14d
1:  cmp r14, QWORD PTR [r13]
    jae 4f
    mov r15, r14
    shl r15, 4
    add r15, QWORD PTR [r13 + 16]
    mov rdi, r15
    mov esi, 1
    mov rdx, r12
    call p_y_call
    cmp QWORD PTR [rsp], 0
    je 2f
    mov rdi, rax
    mov rsi, rdx
    call p_y_bool
    test edx, edx
    jz 3f
    mov rax, QWORD PTR [r15]
    mov rdx, QWORD PTR [r15 + 8]
2:  mov rsi, rax
    mov rdi, rbx
    call p_list_push
3:  inc r14
    jmp 1b
4:  mov rdx, rbx
    mov eax, TAG_LIST
    add rsp, 16
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC bi_y_bool
    test rsi, rsi
    jz 1f
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    jmp p_y_bool
1:  mov eax, TAG_TRUTH
    xor edx, edx
    ret
    Y_FUNC p_y_bool
    mov eax, TAG_TRUTH
    xor edx, edx
    test rdi, rdi
    jz 3f
    cmp rdi, TAG_INT
    je 1f
    cmp rdi, TAG_TRUTH
    je 1f
    cmp rdi, TAG_FLOAT
    jne 2f
    btr rsi, 63
1:  test rsi, rsi
    setne dl
    ret
2:  cmp rdi, TAG_FUNC
    je 4f
    cmp QWORD PTR [rsi], 0
    setne dl
3:  ret
4:  mov edx, 1
    ret
    Y_FUNC bi_y_any
    xor ecx, ecx
    jmp p_y_any_all
    Y_FUNC bi_y_all
    mov ecx, 1
    jmp p_y_any_all
    Y_FUNC p_y_any_all
    push rbx
    push r12
    push r13
    mov r13d, ecx
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    call p_y_items
    mov r12, rdx
    xor ebx, ebx
1:  cmp rbx, QWORD PTR [r12]
    jae 2f
    mov rax, rbx
    shl rax, 4
    add rax, QWORD PTR [r12 + 16]
    mov rdi, QWORD PTR [rax]
    mov rsi, QWORD PTR [rax + 8]
    call p_y_bool
    cmp edx, r13d
    jne 3f
    inc rbx
    jmp 1b
2:  mov edx, r13d
3:  mov eax, TAG_TRUTH
    pop r13
    pop r12
    pop rbx
    ret

# Exact decimal rounding. Scaling a binary64 by 10**p in SSE would round twice (2.675
# famously becomes 2.68). Instead multiply its integer significand by 5**p, shift the
# power of two, and round discarded bits once, ties to even. Capacity covers p <= 1100.
    FLT_BIG y_fixed_num
    .section .bss.y_fixed_digits,"aw",@nobits
    .balign 16
y_fixed_digits: .zero 2048
# big_y_shr(big,k): shift right, clearing every unused limb.
    Y_FUNC big_y_shr
    mov r8, QWORD PTR [rdi]
    mov r9, rsi
    shr r9, 6
    cmp r9, r8
    jae .Ly_big_shr_zero
    mov ecx, esi
    and ecx, 63
    mov r10, r8
    sub r10, r9
    xor r11d, r11d
1:  cmp r11, r10
    jae 3f
    lea rsi, [r11 + r9]
    mov rax, QWORD PTR [rdi + rsi*8 + 8]
    inc rsi
    xor edx, edx
    cmp rsi, r8
    jae 2f
    mov rdx, QWORD PTR [rdi + rsi*8 + 8]
2:  shrd rax, rdx, cl
    mov QWORD PTR [rdi + r11*8 + 8], rax
    inc r11
    jmp 1b
3:  cmp r11, r8
    jae 4f
    mov QWORD PTR [rdi + r11*8 + 8], 0
    inc r11
    jmp 3b
4:  test r10, r10
    jz 5f
    cmp QWORD PTR [rdi + r10*8], 0
    jne 5f
    dec r10
5:  mov QWORD PTR [rdi], r10
    ret
.Ly_big_shr_zero:
    xor esi, esi
    jmp big_set_u64
# big_y_div10(big) -> edx remainder; quotient replaces the big integer.
    Y_FUNC big_y_div10
    mov rcx, QWORD PTR [rdi]
    xor edx, edx
    mov r8d, 10
1:  test rcx, rcx
    jz 2f
    mov rax, QWORD PTR [rdi + rcx*8]
    div r8
    mov QWORD PTR [rdi + rcx*8], rax
    dec rcx
    jmp 1b
2:  mov rcx, QWORD PTR [rdi]
    test rcx, rcx
    jz 3f
    cmp QWORD PTR [rdi + rcx*8], 0
    jne 3f
    dec QWORD PTR [rdi]
3:  ret
# p_y_fixed(bits,precision) -> rax text, Python's fixed-point format without width/sign flags.
    Y_FUNC p_y_fixed
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 16
    mov r12, rdi
    mov r13, rsi
    cmp r13, 1100
    ja p_y_range
    mov r14, rdi
    shr r14, 52
    and r14d, 0x7ff
    cmp r14d, 0x7ff
    je .Ly_fixed_inf
    movabs rsi, 0x000fffffffffffff
    and rsi, rdi
    test r14d, r14d
    jz 1f
    bts rsi, 52
    sub r14, 1075
    jmp 2f
1:  mov r14, -1074
2:  lea rdi, [rip + y_fixed_num]
    call big_set_u64
    mov r15, r13
3:  test r15, r15
    jz 4f
    lea rdi, [rip + y_fixed_num]
    mov esi, 5
    call big_mul_small
    dec r15
    jmp 3b
4:  add r14, r13
    test r14, r14
    js .Ly_fixed_round
    lea rdi, [rip + y_fixed_num]
    mov rsi, r14
    call big_shl
    jmp .Ly_fixed_digits
.Ly_fixed_round:
    neg r14
    xor r15d, r15d
    lea rbx, [rip + y_fixed_num]
    lea rcx, [r14 - 1]
    mov rax, rcx
    shr rax, 6
    cmp rax, QWORD PTR [rbx]
    jae .Ly_fixed_shift
    mov rdx, QWORD PTR [rbx + rax*8 + 8]
    bt rdx, rcx
    jnc .Ly_fixed_shift
    # A set half bit rounds up iff another discarded bit is nonzero, or the retained
    # integer is odd. At an exact halfway value, an even retained integer stays put.
    mov r15d, 1
    and ecx, 63
    mov rsi, 1
    shl rsi, cl
    dec rsi
    test rdx, rsi
    jnz .Ly_fixed_shift
    xor ecx, ecx
5:  cmp rcx, rax
    jae 6f
    cmp QWORD PTR [rbx + rcx*8 + 8], 0
    jne .Ly_fixed_shift
    inc rcx
    jmp 5b
6:  mov rcx, r14
    mov rax, rcx
    shr rax, 6
    cmp rax, QWORD PTR [rbx]
    jae 7f
    mov rdx, QWORD PTR [rbx + rax*8 + 8]
    bt rdx, rcx
    jc .Ly_fixed_shift
7:  xor r15d, r15d
.Ly_fixed_shift:
    lea rdi, [rip + y_fixed_num]
    mov rsi, r14
    call big_y_shr
    test r15d, r15d
    jz .Ly_fixed_digits
    lea rdi, [rip + y_fixed_num]
    mov esi, 1
    call big_add_small
.Ly_fixed_digits:
    lea r14, [rip + y_fixed_digits + 2048]
    mov r15, r14
1:  lea rdi, [rip + y_fixed_num]
    call big_y_div10
    add dl, '0'
    dec r14
    mov BYTE PTR [r14], dl
    cmp QWORD PTR [rip + y_fixed_num], 0
    jne 1b
    sub r15, r14
    call sb_new
    mov rbx, rax
    test r12, r12
    jns 2f
    mov rdi, rbx
    mov esi, '-'
    call sb_byte
2:  cmp r15, r13
    jg .Ly_fixed_whole
    mov rdi, rbx
    mov esi, '0'
    call sb_byte
    test r13, r13
    jz .Ly_fixed_finish
    mov rdi, rbx
    mov esi, '.'
    call sb_byte
    mov r12, r13
    sub r12, r15
3:  test r12, r12
    jz .Ly_fixed_all_digits
    mov rdi, rbx
    mov esi, '0'
    call sb_byte
    dec r12
    jmp 3b
.Ly_fixed_whole:
    mov r12, r15
    sub r12, r13
    mov rdi, rbx
    mov rsi, r14
    mov rdx, r12
    call sb_bytes
    add r14, r12
    sub r15, r12
    test r13, r13
    jz .Ly_fixed_finish
    mov rdi, rbx
    mov esi, '.'
    call sb_byte
.Ly_fixed_all_digits:
    mov rdi, rbx
    mov rsi, r14
    mov rdx, r15
    call sb_bytes
.Ly_fixed_finish:
    mov rdi, rbx
    call sb_finish
    add rsp, 16
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
.Ly_fixed_inf:
    call sb_new
    mov rbx, rax
    mov rdi, rax
    mov rsi, r12
    call sb_float
    jmp .Ly_fixed_finish

# round(x,ndigits) uses exact fixed formatting for positive ndigits, as the shared runtime
# does, and decimal scaling with a single banker rounding for negative ndigits.
    Y_FUNC p_y_round_digits
    push rbx
    push r12
    push r13
    cmp QWORD PTR [rdi + 16], TAG_INT
    jne p_y_type
    mov r12, QWORD PTR [rdi + 8]
    cmp QWORD PTR [rdi], TAG_FLOAT
    je 1f
    cmp QWORD PTR [rdi], TAG_INT
    je 9f
    cmp QWORD PTR [rdi], TAG_TRUTH
    jne p_y_type
9:  cvtsi2sd xmm0, r12
    movq r12, xmm0
1:  mov r13, QWORD PTR [rdi + 24]
    mov rax, r12
    btr rax, 63
    movabs rcx, 0x7ff0000000000000
    cmp rax, rcx
    je .Ly_round_original
    test r13, r13
    js .Ly_round_negative_digits
    cmp r13, 340
    jg .Ly_round_original
    mov rdi, r12
    mov rsi, r13
    call p_y_fixed
    mov rsi, QWORD PTR [rax]
    lea rdi, [rax + 8]
    call p_parse_number
    cmp rax, TAG_INT
    jne .Ly_round_digits_done
    cvtsi2sd xmm0, rdx
    movq rdx, xmm0
    test rdx, rdx
    jnz 2f
    movabs rax, 0x8000000000000000
    and r12, rax
    or rdx, r12
2:  mov eax, TAG_FLOAT
    jmp .Ly_round_digits_done
.Ly_round_negative_digits:
    cmp r13, -308
    jl .Ly_round_signed_zero
    neg r13
    movabs rax, 0x3ff0000000000000
    movq xmm1, rax
    movabs rax, 0x4024000000000000
    movq xmm2, rax
2:  test r13, 1
    jz 3f
    mulsd xmm1, xmm2
3:  shr r13, 1
    jz 4f
    mulsd xmm2, xmm2
    jmp 2b
4:  movq xmm0, r12
    divsd xmm0, xmm1
    movq rax, xmm0
    btr rax, 63
    movabs rcx, 0x4330000000000000
    cmp rax, rcx
    jae .Ly_round_large_scaled
    sub rsp, 32
    mov QWORD PTR [rsp], TAG_FLOAT
    movq xmm0, r12
    divsd xmm0, xmm1
    movq rax, xmm0
    mov QWORD PTR [rsp + 8], rax
    movsd QWORD PTR [rsp + 16], xmm1
    mov rdi, rsp
    mov esi, 1
    call bi_y_round
    cvtsi2sd xmm0, rdx
    mulsd xmm0, QWORD PTR [rsp + 16]
    movq rdx, xmm0
    mov eax, TAG_FLOAT
    add rsp, 32
    test rdx, rdx
    jnz .Ly_round_digits_done
    jmp .Ly_round_signed_zero
.Ly_round_large_scaled:
    mulsd xmm0, xmm1
    movq rdx, xmm0
    mov eax, TAG_FLOAT
    jmp .Ly_round_digits_done
.Ly_round_signed_zero:
    movabs rax, 0x8000000000000000
    and r12, rax
.Ly_round_original:
    mov rdx, r12
    mov eax, TAG_FLOAT
.Ly_round_digits_done:
    pop r13
    pop r12
    pop rbx
    ret

# Signed integer formatting, including binary/octal/hex. Build backwards with unsigned
# division, so abs(i64::MIN) is representable without invoking signed overflow.
    Y_FUNC p_y_int_format
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 80
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    mov ebx, 10
    cmp esi, 'b'
    jne 1f
    mov ebx, 2
1:  cmp esi, 'o'
    jne 2f
    mov ebx, 8
2:  cmp esi, 'x'
    je 3f
    cmp esi, 'X'
    jne 4f
3:  mov ebx, 16
4:  mov rax, r12
    test rax, rax
    jns 5f
    neg rax
5:  lea rcx, [rsp + 80]
    mov rdi, rcx
6:  xor edx, edx
    div rbx
    cmp edx, 10
    jb 7f
    add edx, 'a' - 10
    cmp r13d, 'X'
    jne 8f
    sub edx, 32
    jmp 8f
7:  add edx, '0'
8:  dec rcx
    mov BYTE PTR [rcx], dl
    test rax, rax
    jnz 6b
    mov QWORD PTR [rsp], rcx
    sub rdi, rcx
    mov QWORD PTR [rsp + 8], rdi
    call sb_new
    mov rbx, rax
    test r12, r12
    js 8f
    cmp r14d, '-'
    jne 9f
    xor r14d, r14d
    jmp 9f
8:  mov r14d, '-'
9:  cmp r14d, '-'
    je 10f
    cmp r14d, '+'
    je 10f
    cmp r14d, ' '
    jne 11f
10: mov rdi, rbx
    mov esi, r14d
    call sb_byte
11: test r15, r15
    jz 13f
    cmp r13d, 'b'
    je 12f
    cmp r13d, 'o'
    je 12f
    cmp r13d, 'x'
    je 12f
    cmp r13d, 'X'
    jne 13f
12: mov rdi, rbx
    mov esi, '0'
    call sb_byte
    mov rdi, rbx
    mov esi, r13d
    call sb_byte
13: mov rdi, rbx
    mov rsi, QWORD PTR [rsp]
    mov rdx, QWORD PTR [rsp + 8]
    call sb_bytes
    mov rdi, rbx
    call sb_finish
    add rsp, 80
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
# Add decimal grouping before the point, keeping sign, fraction and exponent untouched.
    Y_FUNC p_y_group_digits
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi
    mov r13, rsi
    xor r14d, r14d
    xor r15d, r15d
1:  cmp r15, QWORD PTR [r12]
    jae 2f
    movzx eax, BYTE PTR [r12 + r15 + 8]
    sub eax, '0'
    cmp eax, 9
    ja 2f
    inc r15
    jmp 1b
2:  test r15, r15
    jnz 3f
    movzx eax, BYTE PTR [r12 + 8]
    cmp eax, '-'
    je 4f
    cmp eax, '+'
    je 4f
    cmp eax, ' '
    jne 3f
4:  inc r14
    inc r15
5:  cmp r15, QWORD PTR [r12]
    jae 3f
    movzx eax, BYTE PTR [r12 + r15 + 8]
    sub eax, '0'
    cmp eax, 9
    ja 3f
    inc r15
    jmp 5b
3:  call sb_new
    mov rbx, rax
    xor r8d, r8d
6:  cmp r8, QWORD PTR [r12]
    jae 9f
    cmp r8, r14
    jbe 8f
    cmp r8, r15
    jae 8f
    mov rax, r15
    sub rax, r8
    xor edx, edx
    mov ecx, 3
    div rcx
    test edx, edx
    jnz 8f
    push r8
    sub rsp, 8
    mov rdi, rbx
    mov esi, r13d
    call sb_byte
    add rsp, 8
    pop r8
8:  push r8
    sub rsp, 8
    mov rdi, rbx
    movzx esi, BYTE PTR [r12 + r8 + 8]
    call sb_byte
    add rsp, 8
    pop r8
    inc r8
    jmp 6b
9:  mov rdi, rbx
    call sb_finish
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
# Scientific/general format from the exact decimal expansion, rounded once to significant
# digits. Binary64 fractions terminate before 1075 decimal places, including subnormals.
    .section .bss.y_sci,"aw",@nobits
p_y_sci_digits: .zero 2048
    Y_FUNC p_y_scientific
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 80
    mov QWORD PTR [rsp], rdi
    mov QWORD PTR [rsp + 8], rdx
    mov QWORD PTR [rsp + 56], rcx
    cmp rsi, -1
    jne 1f
    mov esi, 6
1:  cmp rsi, 750
    ja p_y_range
    cmp edx, 'e'
    je 2f
    cmp edx, 'E'
    jne 3f
2:  inc rsi
3:  test rsi, rsi
    jnz 4f
    mov esi, 1
4:  mov QWORD PTR [rsp + 16], rsi
    mov rax, rdi
    btr rax, 63
    movabs rdx, 0x7ff0000000000000
    cmp rax, rdx
    je .Ly_sci_inf
    mov rdi, rax
    mov esi, 1100
    call p_y_fixed
    mov r12, rax
    lea r13, [rip + p_y_sci_digits]
    xor r14d, r14d
    xor r15d, r15d
    mov QWORD PTR [rsp + 24], 0
    mov QWORD PTR [rsp + 32], 0
    mov QWORD PTR [rsp + 48], -1
1:  cmp r14, QWORD PTR [r12]
    jae 4f
    movzx eax, BYTE PTR [r12 + r14 + 8]
    inc r14
    cmp eax, '.'
    jne 2f
    mov QWORD PTR [rsp + 24], r15
    jmp 1b
2:  cmp QWORD PTR [rsp + 48], -1
    jne 3f
    cmp eax, '0'
    je 5f
    mov QWORD PTR [rsp + 48], r15
3:  mov rcx, QWORD PTR [rsp + 32]
    mov BYTE PTR [r13 + rcx], al
    inc QWORD PTR [rsp + 32]
5:  inc r15
    jmp 1b
4:  cmp QWORD PTR [rsp + 48], -1
    jne 6f
    mov BYTE PTR [r13], '0'
    mov QWORD PTR [rsp + 32], 1
    mov QWORD PTR [rsp + 24], 0
    jmp .Ly_sci_round
6:  mov rax, QWORD PTR [rsp + 24]
    sub rax, QWORD PTR [rsp + 48]
    dec rax
    mov QWORD PTR [rsp + 24], rax
.Ly_sci_round:
    mov r14, QWORD PTR [rsp + 16]
    cmp r14, QWORD PTR [rsp + 32]
    jae .Ly_sci_pad_digits
    cmp BYTE PTR [r13 + r14], '5'
    jb .Ly_sci_truncate
    ja .Ly_sci_increment
    lea rcx, [r14 + 1]
1:  cmp rcx, QWORD PTR [rsp + 32]
    jae 2f
    cmp BYTE PTR [r13 + rcx], '0'
    jne .Ly_sci_increment
    inc rcx
    jmp 1b
2:  test BYTE PTR [r13 + r14 - 1], 1
    jz .Ly_sci_truncate
.Ly_sci_increment:
    mov rcx, r14
3:  test rcx, rcx
    jz 4f
    dec rcx
    cmp BYTE PTR [r13 + rcx], '9'
    jne 5f
    mov BYTE PTR [r13 + rcx], '0'
    jmp 3b
4:  mov BYTE PTR [r13], '1'
    inc QWORD PTR [rsp + 24]
    jmp .Ly_sci_truncate
5:  inc BYTE PTR [r13 + rcx]
.Ly_sci_truncate:
    mov QWORD PTR [rsp + 32], r14
    jmp .Ly_sci_build
.Ly_sci_pad_digits:
    mov rcx, QWORD PTR [rsp + 32]
6:  cmp rcx, r14
    jae .Ly_sci_truncate
    mov BYTE PTR [r13 + rcx], '0'
    inc rcx
    jmp 6b
.Ly_sci_build:
    mov eax, DWORD PTR [rsp + 8]
    cmp eax, 'e'
    je .Ly_sci_exponent
    cmp eax, 'E'
    je .Ly_sci_exponent
    cmp QWORD PTR [rsp + 56], 0
    jne 2f
1:  cmp QWORD PTR [rsp + 32], 1
    jbe 2f
    mov rcx, QWORD PTR [rsp + 32]
    cmp BYTE PTR [r13 + rcx - 1], '0'
    jne 2f
    dec QWORD PTR [rsp + 32]
    jmp 1b
2:  cmp QWORD PTR [rsp + 24], -4
    jl .Ly_sci_exponent
    mov rax, QWORD PTR [rsp + 24]
    cmp rax, QWORD PTR [rsp + 16]
    jge .Ly_sci_exponent
    xor r15d, r15d
    jmp .Ly_sci_builder
.Ly_sci_exponent:
    mov r15d, 1
.Ly_sci_builder:
    call sb_new
    mov rbx, rax
    # Test the full sign bit without a sign-extended immediate.
    mov rax, QWORD PTR [rsp]
    test rax, rax
    jns 1f
    mov rdi, rbx
    mov esi, '-'
    call sb_byte
1:  test r15d, r15d
    jz .Ly_sci_decimal
    mov rdi, rbx
    movzx esi, BYTE PTR [r13]
    call sb_byte
    cmp QWORD PTR [rsp + 32], 1
    ja 2f
    cmp QWORD PTR [rsp + 56], 0
    je 3f
2:  mov rdi, rbx
    mov esi, '.'
    call sb_byte
    mov rdi, rbx
    lea rsi, [r13 + 1]
    mov rdx, QWORD PTR [rsp + 32]
    dec rdx
    call sb_bytes
3:  mov rdi, rbx
    mov esi, 'e'
    cmp QWORD PTR [rsp + 8], 'E'
    je 4f
    cmp QWORD PTR [rsp + 8], 'G'
    jne 5f
4:  mov esi, 'E'
5:  call sb_byte
    mov r14, QWORD PTR [rsp + 24]
    mov esi, '+'
    test r14, r14
    jns 6f
    neg r14
    mov esi, '-'
6:  mov rdi, rbx
    call sb_byte
    cmp r14, 10
    jae 7f
    mov rdi, rbx
    mov esi, '0'
    call sb_byte
7:  mov rdi, rbx
    mov rsi, r14
    call sb_int
    jmp .Ly_sci_done
.Ly_sci_decimal:
    mov r14, QWORD PTR [rsp + 24]
    inc r14
    test r14, r14
    jg .Ly_sci_whole
    mov rdi, rbx
    mov esi, '0'
    call sb_byte
    mov rdi, rbx
    mov esi, '.'
    call sb_byte
1:  test r14, r14
    jz 2f
    mov rdi, rbx
    mov esi, '0'
    call sb_byte
    inc r14
    jmp 1b
2:  mov rdi, rbx
    mov rsi, r13
    mov rdx, QWORD PTR [rsp + 32]
    call sb_bytes
    jmp .Ly_sci_done
.Ly_sci_whole:
    xor r15d, r15d
3:  cmp r15, r14
    jae 5f
    mov esi, '0'
    cmp r15, QWORD PTR [rsp + 32]
    jae 4f
    movzx esi, BYTE PTR [r13 + r15]
4:  mov rdi, rbx
    call sb_byte
    inc r15
    jmp 3b
5:  cmp r14, QWORD PTR [rsp + 32]
    jl 6f
    cmp QWORD PTR [rsp + 56], 0
    je .Ly_sci_done
6:  mov rdi, rbx
    mov esi, '.'
    call sb_byte
    mov rdx, QWORD PTR [rsp + 32]
    sub rdx, r14
    jle .Ly_sci_done
    mov rdi, rbx
    lea rsi, [r13 + r14]
    call sb_bytes
.Ly_sci_done:
    mov rdi, rbx
    call sb_finish
    add rsp, 80
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
.Ly_sci_inf:
    call sb_new
    mov rbx, rax
    mov rdi, rax
    mov rsi, QWORD PTR [rsp]
    call sb_float
    jmp .Ly_sci_done

# Sequence concatenation is homogeneous; nested values are shared for path-copy mutation.
    Y_FUNC p_y_add
    cmp rdi, TAG_TUPLE
    je 1f
    cmp rdi, TAG_LIST
    jne p_y_add_numeric
1:  cmp rdi, rdx
    jne p_y_type
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi
    mov r13, rsi
    mov r14, rcx
    mov rdi, rsi
    call p_list_copy
    mov rbx, rax
    xor r15d, r15d
2:  cmp r15, QWORD PTR [r14]
    jae 3f
    mov rax, r15
    shl rax, 4
    add rax, QWORD PTR [r14 + 16]
    mov rsi, QWORD PTR [rax]
    mov rdx, QWORD PTR [rax + 8]
    mov rdi, rbx
    call p_list_push
    inc r15
    jmp 2b
3:  mov rdi, r12
    mov rsi, rbx
    call p_y_share
    mov rax, r12
    mov rdx, rbx
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
# Repeat list/tuple by an integer, preserving the outer kind and sharing nested values.
    Y_FUNC p_y_mul
    cmp rdi, TAG_TEXT
    je .Ly_mul_text
    cmp rdx, TAG_TEXT
    jne 9f
    xchg rdi, rdx
    xchg rsi, rcx
.Ly_mul_text:
    cmp rdx, TAG_TRUTH
    jne 8f
    mov edx, TAG_INT
8:  cmp rdx, TAG_INT
    jne p_y_type
    test rcx, rcx
    jg p_mul
    mov eax, TAG_TEXT
    lea rdx, [rip + p_txt_empty]
    ret
9:  cmp rdi, TAG_LIST
    je 2f
    cmp rdi, TAG_TUPLE
    je 2f
    cmp rdx, TAG_LIST
    je 1f
    cmp rdx, TAG_TUPLE
    jne p_y_mul_numeric
1:  xchg rdi, rdx
    xchg rsi, rcx
2:  cmp rdx, TAG_TRUTH
    jne 3f
    mov edx, TAG_INT
3:  cmp rdx, TAG_INT
    jne p_y_type
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi
    mov r13, rsi
    mov r14, rcx
    test r14, r14
    jns 4f
    xor r14d, r14d
4:  mov rax, QWORD PTR [r13]
    imul rax, r14
    jo p_y_range
    cmp rax, 0x7ffffff
    ja p_y_range
    mov rdi, rax
    call p_list_new
    mov rbx, rax
5:  test r14, r14
    jz 7f
    xor r15d, r15d
6:  cmp r15, QWORD PTR [r13]
    jae 8f
    mov rax, r15
    shl rax, 4
    add rax, QWORD PTR [r13 + 16]
    mov rsi, QWORD PTR [rax]
    mov rdx, QWORD PTR [rax + 8]
    mov rdi, rbx
    call p_list_push
    inc r15
    jmp 6b
8:  dec r14
    jmp 5b
7:  mov rdi, r12
    mov rsi, rbx
    call p_y_share
    mov rax, r12
    mov rdx, rbx
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# Index normalization shared by old list/text helpers: Python negative indices and Yukon codes.
    Y_FUNC ops_resolve_index
    cmp rdx, TAG_INT
    je 1f
    cmp rdx, TAG_TRUTH
    jne p_y_type
1:  mov rax, rcx
    test rax, rax
    jns 2f
    add rax, rdi
2:  cmp rax, rdi
    jae p_y_bad_index
    ret
# sum(iterable, start=0), with Python bool promotion and checked mixed numeric accumulation.
    Y_FUNC bi_y_sum
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 32
    mov QWORD PTR [rsp], 0
    mov QWORD PTR [rsp + 8], 0
    mov r14d, TAG_INT
    xor r15d, r15d
    cmp rsi, 2
    jb 1f
    mov r14, QWORD PTR [rdi + 16]
    mov r15, QWORD PTR [rdi + 24]
1:  cmp r14, TAG_TRUTH
    sete al
    movzx eax, al
    mov QWORD PTR [rsp + 8], rax
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    call p_y_items
    mov rbx, rdx
    xor r12d, r12d
.Ly_sum_loop:  cmp r12, QWORD PTR [rbx]
    jae 3f
    mov r13, r12
    shl r13, 4
    add r13, QWORD PTR [rbx + 16]
    mov rdi, r14
    mov rsi, r15
    mov rdx, QWORD PTR [r13]
    mov rcx, QWORD PTR [r13 + 8]
    cmp rdi, TAG_LIST
    je .Ly_sum_add
    cmp rdi, TAG_TUPLE
    je .Ly_sum_add
    Y_NUM
.Ly_sum_add:
    call p_y_add
    cmp r14, TAG_FLOAT
    jne .Ly_sum_result
    cmp QWORD PTR [r13], TAG_FLOAT
    jne .Ly_sum_result
    cmp QWORD PTR [rsp + 8], 0
    jne .Ly_sum_result
    mov rcx, rdx
    btr rcx, 63
    movabs r10, 0x7ff0000000000000
    cmp rcx, r10
    jae .Ly_sum_result
    movq rcx, xmm1
    btr rcx, 63
    movq r10, xmm2
    btr r10, 63
    cmp rcx, r10
    jb 8f
    movapd xmm3, xmm1
    subsd xmm3, xmm0
    addsd xmm3, xmm2
    jmp 9f
8:  movapd xmm3, xmm2
    subsd xmm3, xmm0
    addsd xmm3, xmm1
9:  addsd xmm3, QWORD PTR [rsp]
    movsd QWORD PTR [rsp], xmm3
.Ly_sum_result:
    mov r14, rax
    mov r15, rdx
    inc r12
    jmp .Ly_sum_loop
3:  cmp r14, TAG_FLOAT
    jne .Ly_sum_return
    mov rax, QWORD PTR [rsp]
    btr rax, 63
    test rax, rax
    jz .Ly_sum_return
    movabs rcx, 0x7ff0000000000000
    cmp rax, rcx
    jae .Ly_sum_return
    movq xmm1, r15
    movsd xmm2, QWORD PTR [rsp]
    movapd xmm0, xmm1
    addsd xmm0, xmm2
    call p_y_float_result
    mov r15, rdx
.Ly_sum_return:
    mov rax, r14
    mov rdx, r15
    add rsp, 32
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC bi_y_min
    xor ecx, ecx
    jmp p_y_minmax
    Y_FUNC bi_y_max
    mov ecx, 1
    jmp p_y_minmax
    Y_FUNC p_y_minmax
    cmp rsi, 4
    je p_y_minmax_keyed
    cmp rsi, 1
    jne lst_minmax
    push rbx
    sub rsp, 16
    mov rbx, rcx
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    call p_y_items
    cmp QWORD PTR [rdx], 0
    je p_y_empty
    mov QWORD PTR [rsp], rax
    mov QWORD PTR [rsp + 8], rdx
    mov rdi, rsp
    mov esi, 1
    mov rcx, rbx
    call lst_minmax
    add rsp, 16
    pop rbx
    ret

# Measure complete stop-the-world collections with CLOCK_MONOTONIC. Saved registers remain
# visible roots during both clock syscalls, and the legacy collector still preserves all state.
    .section .bss.y_gc_times,"aw",@nobits
    .balign 8
p_y_gc_start: .zero 16
p_y_gc_end: .zero 16
p_y_gc_max_ns: .zero 8
    TEXTLIT p_y_gc_pause, "gc max pause ns: "
    Y_FUNC p_gc_collect
    push rax
    push rbx
    push rcx
    push rdx
    push rsi
    push rdi
    push rbp
    push r8
    push r9
    push r10
    push r11
    push r12
    push r13
    push r14
    push r15
    mov eax, 228
    mov edi, 1
    lea rsi, [rip + p_y_gc_start]
    syscall
    call p_legacy_gc_collect
    mov eax, 228
    mov edi, 1
    lea rsi, [rip + p_y_gc_end]
    syscall
    mov rax, QWORD PTR [rip + p_y_gc_end]
    sub rax, QWORD PTR [rip + p_y_gc_start]
    imul rax, rax, 1000000000
    add rax, QWORD PTR [rip + p_y_gc_end + 8]
    sub rax, QWORD PTR [rip + p_y_gc_start + 8]
    cmp rax, QWORD PTR [rip + p_y_gc_max_ns]
    jbe 1f
    mov QWORD PTR [rip + p_y_gc_max_ns], rax
1:  pop r15
    pop r14
    pop r13
    pop r12
    pop r11
    pop r10
    pop r9
    pop r8
    pop rbp
    pop rdi
    pop rsi
    pop rdx
    pop rcx
    pop rbx
    pop rax
    ret
    Y_FUNC p_gc_report
    push r12
    push r13
    sub rsp, 40
    call p_legacy_gc_report
    cmp QWORD PTR [rip + p_gc_stats], 0
    je 1f
    lea rdi, [rip + p_y_gc_pause]
    mov rdx, QWORD PTR [rdi]
    lea rsi, [rdi + 8]
    mov edi, 2
    mov eax, SYS_WRITE
    syscall
    lea r12, [rsp]
    lea r13, [rsp + 40]
    mov rsi, QWORD PTR [rip + p_y_gc_max_ns]
    call p_gc_put_num
    mov BYTE PTR [r12], 10
    inc r12
    mov edi, 2
    mov rsi, rsp
    mov rdx, r12
    sub rdx, rsp
    call p_write_all
1:  add rsp, 40
    pop r13
    pop r12
    ret

# Empty and scalar-only item arrays are pointer-free. Inserting a pointer promotes the
# array to scanned storage before the next allocation; growth preserves this property.
    Y_FUNC p_list_new
    sub rsp, 8
    call p_legacy_list_new
    mov rcx, QWORD PTR [rax + 16]
    or QWORD PTR [rcx - 8], GC_ATOMIC
    add rsp, 8
    ret
    Y_FUNC p_list_push
    push rbx
    push r12
    push r13
    mov rbx, rdi
    mov r12, rsi
    mov rax, QWORD PTR [rdi + 16]
    mov r13, QWORD PTR [rax - 8]
    and r13d, GC_ATOMIC
    cmp rsi, TAG_TEXT
    je 1f
    cmp rsi, TAG_LIST
    je 1f
    cmp rsi, TAG_TUPLE
    jb 2f
1:  xor r13d, r13d
    and QWORD PTR [rax - 8], -3
2:  call p_legacy_list_push
    mov rax, QWORD PTR [rbx + 16]
    and QWORD PTR [rax - 8], -3
    or QWORD PTR [rax - 8], r13
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC p_list_from
    push rbx
    push r12
    push r13
    mov rbx, rdi
    mov r12, rsi
    mov r13d, GC_ATOMIC
1:  test r12, r12
    jz 3f
    mov rax, QWORD PTR [rbx]
    cmp rax, TAG_TEXT
    je 2f
    cmp rax, TAG_LIST
    je 2f
    cmp rax, TAG_TUPLE
    jae 2f
    add rbx, 16
    dec r12
    jmp 1b
2:  xor r13d, r13d
3:  call p_legacy_list_from
    mov rcx, QWORD PTR [rdx + 16]
    and QWORD PTR [rcx - 8], -3
    or QWORD PTR [rcx - 8], r13
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC bi_y_copy
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    sub rsp, 8
    call p_y_share
    mov rdi, rax
    mov rsi, rdx
    call p_y_unique
    add rsp, 8
    ret

# Numeric constructors: string int conversion accepts a radix, never truncates a decimal
# literal. Numeric int conversion truncates towards zero and checks the i64 boundary.
    Y_FUNC bi_y_int
    test rsi, rsi
    jz .Ly_int_zero
    mov rax, QWORD PTR [rdi]
    mov rdx, QWORD PTR [rdi + 8]
    cmp rax, TAG_TEXT
    je .Ly_int_text
    cmp rsi, 2
    jae p_y_type
    cmp rax, TAG_INT
    je .Ly_int_done
    cmp rax, TAG_TRUTH
    je .Ly_int_done
    cmp rax, TAG_FLOAT
    jne p_y_type
    mov rdi, rdx
    jmp msc_f2i
.Ly_int_text:
    mov ecx, 10
    cmp rsi, 2
    jb 1f
    cmp QWORD PTR [rdi + 16], TAG_INT
    jne p_y_type
    mov rcx, QWORD PTR [rdi + 24]
1:  mov rdi, rdx
    mov rsi, rcx
    jmp p_y_parse_integer
.Ly_int_zero:
    xor edx, edx
.Ly_int_done:
    mov eax, TAG_INT
    ret
# p_y_parse_integer(text,base) -> int. A negative accumulator includes i64::MIN safely.
    Y_FUNC p_y_parse_integer
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi
    mov r13, rsi
    mov r15, rsi
    test r13, r13
    jz 1f
    cmp r13, 2
    jb p_y_type
    cmp r13, 36
    ja p_y_type
1:  lea rdi, [r12 + 8]
    mov rsi, QWORD PTR [r12]
    call p_trim_bounds
    lea rbx, [r12 + rax + 8]
    sub rdx, rax
    mov r12, rdx
    test r12, r12
    jz p_y_conversion
    xor r14d, r14d
    cmp BYTE PTR [rbx], '-'
    jne 2f
    mov r14d, 1
    jmp 3f
2:  cmp BYTE PTR [rbx], '+'
    jne 4f
3:  inc rbx
    dec r12
4:  xor r8d, r8d
    cmp r12, 2
    jb 5f
    cmp BYTE PTR [rbx], '0'
    jne 5f
    movzx eax, BYTE PTR [rbx + 1]
    or eax, 32
    mov r8d, 16
    cmp eax, 'x'
    je 6f
    mov r8d, 8
    cmp eax, 'o'
    je 6f
    mov r8d, 2
    cmp eax, 'b'
    je 6f
5:  xor r8d, r8d
6:  test r13, r13
    jnz 7f
    mov r13, r8
    test r13, r13
    jnz 7f
    mov r13d, 10
7:  test r8d, r8d
    jz 8f
    cmp r8, r13
    jne 8f
    add rbx, 2
    sub r12, 2
    mov r15d, 1
    test r12, r12
    jz p_y_conversion
    cmp BYTE PTR [rbx], '_'
    jne 8f
    inc rbx
    dec r12
8:  test r12, r12
    jz p_y_conversion
    # Base zero forbids nonzero digits after a leading zero without a prefix.
    test r15, r15
    jnz 9f
    cmp BYTE PTR [rbx], '0'
    jne 9f
    mov r15, -1
9:  xor ecx, ecx
    xor r9d, r9d
.Ly_parse_int_loop:
    test r12, r12
    jz .Ly_parse_int_end
    movzx eax, BYTE PTR [rbx]
    inc rbx
    dec r12
    cmp eax, '_'
    jne 1f
    test r9d, r9d
    jz p_y_conversion
    xor r9d, r9d
    jmp .Ly_parse_int_loop
1:  mov r9d, 1
    sub eax, '0'
    cmp eax, 9
    jbe 2f
    add eax, '0'
    or eax, 32
    sub eax, 'a' - 10
    cmp eax, 10
    jb p_y_conversion
2:  cmp rax, r13
    jae p_y_conversion
    imul rcx, r13
    jo p_y_range
    sub rcx, rax
    jo p_y_range
    jmp .Ly_parse_int_loop
.Ly_parse_int_end:
    test r9d, r9d
    jz p_y_conversion
    cmp r15, -1
    jne 1f
    test rcx, rcx
    jnz p_y_conversion
1:  mov rdx, rcx
    test r14d, r14d
    jnz 2f
    neg rdx
    jo p_y_range
2:  mov eax, TAG_INT
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC bi_y_float
    test rsi, rsi
    jz 2f
    mov rax, QWORD PTR [rdi]
    mov rdx, QWORD PTR [rdi + 8]
    cmp rax, TAG_FLOAT
    je 3f
    cmp rax, TAG_INT
    je 1f
    cmp rax, TAG_TRUTH
    je 1f
    cmp rax, TAG_TEXT
    jne p_y_type
    sub rsp, 8
    mov rdi, rdx
    call p_y_float_text
    test rax, rax
    jz p_y_conversion
    add rsp, 8
    ret
1:  cvtsi2sd xmm0, rdx
    movq rdx, xmm0
    jmp 3f
2:  xor edx, edx
3:  mov eax, TAG_FLOAT
    ret
# Explicit inf spellings are legal; NaN and finite literal overflow return None to parse_float.
    Y_FUNC p_y_float_text
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov r12, rdi
    lea rdi, [r12 + 8]
    mov rsi, QWORD PTR [r12]
    call p_trim_bounds
    lea r12, [r12 + rax + 8]
    sub rdx, rax
    mov r13, rdx
    xor r14d, r14d
    test r13, r13
    jz .Ly_float_text_bad
    cmp BYTE PTR [r12], '-'
    jne 1f
    mov r14d, 1
    jmp 2f
1:  cmp BYTE PTR [r12], '+'
    jne 3f
2:  inc r12
    dec r13
3:  cmp r13, 3
    je .Ly_float_text_inf
    cmp r13, 8
    je .Ly_float_text_inf
.Ly_float_text_number:
    call sb_new
    mov rbx, rax
    test r14d, r14d
    jz 1f
    mov rdi, rbx
    mov esi, '-'
    call sb_byte
1:  xor r15d, r15d
2:  cmp r15, r13
    jae 5f
    movzx esi, BYTE PTR [r12 + r15]
    cmp esi, '_'
    jne 4f
    test r15, r15
    jz .Ly_float_text_bad
    lea rax, [r15 + 1]
    cmp rax, r13
    jae .Ly_float_text_bad
    movzx eax, BYTE PTR [r12 + r15 - 1]
    sub eax, '0'
    cmp eax, 9
    ja .Ly_float_text_bad
    movzx eax, BYTE PTR [r12 + r15 + 1]
    sub eax, '0'
    cmp eax, 9
    ja .Ly_float_text_bad
    jmp 3f
4:  mov rdi, rbx
    call sb_byte
3:  inc r15
    jmp 2b
5:  mov rdi, rbx
    call sb_finish
    mov rsi, QWORD PTR [rax]
    lea rdi, [rax + 8]
    call p_parse_number
    cmp rax, TAG_INT
    jne .Ly_float_text_done
    cvtsi2sd xmm0, rdx
    movq rdx, xmm0
    test rdx, rdx
    jnz 6f
    test r14d, r14d
    jz 6f
    bts rdx, 63
6:  mov eax, TAG_FLOAT
    jmp .Ly_float_text_done
.Ly_float_text_inf:
    lea rbx, [rip + p_y_infinity_word]
    xor ecx, ecx
1:  cmp rcx, r13
    jae 2f
    movzx eax, BYTE PTR [r12 + rcx]
    or eax, 32
    cmp al, BYTE PTR [rbx + rcx]
    jne .Ly_float_text_number
    inc rcx
    jmp 1b
2:  movabs rdx, 0x7ff0000000000000
    test r14d, r14d
    jz 3f
    bts rdx, 63
3:  mov eax, TAG_FLOAT
    jmp .Ly_float_text_done
.Ly_float_text_bad:
    xor eax, eax
    xor edx, edx
.Ly_float_text_done:
    test rax, rax
    jnz 1f
    xor edx, edx
1:  pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
    .section .rodata.y_infinity_word,"a",@progbits
p_y_infinity_word: .ascii "infinity"

# list.insert clamps the position and shifts backwards after reserving one item.
    Y_FUNC bi_y_insert
    push rbx
    push r12
    push r13
    mov rbx, QWORD PTR [rdi + 8]
    cmp QWORD PTR [rdi + 16], TAG_INT
    jne p_y_type
    mov r12, QWORD PTR [rdi + 24]
    test r12, r12
    jns 1f
    add r12, QWORD PTR [rbx]
    jns 1f
    xor r12d, r12d
1:  cmp r12, QWORD PTR [rbx]
    jbe 2f
    mov r12, QWORD PTR [rbx]
2:  sub rsp, 16
    mov rsi, QWORD PTR [rdi + 32]
    mov rdx, QWORD PTR [rdi + 40]
    mov QWORD PTR [rsp], rsi
    mov QWORD PTR [rsp + 8], rdx
    mov rdi, rbx
    call p_list_push
    mov r13, QWORD PTR [rbx]
    dec r13
    mov rbx, QWORD PTR [rbx + 16]
3:  cmp r13, r12
    jbe 4f
    mov rcx, r13
    shl rcx, 4
    mov rax, QWORD PTR [rbx + rcx - 16]
    mov rdx, QWORD PTR [rbx + rcx - 8]
    mov QWORD PTR [rbx + rcx], rax
    mov QWORD PTR [rbx + rcx + 8], rdx
    dec r13
    jmp 3b
4:  shl r12, 4
    mov rax, QWORD PTR [rsp]
    mov rdx, QWORD PTR [rsp + 8]
    mov QWORD PTR [rbx + r12], rax
    mov QWORD PTR [rbx + r12 + 8], rdx
    xor eax, eax
    xor edx, edx
    add rsp, 16
    pop r13
    pop r12
    pop rbx
    ret
# list/tuple index/count use Yukon structural equality. Optional index start/end are clamped.
    Y_FUNC bi_y_index
    mov r8d, 1
    jmp p_y_seq_find
    Y_FUNC bi_y_count
    xor r8d, r8d
    jmp p_y_seq_find
    Y_FUNC p_y_seq_find
    cmp QWORD PTR [rdi], TAG_TEXT
    je p_y_text_search
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 32
    mov QWORD PTR [rsp], r8
    mov QWORD PTR [rsp + 8], 0
    mov r12, QWORD PTR [rdi + 8]
    mov r13, QWORD PTR [rdi + 16]
    mov r14, QWORD PTR [rdi + 24]
    xor r15d, r15d
    mov rbx, QWORD PTR [r12]
    cmp rsi, 3
    jb 2f
    mov r15, QWORD PTR [rdi + 40]
    test r15, r15
    jns 1f
    add r15, rbx
    jns 1f
    xor r15d, r15d
1:  cmp rsi, 4
    jb 2f
    mov rbx, QWORD PTR [rdi + 56]
    test rbx, rbx
    jns 2f
    add rbx, QWORD PTR [r12]
2:  cmp rbx, QWORD PTR [r12]
    jbe .Ly_seq_find_loop
    mov rbx, QWORD PTR [r12]
.Ly_seq_find_loop:
    cmp r15, rbx
    jae .Ly_seq_find_end
    mov rax, r15
    shl rax, 4
    add rax, QWORD PTR [r12 + 16]
    mov rdi, QWORD PTR [rax]
    mov rsi, QWORD PTR [rax + 8]
    mov rdx, r13
    mov rcx, r14
    call p_y_equal
    test eax, eax
    jz 1f
    cmp QWORD PTR [rsp], 0
    jne .Ly_seq_find_found
    inc QWORD PTR [rsp + 8]
1:  inc r15
    jmp .Ly_seq_find_loop
.Ly_seq_find_end:
    cmp QWORD PTR [rsp], 0
    je 1f
    lea rdi, [rip + p_y_R211]
    lea rsi, [rip + p_y_remove_msg]
    jmp p_y_fault
1:  mov r15, QWORD PTR [rsp + 8]
.Ly_seq_find_found:
    mov rdx, r15
    mov eax, TAG_INT
    add rsp, 32
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC bi_y_setdefault
    push rbx
    push r12
    push r13
    sub rsp, 32
    mov rbx, rdi
    mov r12, rsi
    mov rdi, QWORD PTR [rbx + 8]
    mov rsi, QWORD PTR [rbx + 16]
    mov rdx, QWORD PTR [rbx + 24]
    call p_y_lookup
    cmp rax, -1
    je 1f
    inc rax
    shl rax, 4
    mov rcx, QWORD PTR [rbx + 8]
    add rax, QWORD PTR [rcx + 16]
    mov rdx, QWORD PTR [rax + 8]
    mov rax, QWORD PTR [rax]
    jmp 2f
1:  xor r8d, r8d
    xor r9d, r9d
    cmp r12, 3
    jb 3f
    mov r8, QWORD PTR [rbx + 32]
    mov r9, QWORD PTR [rbx + 40]
3:  mov QWORD PTR [rsp], r8
    mov QWORD PTR [rsp + 8], r9
    mov edi, TAG_DICT
    mov rsi, QWORD PTR [rbx + 8]
    mov rdx, QWORD PTR [rbx + 16]
    mov rcx, QWORD PTR [rbx + 24]
    call p_y_set_index
    mov rax, QWORD PTR [rsp]
    mov rdx, QWORD PTR [rsp + 8]
2:  add rsp, 32
    pop r13
    pop r12
    pop rbx
    ret
    Y_FUNC bi_y_update
    push rbx
    push r12
    push r13
    mov rbx, QWORD PTR [rdi + 8]
    add rdi, 16
    mov esi, 1
    call bi_y_dict
    mov r12, rdx
    xor r13d, r13d
1:  cmp r13, QWORD PTR [r12]
    jae 2f
    mov rax, r13
    shl rax, 4
    add rax, QWORD PTR [r12 + 16]
    mov rdx, QWORD PTR [rax]
    mov rcx, QWORD PTR [rax + 8]
    mov r8, QWORD PTR [rax + 16]
    mov r9, QWORD PTR [rax + 24]
    mov edi, TAG_DICT
    mov rsi, rbx
    call p_y_set_index
    add r13, 2
    jmp 1b
2:  xor eax, eax
    xor edx, edx
    pop r13
    pop r12
    pop rbx
    ret

# min/max(xs,key,default,has_default) keep the first equal candidate and invoke each key once,
# in iteration order. Comparisons occur between key calls, matching the reference engine.
    Y_FUNC p_y_minmax_keyed
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 80
    mov rbx, rcx
    mov QWORD PTR [rsp + 32], rdi
    mov r13, QWORD PTR [rdi + 24]
    mov rax, QWORD PTR [rdi + 16]
    mov QWORD PTR [rsp + 40], rax
    mov rsi, QWORD PTR [rdi + 8]
    mov rdi, QWORD PTR [rdi]
    call p_y_items
    mov r12, rdx
    cmp QWORD PTR [r12], 0
    je .Ly_minmax_default
    xor r15d, r15d
    xor r14d, r14d
.Ly_minmax_loop:
    cmp r15, QWORD PTR [r12]
    jae .Ly_minmax_done
    mov rax, r15
    shl rax, 4
    add rax, QWORD PTR [r12 + 16]
    mov QWORD PTR [rsp + 48], rax
    mov rdi, QWORD PTR [rax]
    mov rsi, QWORD PTR [rax + 8]
    call p_y_share
    cmp QWORD PTR [rsp + 40], TAG_NOTHING
    je 1f
    cmp QWORD PTR [rsp + 40], TAG_FUNC
    jne p_y_type
    mov rdi, QWORD PTR [rsp + 48]
    mov esi, 1
    mov rdx, r13
    call p_y_call
1:  mov QWORD PTR [rsp + 16], rax
    mov QWORD PTR [rsp + 24], rdx
    test r15, r15
    jz .Ly_minmax_take
    mov rdi, rax
    mov rsi, rdx
    mov rdx, QWORD PTR [rsp]
    mov rcx, QWORD PTR [rsp + 8]
    lea r8, [rip + t_lst_op_lt]
    call p_order
    test rbx, rbx
    jnz 2f
    test eax, eax
    js .Ly_minmax_take
    jmp 3f
2:  test eax, eax
    jg .Ly_minmax_take
    jmp 3f
.Ly_minmax_take:
    mov r14, r15
    mov rax, QWORD PTR [rsp + 16]
    mov QWORD PTR [rsp], rax
    mov rax, QWORD PTR [rsp + 24]
    mov QWORD PTR [rsp + 8], rax
3:  inc r15
    jmp .Ly_minmax_loop
.Ly_minmax_done:
    shl r14, 4
    add r14, QWORD PTR [r12 + 16]
    mov rax, QWORD PTR [r14]
    mov rdx, QWORD PTR [r14 + 8]
    jmp .Ly_minmax_return
.Ly_minmax_default:
    mov rdi, QWORD PTR [rsp + 32]
    cmp QWORD PTR [rdi + 56], 0
    je p_y_empty
    mov rax, QWORD PTR [rdi + 32]
    mov rdx, QWORD PTR [rdi + 40]
.Ly_minmax_return:
    add rsp, 80
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# Character code conversion uses Unicode scalar values, never byte positions.
    Y_FUNC bi_y_ord
    cmp QWORD PTR [rdi], TAG_TEXT
    jne p_y_type
    push rbx
    mov rbx, QWORD PTR [rdi + 8]
    lea rdi, [rbx + 8]
    mov rsi, QWORD PTR [rbx]
    call p_utf8_count
    cmp rax, 1
    jne p_y_type
    lea rdi, [rbx + 8]
    mov rsi, QWORD PTR [rbx]
    call p_utf8_decode
    mov edx, eax
    mov eax, TAG_INT
    pop rbx
    ret
    Y_FUNC bi_y_chr
    cmp QWORD PTR [rdi], TAG_INT
    jne p_y_type
    push rbx
    push r12
    sub rsp, 8
    mov r12, QWORD PTR [rdi + 8]
    cmp r12, 0x10ffff
    ja p_y_domain
    cmp r12, 0xd800
    jb 1f
    cmp r12, 0xdfff
    jbe p_y_domain
1:  call sb_new
    mov rbx, rax
    mov rdi, rax
    mov esi, r12d
    call txt_put_cp
    mov rdi, rbx
    call sb_finish
    mov rdx, rax
    mov eax, TAG_TEXT
    add rsp, 8
    pop r12
    pop rbx
    ret
# Set methods accept iterable operands; the binary operators require actual sets.
    Y_FUNC bi_y_union
    xor ecx, ecx
    jmp p_y_set_method
    Y_FUNC bi_y_intersection
    mov ecx, 1
    jmp p_y_set_method
    Y_FUNC bi_y_difference
    mov ecx, 2
    jmp p_y_set_method
    Y_FUNC bi_y_symmetric_difference
    mov ecx, 3
    jmp p_y_set_method
    Y_FUNC p_y_set_method
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 16
    mov r12, rdi
    mov r13, rsi
    mov r14, rcx
    mov rbx, QWORD PTR [rdi + 8]
    mov r15d, 1
1:  cmp r15, r13
    jae 2f
    mov rax, r15
    shl rax, 4
    add rax, r12
    mov rdi, rax
    mov esi, 1
    call bi_y_set
    mov rcx, rdx
    mov edx, TAG_SET
    mov edi, TAG_SET
    mov rsi, rbx
    mov r10, r14
    call p_y_set_bin
    mov rbx, rdx
    inc r15
    jmp 1b
2:  mov edi, TAG_SET
    mov rsi, rbx
    call p_y_share
    add rsp, 16
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
# Text search modes: count=0,index=1,find=2,rfind=3,rindex=4. Search spans and results
# count Unicode scalars; substring matching can use byte offsets because UTF-8 is valid.
    Y_FUNC bi_y_find
    mov r8d, 2
    jmp p_y_text_search
    Y_FUNC bi_y_rfind
    mov r8d, 3
    jmp p_y_text_search
    Y_FUNC bi_y_rindex
    mov r8d, 4
    jmp p_y_text_search
    Y_FUNC p_y_text_search
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 64
    mov rbx, rdi
    mov QWORD PTR [rsp], r8
    mov QWORD PTR [rsp + 8], rsi
    mov QWORD PTR [rsp + 16], 0
    mov QWORD PTR [rsp + 24], -1
    mov QWORD PTR [rsp + 32], 0
    cmp QWORD PTR [rdi], TAG_TEXT
    jne p_y_type
    cmp QWORD PTR [rdi + 16], TAG_TEXT
    jne p_y_type
    mov r12, QWORD PTR [rdi + 8]
    mov r13, QWORD PTR [rdi + 24]
    lea rdi, [r12 + 8]
    mov rsi, QWORD PTR [r12]
    call p_utf8_count
    mov r14, rax
    mov r15, rax
    cmp QWORD PTR [rsp + 8], 3
    jb 2f
    mov rax, QWORD PTR [rbx + 40]
    test rax, rax
    jns 1f
    add rax, r14
    jns 1f
    xor eax, eax
1:  cmp rax, r14
    jg .Ly_text_search_done
    mov QWORD PTR [rsp + 32], rax
    cmp QWORD PTR [rsp + 8], 4
    jb 2f
    mov r15, QWORD PTR [rbx + 56]
    test r15, r15
    jns 2f
    add r15, r14
    jns 2f
    xor r15d, r15d
2:  cmp r15, r14
    cmovg r15, r14
    cmp r15, QWORD PTR [rsp + 32]
    jl .Ly_text_search_done
    lea rdi, [r12 + 8]
    mov rsi, QWORD PTR [r12]
    mov rdx, QWORD PTR [rsp + 32]
    call p_utf8_offset
    mov r14, rax
    lea rdi, [r12 + 8]
    mov rsi, QWORD PTR [r12]
    mov rdx, r15
    call p_utf8_offset
    mov rsi, rax
    sub rsi, r14
    lea rdi, [r12 + r14 + 8]
    call p_text_from
    mov r12, rax
    xor r14d, r14d
    cmp QWORD PTR [r13], 0
    je .Ly_text_search_empty
.Ly_text_search_loop:
    mov rdi, r12
    mov rsi, r13
    mov rdx, r14
    call p_text_find
    cmp rax, -1
    je .Ly_text_search_done
    mov r14, rax
    lea rdi, [r12 + 8]
    mov rsi, rax
    call p_utf8_count
    add rax, QWORD PTR [rsp + 32]
    mov QWORD PTR [rsp + 24], rax
    inc QWORD PTR [rsp + 16]
    cmp QWORD PTR [rsp], 1
    je .Ly_text_search_done
    cmp QWORD PTR [rsp], 2
    je .Ly_text_search_done
    cmp QWORD PTR [rsp], 0
    jne 1f
    add r14, QWORD PTR [r13]
    jmp .Ly_text_search_loop
1:  inc r14
    jmp .Ly_text_search_loop
.Ly_text_search_empty:
    mov rax, r15
    sub rax, QWORD PTR [rsp + 32]
    inc rax
    mov QWORD PTR [rsp + 16], rax
    mov rax, QWORD PTR [rsp + 32]
    cmp QWORD PTR [rsp], 3
    jb 1f
    mov rax, r15
1:  mov QWORD PTR [rsp + 24], rax
.Ly_text_search_done:
    mov rdx, QWORD PTR [rsp + 24]
    cmp QWORD PTR [rsp], 0
    jne 1f
    mov rdx, QWORD PTR [rsp + 16]
    jmp 2f
1:  cmp rdx, -1
    jne 2f
    cmp QWORD PTR [rsp], 1
    je 3f
    cmp QWORD PTR [rsp], 4
    jne 2f
3:  lea rdi, [rip + p_y_R211]
    lea rsi, [rip + p_y_remove_msg]
    jmp p_y_fault
2:  mov eax, TAG_INT
    add rsp, 64
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# Recursively reject mutable keys, including those nested in tuple/record captures.
    Y_FUNC p_y_hashable
    cmp rdi, TAG_LIST
    je p_y_type
    cmp rdi, TAG_DICT
    je p_y_type
    cmp rdi, TAG_SET
    je p_y_type
    cmp rdi, TAG_TUPLE
    je 1f
    cmp rdi, TAG_RECORD
    je 1f
    cmp rdi, TAG_FUNC
    je 2f
    ret
1:  mov rcx, QWORD PTR [rsi]
    mov rsi, QWORD PTR [rsi + 16]
    jmp 3f
2:  mov rcx, QWORD PTR [rsi + 16]
    mov rsi, QWORD PTR [rsi + 24]
3:  push rbx
    push r12
    push r13
    mov rbx, rsi
    mov r12, rcx
    xor r13d, r13d
4:  cmp r13, r12
    jae 5f
    mov rax, r13
    shl rax, 4
    mov rdi, QWORD PTR [rbx + rax]
    mov rsi, QWORD PTR [rbx + rax + 8]
    call p_y_hashable
    inc r13
    jmp 4b
5:  pop r13
    pop r12
    pop rbx
    ret

    .section .rodata.p_y_nonprintable,"a",@progbits
    .balign 8
p_y_nonprintable:
    .long 0x0000, 0x001f
    .long 0x007f, 0x00a0
    .long 0x00ad, 0x00ad
    .long 0x0378, 0x0379
    .long 0x0380, 0x0383
    .long 0x038b, 0x038b
    .long 0x038d, 0x038d
    .long 0x03a2, 0x03a2
    .long 0x0530, 0x0530
    .long 0x0557, 0x0558
    .long 0x058b, 0x058c
    .long 0x0590, 0x0590
    .long 0x05c8, 0x05cf
    .long 0x05eb, 0x05ee
    .long 0x05f5, 0x0605
    .long 0x061c, 0x061c
    .long 0x06dd, 0x06dd
    .long 0x070e, 0x070f
    .long 0x074b, 0x074c
    .long 0x07b2, 0x07bf
    .long 0x07fb, 0x07fc
    .long 0x082e, 0x082f
    .long 0x083f, 0x083f
    .long 0x085c, 0x085d
    .long 0x085f, 0x085f
    .long 0x086b, 0x086f
    .long 0x088f, 0x0897
    .long 0x08e2, 0x08e2
    .long 0x0984, 0x0984
    .long 0x098d, 0x098e
    .long 0x0991, 0x0992
    .long 0x09a9, 0x09a9
    .long 0x09b1, 0x09b1
    .long 0x09b3, 0x09b5
    .long 0x09ba, 0x09bb
    .long 0x09c5, 0x09c6
    .long 0x09c9, 0x09ca
    .long 0x09cf, 0x09d6
    .long 0x09d8, 0x09db
    .long 0x09de, 0x09de
    .long 0x09e4, 0x09e5
    .long 0x09ff, 0x0a00
    .long 0x0a04, 0x0a04
    .long 0x0a0b, 0x0a0e
    .long 0x0a11, 0x0a12
    .long 0x0a29, 0x0a29
    .long 0x0a31, 0x0a31
    .long 0x0a34, 0x0a34
    .long 0x0a37, 0x0a37
    .long 0x0a3a, 0x0a3b
    .long 0x0a3d, 0x0a3d
    .long 0x0a43, 0x0a46
    .long 0x0a49, 0x0a4a
    .long 0x0a4e, 0x0a50
    .long 0x0a52, 0x0a58
    .long 0x0a5d, 0x0a5d
    .long 0x0a5f, 0x0a65
    .long 0x0a77, 0x0a80
    .long 0x0a84, 0x0a84
    .long 0x0a8e, 0x0a8e
    .long 0x0a92, 0x0a92
    .long 0x0aa9, 0x0aa9
    .long 0x0ab1, 0x0ab1
    .long 0x0ab4, 0x0ab4
    .long 0x0aba, 0x0abb
    .long 0x0ac6, 0x0ac6
    .long 0x0aca, 0x0aca
    .long 0x0ace, 0x0acf
    .long 0x0ad1, 0x0adf
    .long 0x0ae4, 0x0ae5
    .long 0x0af2, 0x0af8
    .long 0x0b00, 0x0b00
    .long 0x0b04, 0x0b04
    .long 0x0b0d, 0x0b0e
    .long 0x0b11, 0x0b12
    .long 0x0b29, 0x0b29
    .long 0x0b31, 0x0b31
    .long 0x0b34, 0x0b34
    .long 0x0b3a, 0x0b3b
    .long 0x0b45, 0x0b46
    .long 0x0b49, 0x0b4a
    .long 0x0b4e, 0x0b54
    .long 0x0b58, 0x0b5b
    .long 0x0b5e, 0x0b5e
    .long 0x0b64, 0x0b65
    .long 0x0b78, 0x0b81
    .long 0x0b84, 0x0b84
    .long 0x0b8b, 0x0b8d
    .long 0x0b91, 0x0b91
    .long 0x0b96, 0x0b98
    .long 0x0b9b, 0x0b9b
    .long 0x0b9d, 0x0b9d
    .long 0x0ba0, 0x0ba2
    .long 0x0ba5, 0x0ba7
    .long 0x0bab, 0x0bad
    .long 0x0bba, 0x0bbd
    .long 0x0bc3, 0x0bc5
    .long 0x0bc9, 0x0bc9
    .long 0x0bce, 0x0bcf
    .long 0x0bd1, 0x0bd6
    .long 0x0bd8, 0x0be5
    .long 0x0bfb, 0x0bff
    .long 0x0c0d, 0x0c0d
    .long 0x0c11, 0x0c11
    .long 0x0c29, 0x0c29
    .long 0x0c3a, 0x0c3b
    .long 0x0c45, 0x0c45
    .long 0x0c49, 0x0c49
    .long 0x0c4e, 0x0c54
    .long 0x0c57, 0x0c57
    .long 0x0c5b, 0x0c5c
    .long 0x0c5e, 0x0c5f
    .long 0x0c64, 0x0c65
    .long 0x0c70, 0x0c76
    .long 0x0c8d, 0x0c8d
    .long 0x0c91, 0x0c91
    .long 0x0ca9, 0x0ca9
    .long 0x0cb4, 0x0cb4
    .long 0x0cba, 0x0cbb
    .long 0x0cc5, 0x0cc5
    .long 0x0cc9, 0x0cc9
    .long 0x0cce, 0x0cd4
    .long 0x0cd7, 0x0cdc
    .long 0x0cdf, 0x0cdf
    .long 0x0ce4, 0x0ce5
    .long 0x0cf0, 0x0cf0
    .long 0x0cf4, 0x0cff
    .long 0x0d0d, 0x0d0d
    .long 0x0d11, 0x0d11
    .long 0x0d45, 0x0d45
    .long 0x0d49, 0x0d49
    .long 0x0d50, 0x0d53
    .long 0x0d64, 0x0d65
    .long 0x0d80, 0x0d80
    .long 0x0d84, 0x0d84
    .long 0x0d97, 0x0d99
    .long 0x0db2, 0x0db2
    .long 0x0dbc, 0x0dbc
    .long 0x0dbe, 0x0dbf
    .long 0x0dc7, 0x0dc9
    .long 0x0dcb, 0x0dce
    .long 0x0dd5, 0x0dd5
    .long 0x0dd7, 0x0dd7
    .long 0x0de0, 0x0de5
    .long 0x0df0, 0x0df1
    .long 0x0df5, 0x0e00
    .long 0x0e3b, 0x0e3e
    .long 0x0e5c, 0x0e80
    .long 0x0e83, 0x0e83
    .long 0x0e85, 0x0e85
    .long 0x0e8b, 0x0e8b
    .long 0x0ea4, 0x0ea4
    .long 0x0ea6, 0x0ea6
    .long 0x0ebe, 0x0ebf
    .long 0x0ec5, 0x0ec5
    .long 0x0ec7, 0x0ec7
    .long 0x0ecf, 0x0ecf
    .long 0x0eda, 0x0edb
    .long 0x0ee0, 0x0eff
    .long 0x0f48, 0x0f48
    .long 0x0f6d, 0x0f70
    .long 0x0f98, 0x0f98
    .long 0x0fbd, 0x0fbd
    .long 0x0fcd, 0x0fcd
    .long 0x0fdb, 0x0fff
    .long 0x10c6, 0x10c6
    .long 0x10c8, 0x10cc
    .long 0x10ce, 0x10cf
    .long 0x1249, 0x1249
    .long 0x124e, 0x124f
    .long 0x1257, 0x1257
    .long 0x1259, 0x1259
    .long 0x125e, 0x125f
    .long 0x1289, 0x1289
    .long 0x128e, 0x128f
    .long 0x12b1, 0x12b1
    .long 0x12b6, 0x12b7
    .long 0x12bf, 0x12bf
    .long 0x12c1, 0x12c1
    .long 0x12c6, 0x12c7
    .long 0x12d7, 0x12d7
    .long 0x1311, 0x1311
    .long 0x1316, 0x1317
    .long 0x135b, 0x135c
    .long 0x137d, 0x137f
    .long 0x139a, 0x139f
    .long 0x13f6, 0x13f7
    .long 0x13fe, 0x13ff
    .long 0x1680, 0x1680
    .long 0x169d, 0x169f
    .long 0x16f9, 0x16ff
    .long 0x1716, 0x171e
    .long 0x1737, 0x173f
    .long 0x1754, 0x175f
    .long 0x176d, 0x176d
    .long 0x1771, 0x1771
    .long 0x1774, 0x177f
    .long 0x17de, 0x17df
    .long 0x17ea, 0x17ef
    .long 0x17fa, 0x17ff
    .long 0x180e, 0x180e
    .long 0x181a, 0x181f
    .long 0x1879, 0x187f
    .long 0x18ab, 0x18af
    .long 0x18f6, 0x18ff
    .long 0x191f, 0x191f
    .long 0x192c, 0x192f
    .long 0x193c, 0x193f
    .long 0x1941, 0x1943
    .long 0x196e, 0x196f
    .long 0x1975, 0x197f
    .long 0x19ac, 0x19af
    .long 0x19ca, 0x19cf
    .long 0x19db, 0x19dd
    .long 0x1a1c, 0x1a1d
    .long 0x1a5f, 0x1a5f
    .long 0x1a7d, 0x1a7e
    .long 0x1a8a, 0x1a8f
    .long 0x1a9a, 0x1a9f
    .long 0x1aae, 0x1aaf
    .long 0x1acf, 0x1aff
    .long 0x1b4d, 0x1b4f
    .long 0x1b7f, 0x1b7f
    .long 0x1bf4, 0x1bfb
    .long 0x1c38, 0x1c3a
    .long 0x1c4a, 0x1c4c
    .long 0x1c89, 0x1c8f
    .long 0x1cbb, 0x1cbc
    .long 0x1cc8, 0x1ccf
    .long 0x1cfb, 0x1cff
    .long 0x1f16, 0x1f17
    .long 0x1f1e, 0x1f1f
    .long 0x1f46, 0x1f47
    .long 0x1f4e, 0x1f4f
    .long 0x1f58, 0x1f58
    .long 0x1f5a, 0x1f5a
    .long 0x1f5c, 0x1f5c
    .long 0x1f5e, 0x1f5e
    .long 0x1f7e, 0x1f7f
    .long 0x1fb5, 0x1fb5
    .long 0x1fc5, 0x1fc5
    .long 0x1fd4, 0x1fd5
    .long 0x1fdc, 0x1fdc
    .long 0x1ff0, 0x1ff1
    .long 0x1ff5, 0x1ff5
    .long 0x1fff, 0x200f
    .long 0x2028, 0x202f
    .long 0x205f, 0x206f
    .long 0x2072, 0x2073
    .long 0x208f, 0x208f
    .long 0x209d, 0x209f
    .long 0x20c1, 0x20cf
    .long 0x20f1, 0x20ff
    .long 0x218c, 0x218f
    .long 0x2427, 0x243f
    .long 0x244b, 0x245f
    .long 0x2b74, 0x2b75
    .long 0x2b96, 0x2b96
    .long 0x2cf4, 0x2cf8
    .long 0x2d26, 0x2d26
    .long 0x2d28, 0x2d2c
    .long 0x2d2e, 0x2d2f
    .long 0x2d68, 0x2d6e
    .long 0x2d71, 0x2d7e
    .long 0x2d97, 0x2d9f
    .long 0x2da7, 0x2da7
    .long 0x2daf, 0x2daf
    .long 0x2db7, 0x2db7
    .long 0x2dbf, 0x2dbf
    .long 0x2dc7, 0x2dc7
    .long 0x2dcf, 0x2dcf
    .long 0x2dd7, 0x2dd7
    .long 0x2ddf, 0x2ddf
    .long 0x2e5e, 0x2e7f
    .long 0x2e9a, 0x2e9a
    .long 0x2ef4, 0x2eff
    .long 0x2fd6, 0x2fef
    .long 0x3000, 0x3000
    .long 0x3040, 0x3040
    .long 0x3097, 0x3098
    .long 0x3100, 0x3104
    .long 0x3130, 0x3130
    .long 0x318f, 0x318f
    .long 0x31e4, 0x31ee
    .long 0x321f, 0x321f
    .long 0xa48d, 0xa48f
    .long 0xa4c7, 0xa4cf
    .long 0xa62c, 0xa63f
    .long 0xa6f8, 0xa6ff
    .long 0xa7cb, 0xa7cf
    .long 0xa7d2, 0xa7d2
    .long 0xa7d4, 0xa7d4
    .long 0xa7da, 0xa7f1
    .long 0xa82d, 0xa82f
    .long 0xa83a, 0xa83f
    .long 0xa878, 0xa87f
    .long 0xa8c6, 0xa8cd
    .long 0xa8da, 0xa8df
    .long 0xa954, 0xa95e
    .long 0xa97d, 0xa97f
    .long 0xa9ce, 0xa9ce
    .long 0xa9da, 0xa9dd
    .long 0xa9ff, 0xa9ff
    .long 0xaa37, 0xaa3f
    .long 0xaa4e, 0xaa4f
    .long 0xaa5a, 0xaa5b
    .long 0xaac3, 0xaada
    .long 0xaaf7, 0xab00
    .long 0xab07, 0xab08
    .long 0xab0f, 0xab10
    .long 0xab17, 0xab1f
    .long 0xab27, 0xab27
    .long 0xab2f, 0xab2f
    .long 0xab6c, 0xab6f
    .long 0xabee, 0xabef
    .long 0xabfa, 0xabff
    .long 0xd7a4, 0xd7af
    .long 0xd7c7, 0xd7ca
    .long 0xd7fc, 0xd7ff
    .long 0xe000, 0xf8ff
    .long 0xfa6e, 0xfa6f
    .long 0xfada, 0xfaff
    .long 0xfb07, 0xfb12
    .long 0xfb18, 0xfb1c
    .long 0xfb37, 0xfb37
    .long 0xfb3d, 0xfb3d
    .long 0xfb3f, 0xfb3f
    .long 0xfb42, 0xfb42
    .long 0xfb45, 0xfb45
    .long 0xfbc3, 0xfbd2
    .long 0xfd90, 0xfd91
    .long 0xfdc8, 0xfdce
    .long 0xfdd0, 0xfdef
    .long 0xfe1a, 0xfe1f
    .long 0xfe53, 0xfe53
    .long 0xfe67, 0xfe67
    .long 0xfe6c, 0xfe6f
    .long 0xfe75, 0xfe75
    .long 0xfefd, 0xff00
    .long 0xffbf, 0xffc1
    .long 0xffc8, 0xffc9
    .long 0xffd0, 0xffd1
    .long 0xffd8, 0xffd9
    .long 0xffdd, 0xffdf
    .long 0xffe7, 0xffe7
    .long 0xffef, 0xfffb
    .long 0xfffe, 0xffff
    .long 0x1000c, 0x1000c
    .long 0x10027, 0x10027
    .long 0x1003b, 0x1003b
    .long 0x1003e, 0x1003e
    .long 0x1004e, 0x1004f
    .long 0x1005e, 0x1007f
    .long 0x100fb, 0x100ff
    .long 0x10103, 0x10106
    .long 0x10134, 0x10136
    .long 0x1018f, 0x1018f
    .long 0x1019d, 0x1019f
    .long 0x101a1, 0x101cf
    .long 0x101fe, 0x1027f
    .long 0x1029d, 0x1029f
    .long 0x102d1, 0x102df
    .long 0x102fc, 0x102ff
    .long 0x10324, 0x1032c
    .long 0x1034b, 0x1034f
    .long 0x1037b, 0x1037f
    .long 0x1039e, 0x1039e
    .long 0x103c4, 0x103c7
    .long 0x103d6, 0x103ff
    .long 0x1049e, 0x1049f
    .long 0x104aa, 0x104af
    .long 0x104d4, 0x104d7
    .long 0x104fc, 0x104ff
    .long 0x10528, 0x1052f
    .long 0x10564, 0x1056e
    .long 0x1057b, 0x1057b
    .long 0x1058b, 0x1058b
    .long 0x10593, 0x10593
    .long 0x10596, 0x10596
    .long 0x105a2, 0x105a2
    .long 0x105b2, 0x105b2
    .long 0x105ba, 0x105ba
    .long 0x105bd, 0x105ff
    .long 0x10737, 0x1073f
    .long 0x10756, 0x1075f
    .long 0x10768, 0x1077f
    .long 0x10786, 0x10786
    .long 0x107b1, 0x107b1
    .long 0x107bb, 0x107ff
    .long 0x10806, 0x10807
    .long 0x10809, 0x10809
    .long 0x10836, 0x10836
    .long 0x10839, 0x1083b
    .long 0x1083d, 0x1083e
    .long 0x10856, 0x10856
    .long 0x1089f, 0x108a6
    .long 0x108b0, 0x108df
    .long 0x108f3, 0x108f3
    .long 0x108f6, 0x108fa
    .long 0x1091c, 0x1091e
    .long 0x1093a, 0x1093e
    .long 0x10940, 0x1097f
    .long 0x109b8, 0x109bb
    .long 0x109d0, 0x109d1
    .long 0x10a04, 0x10a04
    .long 0x10a07, 0x10a0b
    .long 0x10a14, 0x10a14
    .long 0x10a18, 0x10a18
    .long 0x10a36, 0x10a37
    .long 0x10a3b, 0x10a3e
    .long 0x10a49, 0x10a4f
    .long 0x10a59, 0x10a5f
    .long 0x10aa0, 0x10abf
    .long 0x10ae7, 0x10aea
    .long 0x10af7, 0x10aff
    .long 0x10b36, 0x10b38
    .long 0x10b56, 0x10b57
    .long 0x10b73, 0x10b77
    .long 0x10b92, 0x10b98
    .long 0x10b9d, 0x10ba8
    .long 0x10bb0, 0x10bff
    .long 0x10c49, 0x10c7f
    .long 0x10cb3, 0x10cbf
    .long 0x10cf3, 0x10cf9
    .long 0x10d28, 0x10d2f
    .long 0x10d3a, 0x10e5f
    .long 0x10e7f, 0x10e7f
    .long 0x10eaa, 0x10eaa
    .long 0x10eae, 0x10eaf
    .long 0x10eb2, 0x10efc
    .long 0x10f28, 0x10f2f
    .long 0x10f5a, 0x10f6f
    .long 0x10f8a, 0x10faf
    .long 0x10fcc, 0x10fdf
    .long 0x10ff7, 0x10fff
    .long 0x1104e, 0x11051
    .long 0x11076, 0x1107e
    .long 0x110bd, 0x110bd
    .long 0x110c3, 0x110cf
    .long 0x110e9, 0x110ef
    .long 0x110fa, 0x110ff
    .long 0x11135, 0x11135
    .long 0x11148, 0x1114f
    .long 0x11177, 0x1117f
    .long 0x111e0, 0x111e0
    .long 0x111f5, 0x111ff
    .long 0x11212, 0x11212
    .long 0x11242, 0x1127f
    .long 0x11287, 0x11287
    .long 0x11289, 0x11289
    .long 0x1128e, 0x1128e
    .long 0x1129e, 0x1129e
    .long 0x112aa, 0x112af
    .long 0x112eb, 0x112ef
    .long 0x112fa, 0x112ff
    .long 0x11304, 0x11304
    .long 0x1130d, 0x1130e
    .long 0x11311, 0x11312
    .long 0x11329, 0x11329
    .long 0x11331, 0x11331
    .long 0x11334, 0x11334
    .long 0x1133a, 0x1133a
    .long 0x11345, 0x11346
    .long 0x11349, 0x1134a
    .long 0x1134e, 0x1134f
    .long 0x11351, 0x11356
    .long 0x11358, 0x1135c
    .long 0x11364, 0x11365
    .long 0x1136d, 0x1136f
    .long 0x11375, 0x113ff
    .long 0x1145c, 0x1145c
    .long 0x11462, 0x1147f
    .long 0x114c8, 0x114cf
    .long 0x114da, 0x1157f
    .long 0x115b6, 0x115b7
    .long 0x115de, 0x115ff
    .long 0x11645, 0x1164f
    .long 0x1165a, 0x1165f
    .long 0x1166d, 0x1167f
    .long 0x116ba, 0x116bf
    .long 0x116ca, 0x116ff
    .long 0x1171b, 0x1171c
    .long 0x1172c, 0x1172f
    .long 0x11747, 0x117ff
    .long 0x1183c, 0x1189f
    .long 0x118f3, 0x118fe
    .long 0x11907, 0x11908
    .long 0x1190a, 0x1190b
    .long 0x11914, 0x11914
    .long 0x11917, 0x11917
    .long 0x11936, 0x11936
    .long 0x11939, 0x1193a
    .long 0x11947, 0x1194f
    .long 0x1195a, 0x1199f
    .long 0x119a8, 0x119a9
    .long 0x119d8, 0x119d9
    .long 0x119e5, 0x119ff
    .long 0x11a48, 0x11a4f
    .long 0x11aa3, 0x11aaf
    .long 0x11af9, 0x11aff
    .long 0x11b0a, 0x11bff
    .long 0x11c09, 0x11c09
    .long 0x11c37, 0x11c37
    .long 0x11c46, 0x11c4f
    .long 0x11c6d, 0x11c6f
    .long 0x11c90, 0x11c91
    .long 0x11ca8, 0x11ca8
    .long 0x11cb7, 0x11cff
    .long 0x11d07, 0x11d07
    .long 0x11d0a, 0x11d0a
    .long 0x11d37, 0x11d39
    .long 0x11d3b, 0x11d3b
    .long 0x11d3e, 0x11d3e
    .long 0x11d48, 0x11d4f
    .long 0x11d5a, 0x11d5f
    .long 0x11d66, 0x11d66
    .long 0x11d69, 0x11d69
    .long 0x11d8f, 0x11d8f
    .long 0x11d92, 0x11d92
    .long 0x11d99, 0x11d9f
    .long 0x11daa, 0x11edf
    .long 0x11ef9, 0x11eff
    .long 0x11f11, 0x11f11
    .long 0x11f3b, 0x11f3d
    .long 0x11f5a, 0x11faf
    .long 0x11fb1, 0x11fbf
    .long 0x11ff2, 0x11ffe
    .long 0x1239a, 0x123ff
    .long 0x1246f, 0x1246f
    .long 0x12475, 0x1247f
    .long 0x12544, 0x12f8f
    .long 0x12ff3, 0x12fff
    .long 0x13430, 0x1343f
    .long 0x13456, 0x143ff
    .long 0x14647, 0x167ff
    .long 0x16a39, 0x16a3f
    .long 0x16a5f, 0x16a5f
    .long 0x16a6a, 0x16a6d
    .long 0x16abf, 0x16abf
    .long 0x16aca, 0x16acf
    .long 0x16aee, 0x16aef
    .long 0x16af6, 0x16aff
    .long 0x16b46, 0x16b4f
    .long 0x16b5a, 0x16b5a
    .long 0x16b62, 0x16b62
    .long 0x16b78, 0x16b7c
    .long 0x16b90, 0x16e3f
    .long 0x16e9b, 0x16eff
    .long 0x16f4b, 0x16f4e
    .long 0x16f88, 0x16f8e
    .long 0x16fa0, 0x16fdf
    .long 0x16fe5, 0x16fef
    .long 0x16ff2, 0x16fff
    .long 0x187f8, 0x187ff
    .long 0x18cd6, 0x18cff
    .long 0x18d09, 0x1afef
    .long 0x1aff4, 0x1aff4
    .long 0x1affc, 0x1affc
    .long 0x1afff, 0x1afff
    .long 0x1b123, 0x1b131
    .long 0x1b133, 0x1b14f
    .long 0x1b153, 0x1b154
    .long 0x1b156, 0x1b163
    .long 0x1b168, 0x1b16f
    .long 0x1b2fc, 0x1bbff
    .long 0x1bc6b, 0x1bc6f
    .long 0x1bc7d, 0x1bc7f
    .long 0x1bc89, 0x1bc8f
    .long 0x1bc9a, 0x1bc9b
    .long 0x1bca0, 0x1ceff
    .long 0x1cf2e, 0x1cf2f
    .long 0x1cf47, 0x1cf4f
    .long 0x1cfc4, 0x1cfff
    .long 0x1d0f6, 0x1d0ff
    .long 0x1d127, 0x1d128
    .long 0x1d173, 0x1d17a
    .long 0x1d1eb, 0x1d1ff
    .long 0x1d246, 0x1d2bf
    .long 0x1d2d4, 0x1d2df
    .long 0x1d2f4, 0x1d2ff
    .long 0x1d357, 0x1d35f
    .long 0x1d379, 0x1d3ff
    .long 0x1d455, 0x1d455
    .long 0x1d49d, 0x1d49d
    .long 0x1d4a0, 0x1d4a1
    .long 0x1d4a3, 0x1d4a4
    .long 0x1d4a7, 0x1d4a8
    .long 0x1d4ad, 0x1d4ad
    .long 0x1d4ba, 0x1d4ba
    .long 0x1d4bc, 0x1d4bc
    .long 0x1d4c4, 0x1d4c4
    .long 0x1d506, 0x1d506
    .long 0x1d50b, 0x1d50c
    .long 0x1d515, 0x1d515
    .long 0x1d51d, 0x1d51d
    .long 0x1d53a, 0x1d53a
    .long 0x1d53f, 0x1d53f
    .long 0x1d545, 0x1d545
    .long 0x1d547, 0x1d549
    .long 0x1d551, 0x1d551
    .long 0x1d6a6, 0x1d6a7
    .long 0x1d7cc, 0x1d7cd
    .long 0x1da8c, 0x1da9a
    .long 0x1daa0, 0x1daa0
    .long 0x1dab0, 0x1deff
    .long 0x1df1f, 0x1df24
    .long 0x1df2b, 0x1dfff
    .long 0x1e007, 0x1e007
    .long 0x1e019, 0x1e01a
    .long 0x1e022, 0x1e022
    .long 0x1e025, 0x1e025
    .long 0x1e02b, 0x1e02f
    .long 0x1e06e, 0x1e08e
    .long 0x1e090, 0x1e0ff
    .long 0x1e12d, 0x1e12f
    .long 0x1e13e, 0x1e13f
    .long 0x1e14a, 0x1e14d
    .long 0x1e150, 0x1e28f
    .long 0x1e2af, 0x1e2bf
    .long 0x1e2fa, 0x1e2fe
    .long 0x1e300, 0x1e4cf
    .long 0x1e4fa, 0x1e7df
    .long 0x1e7e7, 0x1e7e7
    .long 0x1e7ec, 0x1e7ec
    .long 0x1e7ef, 0x1e7ef
    .long 0x1e7ff, 0x1e7ff
    .long 0x1e8c5, 0x1e8c6
    .long 0x1e8d7, 0x1e8ff
    .long 0x1e94c, 0x1e94f
    .long 0x1e95a, 0x1e95d
    .long 0x1e960, 0x1ec70
    .long 0x1ecb5, 0x1ed00
    .long 0x1ed3e, 0x1edff
    .long 0x1ee04, 0x1ee04
    .long 0x1ee20, 0x1ee20
    .long 0x1ee23, 0x1ee23
    .long 0x1ee25, 0x1ee26
    .long 0x1ee28, 0x1ee28
    .long 0x1ee33, 0x1ee33
    .long 0x1ee38, 0x1ee38
    .long 0x1ee3a, 0x1ee3a
    .long 0x1ee3c, 0x1ee41
    .long 0x1ee43, 0x1ee46
    .long 0x1ee48, 0x1ee48
    .long 0x1ee4a, 0x1ee4a
    .long 0x1ee4c, 0x1ee4c
    .long 0x1ee50, 0x1ee50
    .long 0x1ee53, 0x1ee53
    .long 0x1ee55, 0x1ee56
    .long 0x1ee58, 0x1ee58
    .long 0x1ee5a, 0x1ee5a
    .long 0x1ee5c, 0x1ee5c
    .long 0x1ee5e, 0x1ee5e
    .long 0x1ee60, 0x1ee60
    .long 0x1ee63, 0x1ee63
    .long 0x1ee65, 0x1ee66
    .long 0x1ee6b, 0x1ee6b
    .long 0x1ee73, 0x1ee73
    .long 0x1ee78, 0x1ee78
    .long 0x1ee7d, 0x1ee7d
    .long 0x1ee7f, 0x1ee7f
    .long 0x1ee8a, 0x1ee8a
    .long 0x1ee9c, 0x1eea0
    .long 0x1eea4, 0x1eea4
    .long 0x1eeaa, 0x1eeaa
    .long 0x1eebc, 0x1eeef
    .long 0x1eef2, 0x1efff
    .long 0x1f02c, 0x1f02f
    .long 0x1f094, 0x1f09f
    .long 0x1f0af, 0x1f0b0
    .long 0x1f0c0, 0x1f0c0
    .long 0x1f0d0, 0x1f0d0
    .long 0x1f0f6, 0x1f0ff
    .long 0x1f1ae, 0x1f1e5
    .long 0x1f203, 0x1f20f
    .long 0x1f23c, 0x1f23f
    .long 0x1f249, 0x1f24f
    .long 0x1f252, 0x1f25f
    .long 0x1f266, 0x1f2ff
    .long 0x1f6d8, 0x1f6db
    .long 0x1f6ed, 0x1f6ef
    .long 0x1f6fd, 0x1f6ff
    .long 0x1f777, 0x1f77a
    .long 0x1f7da, 0x1f7df
    .long 0x1f7ec, 0x1f7ef
    .long 0x1f7f1, 0x1f7ff
    .long 0x1f80c, 0x1f80f
    .long 0x1f848, 0x1f84f
    .long 0x1f85a, 0x1f85f
    .long 0x1f888, 0x1f88f
    .long 0x1f8ae, 0x1f8af
    .long 0x1f8b2, 0x1f8ff
    .long 0x1fa54, 0x1fa5f
    .long 0x1fa6e, 0x1fa6f
    .long 0x1fa7d, 0x1fa7f
    .long 0x1fa89, 0x1fa8f
    .long 0x1fabe, 0x1fabe
    .long 0x1fac6, 0x1facd
    .long 0x1fadc, 0x1fadf
    .long 0x1fae9, 0x1faef
    .long 0x1faf9, 0x1faff
    .long 0x1fb93, 0x1fb93
    .long 0x1fbcb, 0x1fbef
    .long 0x1fbfa, 0x1ffff
    .long 0x2a6e0, 0x2a6ff
    .long 0x2b73a, 0x2b73f
    .long 0x2b81e, 0x2b81f
    .long 0x2cea2, 0x2ceaf
    .long 0x2ebe1, 0x2ebef
    .long 0x2ee5e, 0x2f7ff
    .long 0x2fa1e, 0x2ffff
    .long 0x3134b, 0x3134f
    .long 0x323b0, 0xe00ff
    .long 0xe01f0, 0x10ffff

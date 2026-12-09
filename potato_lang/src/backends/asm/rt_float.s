# =====================================================================================
#  PotatoLang x86-64 runtime, part 2 of 6: NUMBERS, TEXT, AND POWERS                 🥔
#
#  Here live the big numbers (bignums), the shortest way to write a double (Dragon4,
#  the same method Rust uses), the reader that turns text into numbers (correctly
#  rounded, bit by bit), and the power and remainder functions.
#
#  Doubles are plain 64-bit patterns. We take them apart with shifts and masks:
#  sign (bit 63), exponent (bits 52..62), fraction (bits 0..51).
#  Bignums are arrays of 64-bit "limbs" (least significant first), see below.
#  Only baseline x86-64 is used: integer ops, SSE2 (sqrt, compares), x87 (pow, fmod).
# =====================================================================================

# ==================================================================================
#  Constant texts and constant numbers
# ==================================================================================
    TEXTLIT t_flt_nan, "NaN"
    TEXTLIT t_flt_inf, "inf"
    TEXTLIT t_flt_zero_dot, "0."
    TEXTLIT t_flt_dot0, ".0"

    .section .rodata.flt_pow5,"a",@progbits
    .balign 8
flt_pow5:                            # 5^0 .. 5^26 (5^27 is the big step, see big_mul_pow5)
    .quad 1, 5, 25
    .quad 125, 625, 3125
    .quad 15625, 78125, 390625
    .quad 1953125, 9765625, 48828125
    .quad 244140625, 1220703125, 6103515625
    .quad 30517578125, 152587890625, 762939453125
    .quad 3814697265625, 19073486328125, 95367431640625
    .quad 476837158203125, 2384185791015625, 11920928955078125
    .quad 59604644775390625, 298023223876953125, 1490116119384765625

    .section .rodata.flt_consts,"a",@progbits
    .balign 8
flt_sqrt2:  .quad 0x3FF6A09E667F3BCD  # 1.4142135623730951
flt_half:   .quad 0x3FE0000000000000  # 0.5
flt_c1200:  .quad 0x4092C00000000000  # 1200.0 (clamp for the x87 power exponent)
flt_cm1200: .quad 0xC092C00000000000  # -1200.0

# ==================================================================================
#  Bignums. A bignum is a small array of 64-bit limbs, least significant first:
#     [+0]          how many limbs are used (the length)
#     [+8 + 8*i]    limb i
#  Invariant (every bignum keeps it): limbs past the length are zero, and the top
#  used limb is not zero. So zero is "length 0", and comparing two bignums only needs
#  the lengths and then the limbs from the top down.
#  Capacity: 128 limbs (8192 bits). The biggest number we ever build is about 4800 bits.
# ==================================================================================
    .equ BIG_BYTES, 1032                 # 8 bytes of length + 128 limbs

.macro FLT_BIG name
    .section .bss.\name,"aw",@nobits
    .balign 16
\name:
    .zero BIG_BYTES
.endm

    FLT_BIG flt_m                        # Dragon4 scratch (see flt_shortest)
    FLT_BIG flt_minus
    FLT_BIG flt_plus
    FLT_BIG flt_s
    FLT_BIG flt_s2
    FLT_BIG flt_s4
    FLT_BIG flt_s8
    FLT_BIG flt_t                        # temporary (M + PLUS, and 2M)
    FLT_BIG flt_pd                       # parse scratch (see flt_parse_body)
    FLT_BIG flt_pl
    FLT_BIG flt_p5
    FLT_BIG flt_pr
    FLT_BIG flt_pt

    .section .bss.flt_dig,"aw",@nobits   # shortest digits (raw values 0..9)
    .balign 16
flt_dig:    .zero 64
    .section .bss.flt_pdig,"aw",@nobits # parse digits (up to 800 + 1 sticky digit)
    .balign 16
flt_pdig:   .zero 832
    .section .bss.flt_pstate,"aw",@nobits
    .balign 16
flt_p_n:       .zero 8               # how many digits in flt_pdig
flt_p_e:       .zero 8               # decimal exponent: value = digits * 10^e
flt_p_fracd:   .zero 8               # how many digits came after the point
flt_p_expv:    .zero 8               # the exponent written after e/E (signed)
flt_p_sticky:  .zero 8               # 1 when a non-zero digit was cut off
flt_pneg:      .zero 8               # 1 when the exponent is negative (left = D)
flt_pe:        .zero 8               # power of two of the left bignum
flt_pleft:     .zero 8               # address of the left bignum for the comparison

# ----------------------------------------------------------------------------------
# big_set_u64(rdi = big, rsi = value): big = value
# ----------------------------------------------------------------------------------
    .section .text.big_set_u64,"ax",@progbits
big_set_u64:
    mov rcx, QWORD PTR [rdi]             # old length: limbs above limb 0 must be cleared
    mov QWORD PTR [rdi + 8], rsi         # limb 0 = value
    xor eax, eax
    test rsi, rsi
    setnz al                             # length = 1 for a non-zero value, else 0
    mov QWORD PTR [rdi], rax
    mov r8d, 1
1:  cmp r8, rcx                          # clear the old limbs 1 .. old length - 1
    jae 2f
    mov QWORD PTR [rdi + r8*8 + 8], 0
    inc r8
    jmp 1b
2:  ret

# ----------------------------------------------------------------------------------
# big_copy(rdi = dst, rsi = src): dst = src
# ----------------------------------------------------------------------------------
    .section .text.big_copy,"ax",@progbits
big_copy:
    push rbx                             # rbx holds dst (it is callee-saved)
    mov rbx, rdi                         # dst
    mov rcx, QWORD PTR [rsi]             # n = src length
    mov rdx, QWORD PTR [rbx]             # old dst length
    mov QWORD PTR [rbx], rcx
    lea rdi, [rbx + 8]
    lea rsi, [rsi + 8]
    rep movsq                            # copy n limbs
    mov rcx, QWORD PTR [rbx]             # n again
    cmp rdx, rcx
    jbe 1f                               # nothing left over from the old value
    lea rdi, [rbx + rcx*8 + 8]           # clear the old limbs above n
    mov rcx, rdx
    sub rcx, QWORD PTR [rbx]
    xor eax, eax
    rep stosq
1:  pop rbx
    ret

# ----------------------------------------------------------------------------------
# big_mul_small(rdi = big, rsi = m): big = big * m   (m is any 64-bit number)
# Each limb is multiplied by m with a 64x64->128 "mul", and the carry moves up.
# ----------------------------------------------------------------------------------
    .section .text.big_mul_small,"ax",@progbits
big_mul_small:
    test rsi, rsi
    jnz 1f
    mov rcx, QWORD PTR [rdi]             # times zero: clear everything
    mov QWORD PTR [rdi], 0
    lea rdi, [rdi + 8]
    xor eax, eax
    rep stosq
    ret
1:  mov r9, rsi                          # m
    mov r10, rdi                         # big
    mov rcx, QWORD PTR [rdi]             # n = length
    xor r8d, r8d                         # carry
    xor r11d, r11d                       # i = 0
2:  cmp r11, rcx
    jae 3f
    mov rax, QWORD PTR [r10 + r11*8 + 8]
    mul r9                               # rdx:rax = limb * m
    add rax, r8                          # + carry from the limb below
    adc rdx, 0
    mov QWORD PTR [r10 + r11*8 + 8], rax
    mov r8, rdx                          # carry for the next limb
    inc r11
    jmp 2b
3:  test r8, r8
    jz 4f
    mov QWORD PTR [r10 + rcx*8 + 8], r8  # a new top limb
    inc rcx
    mov QWORD PTR [r10], rcx
4:  ret

# ----------------------------------------------------------------------------------
# big_shl(rdi = big, rsi = k): big = big * 2^k
# First the whole limbs (k / 64), then the bits inside (k % 64). SHLD moves the high
# bits of the lower limb into the next one. We go from the top down, so no limb is
# read after it was overwritten.
# ----------------------------------------------------------------------------------
    .section .text.big_shl,"ax",@progbits
big_shl:
    push rbx
    push r12
    push r13
    mov rbx, rdi                         # big
    mov r12, rsi                         # k
    mov r8, QWORD PTR [rbx]              # n = length
    test r8, r8
    jz 9f                                # zero stays zero
    mov r13, r12
    shr r13, 6                           # w = k / 64, whole limbs
    mov ecx, r12d
    and ecx, 63                          # cl = b = k % 64, bits
    xor eax, eax
    mov rdx, QWORD PTR [rbx + r8*8]      # the top limb (index n-1)
    shld rax, rdx, cl                    # rax = top limb >> (64 - b): bits that spill over
    lea rdx, [r8 + r13]                  # new length without the spill
    test rax, rax
    jz 1f
    mov QWORD PTR [rbx + rdx*8 + 8], rax # the spill becomes a new top limb
    inc rdx
1:  mov QWORD PTR [rbx], rdx
    mov r9, r8
    dec r9                               # i = n - 1 (going down)
2:  test r9, r9
    jz 3f
    mov rax, QWORD PTR [rbx + r9*8 + 8]  # limb i
    mov rdx, QWORD PTR [rbx + r9*8]      # limb i - 1
    shld rax, rdx, cl                    # (limb i << b) | (limb i-1 >> (64-b))
    lea r10, [r9 + r13]
    mov QWORD PTR [rbx + r10*8 + 8], rax # goes to limb i + w
    dec r9
    jmp 2b
3:  mov rax, QWORD PTR [rbx + 8]         # limb 0 << b goes to limb w
    shl rax, cl
    mov QWORD PTR [rbx + r13*8 + 8], rax
    xor eax, eax
    xor r9d, r9d
4:  cmp r9, r13                          # the lowest w limbs are now zero
    jae 9f
    mov QWORD PTR [rbx + r9*8 + 8], rax
    inc r9
    jmp 4b
9:  pop r13
    pop r12
    pop rbx
    ret

# ----------------------------------------------------------------------------------
# big_mul_pow5(rdi = big, rsi = n): big = big * 5^n
# 5^27 fits in 64 bits, so we multiply by it as often as we can, then by the rest.
# ----------------------------------------------------------------------------------
    .section .text.big_mul_pow5,"ax",@progbits
big_mul_pow5:
    push rbx
    push r12
    sub rsp, 8
    mov rbx, rdi
    mov r12, rsi
1:  cmp r12, 27
    jb 2f
    mov rdi, rbx
    movabs rsi, 7450580596923828125      # 5^27
    call big_mul_small
    sub r12, 27
    jmp 1b
2:  test r12, r12
    jz 3f
    mov rdi, rbx
    lea rax, [rip + flt_pow5]
    mov rsi, QWORD PTR [rax + r12*8]     # 5^(n mod 27), n mod 27 < 27
    call big_mul_small
3:  add rsp, 8
    pop r12
    pop rbx
    ret

# ----------------------------------------------------------------------------------
# big_mul_pow10(rdi = big, rsi = n): big = big * 10^n  (= big * 5^n * 2^n)
# ----------------------------------------------------------------------------------
    .section .text.big_mul_pow10,"ax",@progbits
big_mul_pow10:
    push rbx
    push r12
    sub rsp, 8
    mov rbx, rdi
    mov r12, rsi
    call big_mul_pow5                    # rdi = big, rsi = n: already set
    mov rdi, rbx
    mov rsi, r12
    call big_shl
    add rsp, 8
    pop r12
    pop rbx
    ret

# ----------------------------------------------------------------------------------
# big_add(rdi = dst, rsi = src): dst = dst + src
# Walks both limb arrays with "adc"; limbs past a length are zero by the invariant.
# ----------------------------------------------------------------------------------
    .section .text.big_add,"ax",@progbits
big_add:
    push rbx
    push r12
    sub rsp, 8
    mov rbx, rdi
    mov r12, rsi
    mov rcx, QWORD PTR [rbx]             # n = the longer of the two lengths
    cmp rcx, QWORD PTR [r12]
    jae 1f
    mov rcx, QWORD PTR [r12]
1:  mov r10, rcx                         # loop counter (dec keeps the carry flag)
    test r10, r10                        # clears the carry flag
    jz 3f
    xor r9d, r9d                         # index
2:  mov rax, QWORD PTR [rbx + r9*8 + 8]
    adc rax, QWORD PTR [r12 + r9*8 + 8]
    mov QWORD PTR [rbx + r9*8 + 8], rax
    lea r9, [r9 + 1]                     # lea and dec leave the carry flag alone
    dec r10
    jnz 2b
3:  mov eax, 0                           # mov leaves the flags alone
    adc eax, 0                           # eax = the carry out of the top limb
    jz 4f
    mov QWORD PTR [rbx + rcx*8 + 8], 1   # a new top limb
    lea rax, [rcx + 1]
    mov QWORD PTR [rbx], rax
    jmp 5f
4:  mov QWORD PTR [rbx], rcx
5:  add rsp, 8
    pop r12
    pop rbx
    ret

# ----------------------------------------------------------------------------------
# big_add_small(rdi = big, rsi = v): big = big + v   (v is a small number, 0..2^64-1)
# ----------------------------------------------------------------------------------
    .section .text.big_add_small,"ax",@progbits
big_add_small:
    mov rcx, QWORD PTR [rdi]             # n = length
    test rcx, rcx
    jnz 1f
    test rsi, rsi                        # the number was zero
    jz 9f
    mov QWORD PTR [rdi + 8], rsi
    mov QWORD PTR [rdi], 1
    ret
1:  add QWORD PTR [rdi + 8], rsi         # limb 0 += v; the carry flag says if it wrapped
    jnc 9f
    mov r8d, 1                           # carry into limb 1, 2, ...
2:  cmp r8, rcx
    jae 3f
    add QWORD PTR [rdi + r8*8 + 8], 1
    jnc 9f
    inc r8
    jmp 2b
3:  mov QWORD PTR [rdi + rcx*8 + 8], 1   # ran past the top: a new top limb
    inc rcx
    mov QWORD PTR [rdi], rcx
9:  ret

# ----------------------------------------------------------------------------------
# big_sub(rdi = a, rsi = b): a = a - b   (the caller makes sure a >= b)
# ----------------------------------------------------------------------------------
    .section .text.big_sub,"ax",@progbits
big_sub:
    mov rcx, QWORD PTR [rdi]             # n = length of a (b is never longer)
    mov r10, rcx
    xor r9d, r9d                         # clears the borrow flag too
    test r10, r10
    jz 3f
2:  mov rax, QWORD PTR [rdi + r9*8 + 8]
    sbb rax, QWORD PTR [rsi + r9*8 + 8]
    mov QWORD PTR [rdi + r9*8 + 8], rax
    lea r9, [r9 + 1]
    dec r10
    jnz 2b
3:  test rcx, rcx                        # drop the zero limbs at the top
    jz 5f
    cmp QWORD PTR [rdi + rcx*8], 0       # the top limb is at index n-1 = byte offset n*8
    jne 5f
    dec rcx
    jmp 3b
5:  mov QWORD PTR [rdi], rcx
    ret

# ----------------------------------------------------------------------------------
# big_cmp(rdi = a, rsi = b) -> eax = -1 (a < b), 0 (equal), 1 (a > b)
# ----------------------------------------------------------------------------------
    .section .text.big_cmp,"ax",@progbits
big_cmp:
    mov rcx, QWORD PTR [rdi]
    mov rdx, QWORD PTR [rsi]
    cmp rcx, rdx
    jne 1f                               # lengths differ: the longer one is bigger
    mov r8, rcx                          # same length: compare limbs from the top
2:  test r8, r8
    jz 3f
    mov rax, QWORD PTR [rdi + r8*8]      # limb r8 - 1
    mov r9, QWORD PTR [rsi + r8*8]
    cmp rax, r9
    jne 4f
    dec r8
    jmp 2b
3:  xor eax, eax
    ret
4:  mov eax, -1                          # flags still come from "cmp rax, r9"
    mov ecx, 1
    cmova eax, ecx
    ret
1:  mov eax, -1                          # flags still come from "cmp rcx, rdx"
    mov ecx, 1
    cmova eax, ecx
    ret

# ==================================================================================
#  Shortest digits: Dragon4 in "shortest" mode, as Rust's flt2dec does it.
# ==================================================================================

# flt_shortest(rdi = bits of a positive, finite, non-zero double, rsi = digit buffer)
#   -> rax = how many digits, rdx = k, with value = 0.d1 d2 ... dn * 10^k
# The digits are stored as raw values 0..9 (not ASCII). The shortest digits that still
# read back as the same double are chosen, and the last one is rounded to the closest.
    .section .text.flt_shortest,"ax",@progbits
flt_shortest:
    push rbx
    push r12
    push r13
    push r14
    push r15
    push rbp
    sub rsp, 24                          # [rsp] = k, [rsp+8] = digit count
    mov r15, rsi                         # the digit buffer
    # ---- decode the double into mant, plus (minus is always 1), exp, inclusive
    mov rax, rdi
    shr rax, 52
    and eax, 0x7FF                       # E: the biased exponent
    mov rbx, rdi
    movabs rcx, 0x000FFFFFFFFFFFFF
    and rbx, rcx                         # F: the fraction bits
    test eax, eax
    jnz .Lflt_sh_normal
    # subnormal: mant = F*2, plus = 1, exp = -1075, and the interval ends are included
    lea r13, [rbx + rbx]
    mov r14d, 1
    mov r12, -1075
    mov ebp, 1
    jmp .Lflt_sh_decoded
.Lflt_sh_normal:
    mov rdx, rbx
    bts rdx, 52                          # m = F + 2^52 (the hidden bit)
    lea rcx, [rax - 1075]                # e = E - 1075
    xor ebp, ebp
    test dl, 1                           # the interval ends are included when m is even
    jnz 1f
    mov ebp, 1
1:  test rbx, rbx
    jnz .Lflt_sh_nonmin
    # the smallest normal of its binade: the gap below is half as big
    mov r13, rdx
    shl r13, 2                           # mant = m * 4
    mov r14d, 2                          # plus = 2
    lea r12, [rcx - 2]                   # exp = e - 2
    jmp .Lflt_sh_decoded
.Lflt_sh_nonmin:
    mov r13, rdx
    shl r13, 1                           # mant = m * 2
    mov r14d, 1                          # plus = 1
    lea r12, [rcx - 1]                   # exp = e - 1
.Lflt_sh_decoded:
    # ---- estimate k: 10^(k-1) < v <= 10^(k+1), from the bit length of mant+plus-1
    lea rax, [r13 + r14 - 1]
    bsr rax, rax                         # the position of the top bit
    inc rax                              # nbits = bit length
    add rax, r12                         # nbits + exp
    imul rax, rax, 1292913986            # times log10(2) * 2^32 (signed 64-bit)
    sar rax, 32                          # arithmetic shift: a floor division
    mov QWORD PTR [rsp], rax             # k
    # ---- bignums: M = mant, MINUS = 1, PLUS = plus, S = 1 (scaled by 2^exp and 10^k)
    lea rdi, [rip + flt_m]
    mov rsi, r13
    call big_set_u64
    lea rdi, [rip + flt_minus]
    mov esi, 1
    call big_set_u64
    lea rdi, [rip + flt_plus]
    mov rsi, r14
    call big_set_u64
    lea rdi, [rip + flt_s]
    mov esi, 1
    call big_set_u64
    test r12, r12
    jns 2f
    lea rdi, [rip + flt_s]               # exp < 0: S = 2^(-exp)
    mov rsi, r12
    neg rsi
    call big_shl
    jmp 3f
2:  lea rdi, [rip + flt_m]               # exp >= 0: M, MINUS, PLUS = ... * 2^exp
    mov rsi, r12
    call big_shl
    lea rdi, [rip + flt_minus]
    mov rsi, r12
    call big_shl
    lea rdi, [rip + flt_plus]
    mov rsi, r12
    call big_shl
3:  mov rax, QWORD PTR [rsp]
    test rax, rax
    js 4f
    lea rdi, [rip + flt_s]               # k >= 0: S = S * 10^k
    mov rsi, rax
    call big_mul_pow10
    jmp 5f
4:  neg rax                              # k < 0: M, MINUS, PLUS = ... * 10^(-k)
    mov r12, rax
    lea rdi, [rip + flt_m]
    mov rsi, r12
    call big_mul_pow10
    lea rdi, [rip + flt_minus]
    mov rsi, r12
    call big_mul_pow10
    lea rdi, [rip + flt_plus]
    mov rsi, r12
    call big_mul_pow10
5:  # ---- fixup: if S <= M + PLUS (or < when the ends are excluded), k = k + 1, else scale by 10
    lea rdi, [rip + flt_t]
    lea rsi, [rip + flt_m]
    call big_copy
    lea rdi, [rip + flt_t]
    lea rsi, [rip + flt_plus]
    call big_add
    lea rdi, [rip + flt_s]
    lea rsi, [rip + flt_t]
    call big_cmp                         # eax = cmp(S, M + PLUS)
    test ebp, ebp
    jz 6f
    cmp eax, 0
    jle 8f                               # inclusive: S <= M + PLUS
    jmp 9f
6:  cmp eax, 0
    jl 8f                                # exclusive: S < M + PLUS
9:  lea rdi, [rip + flt_m]
    mov esi, 10
    call big_mul_small
    lea rdi, [rip + flt_minus]
    mov esi, 10
    call big_mul_small
    lea rdi, [rip + flt_plus]
    mov esi, 10
    call big_mul_small
    jmp 10f
8:  inc QWORD PTR [rsp]                  # k = k + 1
10: # ---- S2 = 2S, S4 = 4S, S8 = 8S (for the digit steps)
    lea rdi, [rip + flt_s2]
    lea rsi, [rip + flt_s]
    call big_copy
    lea rdi, [rip + flt_s2]
    mov esi, 1
    call big_shl
    lea rdi, [rip + flt_s4]
    lea rsi, [rip + flt_s]
    call big_copy
    lea rdi, [rip + flt_s4]
    mov esi, 2
    call big_shl
    lea rdi, [rip + flt_s8]
    lea rsi, [rip + flt_s]
    call big_copy
    lea rdi, [rip + flt_s8]
    mov esi, 3
    call big_shl
    mov QWORD PTR [rsp + 8], 0           # no digits yet
    # ---- digit loop: d = floor(M / S) by the binary steps 8, 4, 2, 1
.Lflt_sh_digit:
    xor r13d, r13d                       # d = 0
    lea rdi, [rip + flt_m]
    lea rsi, [rip + flt_s8]
    call big_cmp
    cmp eax, 0
    jl 1f
    lea rdi, [rip + flt_m]
    lea rsi, [rip + flt_s8]
    call big_sub
    add r13d, 8
1:  lea rdi, [rip + flt_m]
    lea rsi, [rip + flt_s4]
    call big_cmp
    cmp eax, 0
    jl 2f
    lea rdi, [rip + flt_m]
    lea rsi, [rip + flt_s4]
    call big_sub
    add r13d, 4
2:  lea rdi, [rip + flt_m]
    lea rsi, [rip + flt_s2]
    call big_cmp
    cmp eax, 0
    jl 3f
    lea rdi, [rip + flt_m]
    lea rsi, [rip + flt_s2]
    call big_sub
    add r13d, 2
3:  lea rdi, [rip + flt_m]
    lea rsi, [rip + flt_s]
    call big_cmp
    cmp eax, 0
    jl 4f
    lea rdi, [rip + flt_m]
    lea rsi, [rip + flt_s]
    call big_sub
    inc r13d
4:  mov rax, QWORD PTR [rsp + 8]         # store the digit
    mov BYTE PTR [r15 + rax], r13b
    inc QWORD PTR [rsp + 8]
    # down = M < MINUS (or <= when the ends are included)
    lea rdi, [rip + flt_m]
    lea rsi, [rip + flt_minus]
    call big_cmp
    xor r14d, r14d
    test ebp, ebp
    jz 5f
    cmp eax, 0
    jle 6f
    jmp 7f
5:  cmp eax, 0
    jl 6f
    jmp 7f
6:  mov r14d, 1                          # r14 = down
7:  # up = S < M + PLUS (or <= when the ends are included)
    lea rdi, [rip + flt_t]
    lea rsi, [rip + flt_m]
    call big_copy
    lea rdi, [rip + flt_t]
    lea rsi, [rip + flt_plus]
    call big_add
    lea rdi, [rip + flt_s]
    lea rsi, [rip + flt_t]
    call big_cmp
    xor ebx, ebx                         # rbx = up
    test ebp, ebp
    jz 8f
    cmp eax, 0
    jle 9f
    jmp 10f
8:  cmp eax, 0
    jl 9f
    jmp 10f
9:  mov ebx, 1
10: test r14d, r14d
    jnz .Lflt_sh_round
    test ebx, ebx
    jnz .Lflt_sh_round
    # keep going: M, MINUS, PLUS times 10
    lea rdi, [rip + flt_m]
    mov esi, 10
    call big_mul_small
    lea rdi, [rip + flt_minus]
    mov esi, 10
    call big_mul_small
    lea rdi, [rip + flt_plus]
    mov esi, 10
    call big_mul_small
    jmp .Lflt_sh_digit
.Lflt_sh_round:
    # ---- the last digit: round up when we must (up), and when the rest is at least half
    #      (2M >= S), or when only "up" is possible. A tie (2M == S) rounds up, as in Rust's
    #      flt2dec (not to even).
    test ebx, ebx
    jz .Lflt_sh_finish
    test r14d, r14d
    jz .Lflt_sh_up
    lea rdi, [rip + flt_t]
    lea rsi, [rip + flt_m]
    call big_copy
    lea rdi, [rip + flt_t]
    mov esi, 1
    call big_shl                         # T = 2M
    lea rdi, [rip + flt_t]
    lea rsi, [rip + flt_s]
    call big_cmp
    cmp eax, 0
    jl .Lflt_sh_finish                   # 2M < S: round down
.Lflt_sh_up:
    # add one to the last digit that is not 9; the 9s after it are dropped
    mov rcx, QWORD PTR [rsp + 8]         # n
    dec rcx                              # j = n - 1
1:  test rcx, rcx
    js 2f
    movzx eax, BYTE PTR [r15 + rcx]
    cmp eax, 9
    jne 2f
    dec rcx
    jmp 1b
2:  test rcx, rcx
    js 3f                                # every digit was 9
    inc BYTE PTR [r15 + rcx]
    lea rax, [rcx + 1]
    mov QWORD PTR [rsp + 8], rax         # the digits after j are gone
    jmp .Lflt_sh_finish
3:  mov BYTE PTR [r15], 1                # 99.. rounds up to 1 with one more place: "1" * 10^(k+1)
    mov QWORD PTR [rsp + 8], 1
    inc QWORD PTR [rsp]
.Lflt_sh_finish:
    mov rax, QWORD PTR [rsp + 8]         # n
    mov rdx, QWORD PTR [rsp]             # k
    add rsp, 24
    pop rbp
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# ----------------------------------------------------------------------------------
# flt_put_digits(rdi = builder, rsi = from, rdx = to): append flt_dig[from..to) as ASCII
# ----------------------------------------------------------------------------------
    .section .text.flt_put_digits,"ax",@progbits
flt_put_digits:
    push rbx
    push r12
    push r13
    push r14
    sub rsp, 8
    mov rbx, rdi
    mov r12, rsi
    mov r13, rdx
1:  cmp r12, r13
    jae 2f
    lea rax, [rip + flt_dig]
    movzx esi, BYTE PTR [rax + r12]
    add esi, '0'
    mov rdi, rbx
    call sb_byte
    inc r12
    jmp 1b
2:  add rsp, 8
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# ==================================================================================
#  sb_float: append format_float(f) from value.rs, exactly.
# ==================================================================================

# sb_float(rdi = builder, rsi = double bits)
#   |f| >= 1e16 or 0 < |f| < 1e-4 -> exponent form: [-]d[.ddd]e(+|-)k   (1e+16, 1.5e-7)
#   integral values below 1e16     -> [-]<integer>.0   (-0.0 keeps its sign)
#   otherwise                      -> the shortest decimal ("0.1", "123.456")
    .section .text.sb_float,"ax",@progbits
    .globl sb_float
sb_float:
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov rbx, rdi                         # the builder
    mov r12, rsi                         # the bits
    mov r13, r12
    shr r13, 63                          # r13 = 1 when negative
    mov r14, r12
    btr r14, 63                          # r14 = |f|
    mov rax, r14
    shr rax, 52                          # the biased exponent
    cmp eax, 0x7FF
    jne .Lsb_float_finite
    movabs rax, 0x000FFFFFFFFFFFFF
    test r14, rax
    jz 1f
    mov rdi, rbx                         # NaN has no sign in the text
    lea rsi, [rip + t_flt_nan]
    call sb_text
    jmp .Lsb_float_end
1:  test r13, r13                        # infinity
    jz 2f
    mov rdi, rbx
    mov esi, '-'
    call sb_byte
2:  mov rdi, rbx
    lea rsi, [rip + t_flt_inf]
    call sb_text
    jmp .Lsb_float_end
.Lsb_float_finite:
    movabs rax, 0x4341C37937E08000       # 1e16
    cmp r14, rax
    jae .Lsb_float_expform
    test r14, r14                        # zero is not exponent form
    jz .Lsb_float_fixed
    movabs rax, 0x3F1A36E2EB1C432D       # 1e-4
    cmp r14, rax
    jb .Lsb_float_expform
    jmp .Lsb_float_fixed

# ---- exponent form: [-]d1[.d2..dn]e+k  (k is the exponent of the first digit minus one)
.Lsb_float_expform:
    mov rdi, r14
    lea rsi, [rip + flt_dig]
    call flt_shortest                    # rax = n, rdx = k
    mov r15, rax
    mov r12, rdx
    test r13, r13
    jz 1f
    mov rdi, rbx
    mov esi, '-'
    call sb_byte
1:  mov rdi, rbx                         # the first digit
    xor esi, esi
    mov edx, 1
    call flt_put_digits
    cmp r15, 1
    jbe 2f
    mov rdi, rbx                         # the rest, after a point
    mov esi, '.'
    call sb_byte
    mov rdi, rbx
    mov esi, 1
    mov rdx, r15
    call flt_put_digits
2:  mov rdi, rbx
    mov esi, 'e'
    call sb_byte
    lea r13, [r12 - 1]                   # the exponent
    mov rdi, rbx
    mov esi, '+'
    test r13, r13
    jns 3f
    mov esi, '-'
    neg r13
3:  call sb_byte
    mov rdi, rbx
    mov rsi, r13
    call sb_int
    jmp .Lsb_float_end

# ---- fixed form
.Lsb_float_fixed:
    movq xmm0, r14
    cvttsd2si r15, xmm0                  # the whole part (exact for these magnitudes)
    cvtsi2sd xmm1, r15
    ucomisd xmm0, xmm1
    jp .Lsb_float_fraction
    jne .Lsb_float_fraction
    # a whole number: [-]<int>.0
    test r13, r13
    jz 1f
    mov rdi, rbx
    mov esi, '-'
    call sb_byte
1:  mov rdi, rbx
    mov rsi, r15
    call sb_int
    mov rdi, rbx
    lea rsi, [rip + t_flt_dot0]
    call sb_text
    jmp .Lsb_float_end

.Lsb_float_fraction:
    mov rdi, r14
    lea rsi, [rip + flt_dig]
    call flt_shortest                    # rax = n, rdx = k
    mov r15, rax
    mov r12, rdx
    test r13, r13
    jz 1f
    mov rdi, rbx
    mov esi, '-'
    call sb_byte
1:  test r12, r12
    jg .Lsb_float_pos_k
    # k <= 0: 0.  then -k zeros, then the digits
    mov rdi, rbx
    lea rsi, [rip + t_flt_zero_dot]
    call sb_text
    mov r13, r12
    neg r13
2:  test r13, r13
    jz 3f
    mov rdi, rbx
    mov esi, '0'
    call sb_byte
    dec r13
    jmp 2b
3:  mov rdi, rbx
    xor esi, esi
    mov rdx, r15
    call flt_put_digits
    jmp .Lsb_float_end
.Lsb_float_pos_k:
    # k > 0: the first k digits, a point, then the rest (padded with zeros if needed)
    mov r13, r15
    cmp r12, r15
    jae 1f
    mov r13, r12                         # min(k, n) = k
1:  mov rdi, rbx
    xor esi, esi
    mov rdx, r13
    call flt_put_digits
    cmp r12, r15
    jae 4f
    mov rdi, rbx                         # k < n: the point, then the digits after it
    mov esi, '.'
    call sb_byte
    mov rdi, rbx
    mov rsi, r12
    mov rdx, r15
    call flt_put_digits
    jmp .Lsb_float_end
4:  mov r13, r12                         # k >= n: zeros for the rest, no point
    sub r13, r15
5:  test r13, r13
    jz .Lsb_float_end
    mov rdi, rbx
    mov esi, '0'
    call sb_byte
    dec r13
    jmp 5b

.Lsb_float_end:
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# ==================================================================================
#  Reading numbers: p_parse_number, parse_number from interp.rs, exactly.
# ==================================================================================

# flt_all_digits(rdi = bytes, rsi = length) -> eax = 1 when every byte is an ASCII digit
    .section .text.flt_all_digits,"ax",@progbits
flt_all_digits:
    mov eax, 1
1:  test rsi, rsi
    jz 9f
    movzx ecx, BYTE PTR [rdi]
    sub ecx, '0'
    cmp ecx, 9
    ja 8f
    inc rdi
    dec rsi
    jmp 1b
8:  xor eax, eax
9:  ret

# flt_parse_check(rdi = body, rsi = length) -> eax = 1 when the body is
#   digits ['.' digits] or '.' digits, optionally followed by e/E [+|-] digits
# Sets flt_p_fracd (digits after the point) and flt_p_expv (the exponent, saturated).
    .section .text.flt_parse_check,"ax",@progbits
flt_parse_check:
    push rbx
    push r12
    push r13
    push r14
    push r15
    push rbp
    sub rsp, 8
    mov rbx, rdi
    mov r12, rsi
    xor r13d, r13d                       # i
    xor r14d, r14d                       # digits before the point
    xor r15d, r15d                       # digits after the point
    xor ebp, ebp                         # 1 when there is a point
1:  cmp r13, r12                         # digits before the point
    jae 2f
    movzx eax, BYTE PTR [rbx + r13]
    sub eax, '0'
    cmp eax, 9
    ja 2f
    inc r13
    inc r14
    jmp 1b
2:  cmp r13, r12
    jae 3f
    cmp BYTE PTR [rbx + r13], '.'
    jne 3f
    mov ebp, 1
    inc r13
4:  cmp r13, r12                         # digits after the point
    jae 5f
    movzx eax, BYTE PTR [rbx + r13]
    sub eax, '0'
    cmp eax, 9
    ja 5f
    inc r13
    inc r15
    jmp 4b
3:  # no point
5:  test ebp, ebp
    jz 6f
    lea rax, [r14 + r15]                 # with a point: at least one digit on either side
    test rax, rax
    jz .Lflt_pc_invalid
    jmp 7f
6:  test r14, r14                        # without a point: at least one digit before e
    jz .Lflt_pc_invalid
7:  mov QWORD PTR [rip + flt_p_fracd], r15
    mov QWORD PTR [rip + flt_p_expv], 0
    cmp r13, r12
    jae .Lflt_pc_valid                   # no exponent at all
    movzx eax, BYTE PTR [rbx + r13]
    cmp eax, 'e'
    je 8f
    cmp eax, 'E'
    jne .Lflt_pc_invalid
8:  inc r13
    xor ecx, ecx                         # cl = 1 for a minus sign
    cmp r13, r12
    jae .Lflt_pc_invalid                 # an e with nothing after it
    movzx eax, BYTE PTR [rbx + r13]
    cmp eax, '+'
    je 9f
    cmp eax, '-'
    jne 10f
    mov ecx, 1
9:  inc r13
10: xor r14d, r14d                       # the exponent value, saturated at 10^9
    xor r15d, r15d                       # digits in the exponent
11: cmp r13, r12
    jae 12f
    movzx eax, BYTE PTR [rbx + r13]
    sub eax, '0'
    cmp eax, 9
    ja 12f
    imul r14, r14, 10
    add r14, rax
    cmp r14, 1000000000
    jbe 13f
    mov r14, 1000000000
13: inc r13
    inc r15
    jmp 11b
12: test r15, r15
    jz .Lflt_pc_invalid
    cmp r13, r12                         # nothing may follow the exponent
    jne .Lflt_pc_invalid
    test ecx, ecx
    jz 14f
    neg r14
14: mov QWORD PTR [rip + flt_p_expv], r14
.Lflt_pc_valid:
    mov eax, 1
    jmp 15f
.Lflt_pc_invalid:
    xor eax, eax
15: add rsp, 8
    pop rbp
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# flt_parse_digits(rdi = body, rsi = length) -> eax = 1 when there is a non-zero digit
# Collects the significant digits (leading zeros skipped, at most 800 kept; a cut-off
# non-zero digit becomes a sticky "1" digit one place lower, so rounding stays exact).
# Sets flt_p_n (digit count) and flt_p_e (decimal exponent).
    .section .text.flt_parse_digits,"ax",@progbits
flt_parse_digits:
    push rbx
    push r12
    push r13
    push r14
    push r15
    push rbp
    sub rsp, 8
    mov rbx, rdi
    mov r12, rsi
    xor r13d, r13d                       # i
    xor r14d, r14d                       # digits kept
    xor r15d, r15d                       # digits cut off
    xor ebp, ebp                         # 1 once a non-zero digit was seen
    mov QWORD PTR [rip + flt_p_sticky], 0
1:  cmp r13, r12
    jae 9f
    movzx eax, BYTE PTR [rbx + r13]
    inc r13
    cmp eax, '.'
    je 1b
    cmp eax, 'e'
    je 9f
    cmp eax, 'E'
    je 9f
    sub eax, '0'
    test ebp, ebp
    jnz 2f
    test eax, eax
    jz 1b                                # leading zeros do not count
    mov ebp, 1
2:  cmp r14, 800
    jae 3f
    lea rcx, [rip + flt_pdig]
    mov BYTE PTR [rcx + r14], al
    inc r14
    jmp 1b
3:  inc r15                              # cut off: only a non-zero digit matters now
    test eax, eax
    jz 1b
    mov QWORD PTR [rip + flt_p_sticky], 1
    jmp 1b
9:  mov rax, QWORD PTR [rip + flt_p_expv]
    sub rax, QWORD PTR [rip + flt_p_fracd]  # the digits after the point shift the exponent
    add rax, r15                         # each cut-off digit moves it up by one
    cmp QWORD PTR [rip + flt_p_sticky], 0
    je 10f
    lea rcx, [rip + flt_pdig]            # the sticky digit "1", one place lower
    mov BYTE PTR [rcx + r14], 1
    inc r14
    dec rax
10: mov QWORD PTR [rip + flt_p_n], r14
    mov QWORD PTR [rip + flt_p_e], rax
    mov eax, ebp
    add rsp, 8
    pop rbp
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# flt_pcheck(rdi = b, a positive finite double bit pattern) -> eax = -1, 0, 1:
# compares V (the decimal value) with hi_mid(b), the midpoint between b and the next double.
# Uses the globals flt_pleft / flt_pe / flt_pneg (see flt_parse_body).
#   hi_mid = (2m+1) * 2^(q-1);   V = left * 2^Le2  vs  R * 2^Re2 with R = (2m+1) (* 5^-e).
    .section .text.flt_pcheck,"ax",@progbits
flt_pcheck:
    push rbx
    push r12
    push r13
    push r14
    sub rsp, 8
    mov rbx, rdi
    mov rax, rbx
    shr rax, 52
    and eax, 0x7FF                       # E
    movabs rcx, 0x000FFFFFFFFFFFFF
    mov r12, rbx
    and r12, rcx                         # F
    test eax, eax
    jnz 1f
    mov r13, -1074                       # subnormal: m = F, q = -1074
    jmp 2f
1:  bts r12, 52                          # normal: m = F + 2^52
    lea r13, [rax - 1075]                # q = E - 1075
2:  lea r12, [r12 + r12 + 1]             # 2m + 1
    lea r14, [r13 - 1]                   # Re2 = q - 1
    cmp QWORD PTR [rip + flt_pneg], 0
    jne 3f
    lea rdi, [rip + flt_pr]              # e >= 0: R = 2m + 1
    mov rsi, r12
    call big_set_u64
    jmp 4f
3:  lea rdi, [rip + flt_pr]              # e < 0: R = (2m + 1) * 5^(-e)
    lea rsi, [rip + flt_p5]
    call big_copy
    lea rdi, [rip + flt_pr]
    mov rsi, r12
    call big_mul_small
4:  mov rax, QWORD PTR [rip + flt_pe]    # Le2
    cmp rax, r14
    jl 5f
    lea rdi, [rip + flt_pt]              # Le2 >= Re2: shift a copy of the left side
    mov rsi, QWORD PTR [rip + flt_pleft]
    call big_copy
    mov rsi, QWORD PTR [rip + flt_pe]
    sub rsi, r14
    lea rdi, [rip + flt_pt]
    call big_shl
    lea rdi, [rip + flt_pt]
    lea rsi, [rip + flt_pr]
    call big_cmp
    jmp 6f
5:  lea rdi, [rip + flt_pr]              # Le2 < Re2: shift R by the difference
    mov rsi, r14
    sub rsi, QWORD PTR [rip + flt_pe]
    call big_shl
    mov rdi, QWORD PTR [rip + flt_pleft]
    lea rsi, [rip + flt_pr]
    call big_cmp
6:  add rsp, 8
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# flt_parse_body(rdi = body text, rsi = length, rdx = 1 for a minus sign)
#   -> (rax, rdx) = a value: int is impossible here; float (2, bits) or not a number (0, 1)
# The correctly rounded double is found by bisection over the bit patterns of the positive
# doubles: the answer is the first pattern b whose upper midpoint is above V (ties: even b).
    .section .text.flt_parse_body,"ax",@progbits
flt_parse_body:
    push rbx
    push r12
    push r13
    push r14
    push r15
    push rbp
    sub rsp, 8
    mov rbx, rdi
    mov r12, rsi
    mov r13, rdx                         # the sign flag
    mov rdi, rbx
    mov rsi, r12
    call flt_parse_check
    test eax, eax
    jz .Lfpb_not
    mov rdi, rbx
    mov rsi, r12
    call flt_parse_digits
    test eax, eax
    jz .Lfpb_zero                        # all zeros: a signed zero
    mov r14, QWORD PTR [rip + flt_p_n]   # n digits, value = D * 10^e
    mov r15, QWORD PTR [rip + flt_p_e]   # e
    lea rax, [r14 + r15]
    cmp rax, 310
    jg .Lfpb_not                         # too big for a double
    cmp rax, -325
    jl .Lfpb_zero                        # too small: rounds to zero
    # D = the digits as a bignum
    lea rdi, [rip + flt_pd]
    xor esi, esi
    call big_set_u64
    xor ebp, ebp                         # i
1:  cmp rbp, r14
    jae 2f
    lea rdi, [rip + flt_pd]
    mov esi, 10
    call big_mul_small
    lea rax, [rip + flt_pdig]
    movzx esi, BYTE PTR [rax + rbp]
    lea rdi, [rip + flt_pd]
    call big_add_small
    inc rbp
    jmp 1b
2:  # the left side: e >= 0: L = D * 5^e (and 2^e is the power of two);
    #                  e <  0: L = D, and the right side gets 5^(-e)
    test r15, r15
    js 3f
    lea rdi, [rip + flt_pl]
    lea rsi, [rip + flt_pd]
    call big_copy
    lea rdi, [rip + flt_pl]
    mov rsi, r15
    call big_mul_pow5
    lea rax, [rip + flt_pl]
    mov QWORD PTR [rip + flt_pleft], rax
    mov QWORD PTR [rip + flt_pneg], 0
    jmp 4f
3:  lea rdi, [rip + flt_p5]
    mov esi, 1
    call big_set_u64
    lea rdi, [rip + flt_p5]
    mov rsi, r15
    neg rsi
    call big_mul_pow5
    lea rax, [rip + flt_pd]
    mov QWORD PTR [rip + flt_pleft], rax
    mov QWORD PTR [rip + flt_pneg], 1
4:  mov QWORD PTR [rip + flt_pe], r15
    # bisection over the bit patterns: lo = 0, hi = inf; find the first b with P(b)
    xor r12d, r12d                       # lo
    movabs r14, 0x7FF0000000000000       # hi
5:  cmp r12, r14
    jae 8f
    mov rbx, r14
    sub rbx, r12
    shr rbx, 1
    add rbx, r12                         # mid = lo + (hi - lo) / 2
    mov rdi, rbx
    call flt_pcheck                      # eax = cmp(V, hi_mid(mid))
    cmp eax, 0
    jl 6f                                # V < hi_mid: P holds
    jg 7f                                # V > hi_mid: P fails
    test bl, 1                           # V == hi_mid: P holds only for an even pattern
    jnz 7f
6:  mov r14, rbx                         # hi = mid
    jmp 5b
7:  lea r12, [rbx + 1]                   # lo = mid + 1
    jmp 5b
8:  movabs rax, 0x7FF0000000000000
    cmp r12, rax
    je .Lfpb_not                         # rounds up to infinity: too big
    mov rdx, r12
    test r13, r13
    jz 9f
    movabs rax, 0x8000000000000000
    or rdx, rax
9:  mov eax, TAG_FLOAT
    jmp .Lfpb_done
.Lfpb_zero:
    mov rdx, r13
    shl rdx, 63
    mov eax, TAG_FLOAT
    jmp .Lfpb_done
.Lfpb_not:
    xor eax, eax
    mov edx, 1
.Lfpb_done:
    add rsp, 8
    pop rbp
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# p_parse_number(rdi = bytes, rsi = length) -> (rax, rdx) = a value, like interp.rs parse_number
#   int   (1, n)     when the trimmed text is [+-]digits and fits an i64 ("-9223372036854775808" ok)
#   float (2, bits)  for the float grammar; correctly rounded, finite, -0.0 kept
#   not a number (0, 1)
    .section .text.p_parse_number,"ax",@progbits
    .globl p_parse_number
p_parse_number:
    push rbx
    push r12
    push r13
    push r14
    push r15
    push rbp
    sub rsp, 8
    mov rbx, rdi
    mov r12, rsi
    call p_trim_bounds                   # rax = start, rdx = end (White_Space trimmed)
    lea r13, [rbx + rax]                 # the trimmed text
    mov r14, rdx
    sub r14, rax                         # its length
    xor ebp, ebp                         # 1 when it starts with '-'
    mov r15, r13                         # the body: the text without one leading sign
    mov rcx, r14
    test r14, r14
    jz 1f
    movzx eax, BYTE PTR [r13]
    cmp eax, '-'
    jne 2f
    mov ebp, 1
    jmp 3f
2:  cmp eax, '+'
    jne 1f
3:  inc r15
    dec rcx
1:  mov r12, rcx                         # r12 = body length
    test rcx, rcx
    jz .Lp_parse_float
    mov rdi, r15
    mov rsi, rcx
    call flt_all_digits
    test eax, eax
    jz .Lp_parse_float
    # ---- an int: accumulate the magnitude, refuse anything past an i64
    xor r8d, r8d                         # magnitude
    xor r9d, r9d                         # i
4:  cmp r9, r12
    jae 5f
    movzx eax, BYTE PTR [r15 + r9]
    sub eax, '0'
    mov r10, rax
    mov rax, r8
    mov r11d, 10
    mul r11                              # rdx:rax = magnitude * 10
    test rdx, rdx
    jnz .Lp_parse_not
    add rax, r10
    jc .Lp_parse_not
    mov r8, rax
    inc r9
    jmp 4b
5:  test ebp, ebp
    jnz 6f
    bt r8, 63                            # a plus sign: at most 2^63 - 1
    jc .Lp_parse_not
    mov rdx, r8
    jmp 7f
6:  mov rax, r8                          # a minus sign: at most 2^63 (= -2^63)
    shr rax, 63
    jz 8f
    mov rax, r8
    shl rax, 1                           # the low 63 bits must all be zero
    jnz .Lp_parse_not
8:  mov rdx, r8
    neg rdx
7:  mov eax, TAG_INT
    jmp .Lp_parse_done
.Lp_parse_float:
    mov rdi, r15
    mov rsi, r12
    mov rdx, rbp
    call flt_parse_body
    jmp .Lp_parse_done
.Lp_parse_not:
    xor eax, eax
    mov edx, 1
.Lp_parse_done:
    add rsp, 8
    pop rbp
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# ==================================================================================
#  Powers and remainders
# ==================================================================================

# flt_int_class(rdi = bits of a non-zero double) -> rax = 0 not a whole number,
#   1 whole and even, 2 whole and odd
    .section .text.flt_int_class,"ax",@progbits
flt_int_class:
    mov rax, rdi
    shr rax, 52
    and eax, 0x7FF                       # E
    cmp eax, 1023
    jb .Lflt_int_class_no                # |x| < 1
    cmp eax, 1076
    jae .Lflt_int_class_even             # |x| >= 2^53: every such double is a whole number
    mov ecx, 1075
    sub ecx, eax                         # k = 1075 - E: the number of fraction bits
    movabs rdx, 0x000FFFFFFFFFFFFF
    and rdx, rdi
    bts rdx, 52                          # the significand with the hidden bit
    mov r8, 1
    shl r8, cl
    dec r8                               # mask of the fraction bits
    test rdx, r8
    jnz .Lflt_int_class_no
    shr rdx, cl                          # the lowest whole-number bit is the parity
    and edx, 1
    lea eax, [rdx + 1]                   # bit 0 -> 1 (even), bit 1 -> 2 (odd)
    ret
.Lflt_int_class_no:
    xor eax, eax
    ret
.Lflt_int_class_even:
    mov eax, 1
    ret

# p_powf(rdi = a bits, rsi = b bits) -> rax = bits of a.powf(b)  (C pow semantics)
# Special cases first (the C99 rules), then:
#   b = 0.5 -> sqrt, b = 1, -1, 2 -> direct, whole |b| < 128 -> square and multiply on the
#   x87 (80-bit), others -> exp2(b * log2(a)) on the x87, with the split t = N + F.
    .section .text.p_powf,"ax",@progbits
    .globl p_powf
p_powf:
    push rbx
    push r12
    push r13
    push r14
    push r15
    sub rsp, 64                          # [rsp] result, [rsp+8] control word, [rsp+24] b, [rsp+32] |a|
    mov rbx, rdi                         # a
    mov r12, rsi                         # b
    mov rax, r12
    add rax, rax                         # drop the sign: 0 only for +-0
    jz .Lp_powf_one                      # pow(x, +-0) = 1
    movabs rax, 0x3FF0000000000000
    cmp rbx, rax
    je .Lp_powf_one                      # pow(1, y) = 1
    movabs rcx, 0x7FFFFFFFFFFFFFFF
    movabs rdx, 0x7FF0000000000000
    mov rax, rbx
    and rax, rcx
    cmp rax, rdx
    ja .Lp_powf_nan                      # a is NaN
    mov rax, r12
    and rax, rcx
    cmp rax, rdx
    ja .Lp_powf_nan                      # b is NaN
    mov rdi, r12
    call flt_int_class
    mov r13, rax                         # r13 = 0 whole-number test: 0 no, 1 even, 2 odd
    mov rax, rbx
    add rax, rax
    jnz .Lp_powf_a_nonzero
    # a = +-0: the result is +-0 or +-inf; -0 keeps its sign only for an odd whole b
    mov r14, rbx
    shr r14, 63
    shl r14, 63                          # the sign bit of a
    cmp r13, 2
    je 1f
    xor r14d, r14d
1:  test r12, r12
    js 2f
    mov rax, r14                         # b > 0: zero
    jmp .Lp_powf_done
2:  mov rax, r14                         # b < 0: infinity
    movabs rcx, 0x7FF0000000000000
    or rax, rcx
    jmp .Lp_powf_done
.Lp_powf_a_nonzero:
    xor r14d, r14d                       # r14 = the sign of the result
    bt rbx, 63
    jnc 3f
    cmp r13, 0
    jne .Lp_powf_neg_whole               # a whole exponent: a negative base is fine
    # a negative base with a fraction is not a real number... except -inf, which C pow
    # answers with +inf or +0 (the sign only matters for an odd whole exponent)
    mov rax, rbx
    btr rax, 63
    movabs rcx, 0x7FF0000000000000
    cmp rax, rcx
    jne .Lp_powf_nan
    jmp .Lp_powf_neg_done
.Lp_powf_neg_whole:
    cmp r13, 2
    jne .Lp_powf_neg_done
    movabs r14, 0x8000000000000000       # an odd whole exponent: negative result
.Lp_powf_neg_done:
    btr rbx, 63                          # from here on: |a|
3:  # ---- b = +-inf
    mov rax, r12
    btr rax, 63
    movabs rcx, 0x7FF0000000000000
    cmp rax, rcx
    jne 5f
    movabs rax, 0x3FF0000000000000
    cmp rbx, rax
    je .Lp_powf_one                      # pow(+-1, +-inf) = 1
    seta cl                              # cl = |a| > 1
    movzx eax, cl
    test r12, r12
    jns 6f
    xor eax, 1                           # b = -inf: the answer flips
6:  test eax, eax
    jz 7f
    movabs rax, 0x7FF0000000000000
    jmp .Lp_powf_done
7:  xor eax, eax
    jmp .Lp_powf_done
5:  # ---- a = +-inf
    movabs rcx, 0x7FF0000000000000
    cmp rbx, rcx
    jne 9f
    test r12, r12
    js 10f
    mov rax, rbx                         # b > 0: infinity with the sign of a
    or rax, r14
    jmp .Lp_powf_done
10: mov rax, r14                         # b < 0: zero with the sign of a
    jmp .Lp_powf_done
9:  # ---- the common exponents
    movabs rax, 0x3FE0000000000000       # b = 0.5
    cmp r12, rax
    je .Lp_powf_sqrt
    movabs rax, 0x3FF0000000000000       # b = 1
    cmp r12, rax
    je .Lp_powf_abs_a
    movabs rax, 0xBFF0000000000000       # b = -1
    cmp r12, rax
    je .Lp_powf_recip
    movabs rax, 0x4000000000000000       # b = 2
    cmp r12, rax
    je .Lp_powf_square
    cmp r13, 0                           # a whole exponent: square and multiply, if it is small
    je .Lp_powf_general                  # (each squaring doubles the error the base already has,
    mov rax, r12                         #  so big whole exponents take the log/exp path)
    btr rax, 63
    shr rax, 52                          # the biased exponent of |b|
    cmp eax, 1029                        # 1029 = 1023 + 6: |b| < 128 (at most 7 squarings)
    ja .Lp_powf_general
    jmp .Lp_powf_intpow

.Lp_powf_sqrt:
    movq xmm0, rbx
    sqrtsd xmm0, xmm0
    movq rax, xmm0
    or rax, r14
    jmp .Lp_powf_done
.Lp_powf_abs_a:
    mov rax, rbx
    or rax, r14
    jmp .Lp_powf_done
.Lp_powf_recip:
    movabs rax, 0x3FF0000000000000
    movq xmm0, rax
    movq xmm1, rbx
    divsd xmm0, xmm1
    movq rax, xmm0
    or rax, r14
    jmp .Lp_powf_done
.Lp_powf_square:
    movq xmm0, rbx
    mulsd xmm0, xmm0
    movq rax, xmm0
    or rax, r14
    jmp .Lp_powf_done

# ---- whole exponent: |a| to the power n = |b|, by squaring, on the x87 in 80 bits
.Lp_powf_intpow:
    mov rcx, r12
    btr rcx, 63
    movq xmm0, rcx
    cvttsd2si r15, xmm0                  # r15 = n
    fld1                                 # acc = 1
    mov QWORD PTR [rsp + 32], rbx
    fld QWORD PTR [rsp + 32]             # base = |a|: st0 = base, st1 = acc
1:  cmp r15, 1
    je 2f
    test r15, 1
    jz 3f
    fmul st(1), st(0)                    # acc = acc * base
3:  fmul st(0), st(0)                    # base = base * base
    shr r15, 1
    jmp 1b
2:  test r12, r12
    js .Lp_powf_intpow_neg
    # positive power: P = acc * base is exact in 80 bits whenever the true power has at most
    # 64 significant bits. Round P to the nearest double, and let an exact tie round up: glibc
    # rounds 3^34 up (16677181699666569 lies halfway between two doubles, and the interpreter
    # prints 1.667718169966657e+16), but 5^23 to even, so no rule matches it every time.
    fmulp st(1), st(0)                   # st0 = P
    fst QWORD PTR [rsp + 16]             # D = P rounded to a double; st0 = P
    fld QWORD PTR [rsp + 16]             # st0 = D, st1 = P
    fcomip st, st(1)                     # compare D with P (pops D): st0 = P
    jnb 3f                               # D >= P: D is the answer
    mov rax, QWORD PTR [rsp + 16]        # D < P: the next double up is E = D + 1 ulp (D > 0)
    inc rax
    mov QWORD PTR [rsp + 24], rax
    fld QWORD PTR [rsp + 16]             # st0 = D, st1 = P
    fadd QWORD PTR [rsp + 24]            # st0 = D + E (exact)
    fmul QWORD PTR [rip + flt_half]      # st0 = (D + E) / 2, the midpoint (exact)
    fcomip st, st(1)                     # compare the midpoint with P (pops it): st0 = P
    jne 3f                               # not a tie: D is the nearest
    mov QWORD PTR [rsp + 16], rax        # a tie: take E, the larger one
3:  fstp st(0)                           # drop P: the x87 stack is empty again
    mov rax, QWORD PTR [rsp + 16]
    or rax, r14
    jmp .Lp_powf_done
.Lp_powf_intpow_neg:
    # negative power: 1 / (acc * base). The division runs at the x87's full 64-bit precision
    # (the control word is left alone). A result in the subnormal range is rounded again when
    # it is stored, so the extra bits matter there: with the division at 53 bits we missed glibc
    # on about 1.4% of such results, at 64 bits on about 0.1%.
    fmulp st(1), st(0)                   # st0 = acc * base
    fld1                                 # 1, then the product
    fdiv st(0), st(1)                    # st0 = 1 / product
    fstp st(1)                           # drop the product
    fstp QWORD PTR [rsp]                 # store the answer (rounded to a double), empty the x87 stack
    mov rax, QWORD PTR [rsp]
    or rax, r14
    jmp .Lp_powf_done

# ---- everything else: a^b = 2^t, with t = b * log2(a) = b*E + b*L
#      a = 2^E * m (fxtract), L = log2(m) with m in [sqrt(1/2), sqrt(2)),
#      t = P + Q (P = b*E exact, Q = b*L), N1 = round(P), N2 = round(R1 + Q), F = rest.
.Lp_powf_general:
    mov QWORD PTR [rsp + 24], r12        # b (for fld)
    mov QWORD PTR [rsp + 32], rbx        # |a| (for fld)
    fld QWORD PTR [rsp + 32]             # st0 = a
    fxtract                              # st0 = m in [1,2), st1 = E
    fld QWORD PTR [rip + flt_sqrt2]      # st0 = sqrt2, st1 = m, st2 = E
    fcomip st, st(1)                     # compare sqrt2 with m; pop: st0 = m, st1 = E
    jnb 1f                               # m <= sqrt2: keep it
    fmul QWORD PTR [rip + flt_half]      # m = m/2 (so m is in [0.707, 1.414) again)
    fld1                                 # st0 = 1, st1 = m, st2 = E
    faddp st(2), st(0)                   # E = E + 1
1:  fld1                                 # st0 = 1, st1 = m, st2 = E
    fxch st(1)                           # st0 = m, st1 = 1
    fyl2x                                # st0 = log2(m) = L, st1 = E
    fld QWORD PTR [rsp + 24]             # st0 = b, st1 = L, st2 = E
    fld st(0)                            # st0 = b, st1 = b, st2 = L, st3 = E
    fmul st(0), st(3)                    # st0 = P = b * E (exact in 80 bits)
    fld st(0)                            # st0 = P, st1 = P, st2 = b, st3 = L, st4 = E
    frndint                              # st0 = N1 = round(P)
    fsub st(1), st(0)                    # st1 = P - N1 = R1 (exact), st0 = N1
    fxch st(1)                           # st0 = R1, st1 = N1, st2 = b, st3 = L, st4 = E
    fld st(2)                            # st0 = b, st1 = R1, st2 = N1, st3 = b, st4 = L, st5 = E
    fmul st(0), st(4)                    # st0 = Q = b * L
    faddp st(1), st(0)                   # st0 = T = R1 + Q, st1 = N1, st2 = b, st3 = L, st4 = E
    fld st(0)                            # st0 = T, st1 = T, st2 = N1, ...
    frndint                              # st0 = N2 = round(T)
    fsub st(1), st(0)                    # st1 = T - N2 = F, in [-0.5, 0.5], st0 = N2
    fxch st(1)                           # st0 = F, st1 = N2, st2 = N1, st3 = b, st4 = L, st5 = E
    f2xm1                                # st0 = 2^F - 1
    fld1
    faddp st(1), st(0)                   # st0 = 2^F, st1 = N2, st2 = N1, ...
    fxch st(1)                           # st0 = N2, st1 = 2^F
    fadd st(0), st(2)                    # st0 = N = N1 + N2 (a whole number), st1 = 2^F
    # clamp N into [-1200, 1200] (a double beyond that is inf or 0 anyway)
    fld QWORD PTR [rip + flt_c1200]      # st0 = 1200, st1 = N
    fcomi st, st(1)
    fstp st(0)                           # drop the constant; the flags stay
    jnb 2f                               # 1200 >= N: keep N
    fstp st(0)
    fld QWORD PTR [rip + flt_c1200]
2:  fld QWORD PTR [rip + flt_cm1200]     # st0 = -1200, st1 = N
    fcomi st, st(1)
    fstp st(0)
    jbe 3f                               # -1200 <= N: keep N
    fstp st(0)
    fld QWORD PTR [rip + flt_cm1200]
3:  fxch st(1)                           # st0 = 2^F, st1 = N
    fscale                               # st0 = 2^F * 2^N
    fstp st(1)                           # drop N
    fstp st(1)                           # drop N1
    fstp st(1)                           # drop b
    fstp st(1)                           # drop L
    fstp st(1)                           # drop E
    fstp QWORD PTR [rsp]                 # store the answer, empty the x87 stack
    mov rax, QWORD PTR [rsp]
    or rax, r14
    jmp .Lp_powf_done

.Lp_powf_one:
    movabs rax, 0x3FF0000000000000
    jmp .Lp_powf_done
.Lp_powf_nan:
    movabs rax, 0x7FF8000000000000
.Lp_powf_done:
    add rsp, 64
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# p_fmodf(rdi = a bits, rsi = b bits) -> rax = bits of a % b (exact, like Rust's %)
# fprem repeats the subtraction until C2 is clear; the remainder keeps the sign of a.
    .section .text.p_fmodf,"ax",@progbits
    .globl p_fmodf
p_fmodf:
    push rbx
    sub rsp, 16                          # [rsp] = a, [rsp+8] = b
    mov QWORD PTR [rsp], rdi
    mov QWORD PTR [rsp + 8], rsi
    movabs rcx, 0x7FFFFFFFFFFFFFFF
    movabs rdx, 0x7FF0000000000000
    mov rax, rdi
    and rax, rcx
    cmp rax, rdx
    jae .Lp_fmodf_nan                    # a is inf or NaN
    mov rax, rsi
    and rax, rcx
    jz .Lp_fmodf_nan                     # b is zero
    cmp rax, rdx
    ja .Lp_fmodf_nan                     # b is NaN
    je .Lp_fmodf_return_a                # b is inf: a stays a
    fld QWORD PTR [rsp + 8]              # st0 = b
    fld QWORD PTR [rsp]                  # st0 = a, st1 = b
1:  fprem                                # st0 = the partial remainder
    fnstsw ax
    test ah, 4                           # C2 still set: not finished
    jnz 1b
    fstp st(1)                           # drop b, st0 = the remainder
    fstp QWORD PTR [rsp]
    mov rax, QWORD PTR [rsp]
    add rsp, 16
    pop rbx
    ret
.Lp_fmodf_return_a:
    mov rax, QWORD PTR [rsp]
    add rsp, 16
    pop rbx
    ret
.Lp_fmodf_nan:
    movabs rax, 0x7FF8000000000000
    add rsp, 16
    pop rbx
    ret

# ===================================== end of the numbers ===========================

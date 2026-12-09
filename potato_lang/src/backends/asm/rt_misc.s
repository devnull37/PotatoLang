# =====================================================================================
#  PotatoLang x86-64 runtime, part 6 of 6: NUMBERS, CHANCE, INPUT, SLEEP, AND EXIT    🥔
#
#  The built-ins that turn numbers and text into each other (number, int, float, round,
#  abs, sqrt...), the dice (random, potato), the clock (time), the shelf of names
#  (type_of, spud), and the things that touch the outside world: `ask` and `in con` (input),
#  `sleep`, and `exit`. Every message copies src/interp.rs word for word.
#
#  A built-in gets (rdi = pointer to its arguments, 16 bytes each), rsi = how many, and
#  rdx = the name it was called by (a text object). It returns a value in (rax, rdx).
#  Values are (tag, payload) pairs. See src/backends/asm/ABI.md for the whole contract.
# =====================================================================================

    .equ msc_inbuf_size, 65536        # stdin is read in pieces of this size

# ----------------------------------------------------------------------------------
#  Texts for this part (the wording is the interpreter's, byte for byte)
# ----------------------------------------------------------------------------------
    TEXTLIT t_msc_spud, "\360\237\245\224"
    TEXTLIT t_msc_type_nothing, "nothing"
    TEXTLIT t_msc_type_int, "int"
    TEXTLIT t_msc_type_float, "float"
    TEXTLIT t_msc_type_text, "text"
    TEXTLIT t_msc_type_truth, "truth"
    TEXTLIT t_msc_type_list, "list"
    TEXTLIT t_msc_cant_turn, "I can't turn "
    TEXTLIT t_msc_cant_quote, "I can't turn \""
    TEXTLIT t_msc_into_num, " into a number."
    TEXTLIT t_msc_quote_num, "\" into a number."
    TEXTLIT t_msc_into_whole, " into a whole number."
    TEXTLIT t_msc_quote_whole, "\" into a whole number."
    TEXTLIT t_msc_dot, "."
    TEXTLIT t_msc_abs, "abs"
    TEXTLIT t_msc_exit, "exit"
    TEXTLIT t_msc_neg_sqrt, "Negative numbers don't have a real square root."
    TEXTLIT t_msc_random_two, "'random' wants two numbers (a smallest and a biggest), or none at all."
    TEXTLIT t_msc_random_open, "random("
    TEXTLIT t_msc_random_tail, ") is backwards: the first number has to be the smaller one."
    TEXTLIT t_msc_sleep_head, "'sleep' needs a number, not "
    TEXTLIT t_msc_typed_head, "You typed '"
    TEXTLIT t_msc_typed_mid, "', but '"
    TEXTLIT t_msc_whole_tail, "' needs a whole number like 12."
    TEXTLIT t_msc_float_tail, "' needs a number like 2.5."
    TEXTLIT t_msc_ask_head, "ask \"...\" into "
    TEXTLIT t_msc_ask_tail, " as number   will politely ask again instead of stopping."
    TEXTLIT t_msc_eof, "The program asked for input, but there is no more."
    TEXTLIT t_msc_eof_hint, "If you piped input in, add one more line. In the playground, use the input box."
    TEXTLIT t_msc_not_number, "\360\237\245\224 That's not a number. Try again!\n"

# The names type_of gives back, in tag order: nothing, int, float, text, truth, list.
    .section .rodata.msc_type_names,"a",@progbits
    .balign 8
msc_type_names:
    .quad t_msc_type_nothing, t_msc_type_int, t_msc_type_float
    .quad t_msc_type_text, t_msc_type_truth, t_msc_type_list

# ----------------------------------------------------------------------------------
#  Mutable state: the stdin buffer and the cursor into it, and two timespecs for sleeping
# ----------------------------------------------------------------------------------
    .section .bss.msc_state,"aw",@nobits
    .balign 16
msc_in_pos:     .zero 8               # the next unread byte in msc_inbuf
msc_in_end:     .zero 8               # how many bytes msc_inbuf holds right now
msc_in_eof:     .zero 8               # 1 once the input has ended (for good)
msc_sleep_req:  .zero 16              # the timespec we ask nanosleep for
msc_sleep_rem:  .zero 16              # the time nanosleep says is left (after a signal)
    .section .bss.msc_inbuf,"aw",@nobits
    .balign 64
msc_inbuf:      .zero msc_inbuf_size  # the potato bin: lines are peeled off one at a time

# ==================================================================================
#  Number built-ins
# ==================================================================================

# bi_number(args, n, name) -> value: number(x)
#   An int or a float comes back as it is. Text is read the way the interpreter reads it
#   (p_parse_number from rt_float): "  42 ", "-0", "1e3" and "2.5" are numbers, "abc" is not.
#   Not a number: "I can't turn "<the text>" into a number."  Anything else:
#   "I can't turn <desc> into a number."
    .section .text.bi_number,"ax",@progbits
    .globl bi_number
bi_number:
    push rbx
    mov rax, QWORD PTR [rdi]          # the argument's tag
    mov rdx, QWORD PTR [rdi + 8]      # and its payload
    cmp rax, TAG_INT
    je .Lbi_number_done
    cmp rax, TAG_FLOAT
    je .Lbi_number_done
    cmp rax, TAG_TEXT
    jne .Lbi_number_other
    mov rbx, rdx                      # keep the text object for the message
    lea rdi, [rbx + 8]                # its bytes
    mov rsi, QWORD PTR [rbx]          # and its length
    call p_parse_number               # -> (tag, payload); tag 0 means "not a number"
    test rax, rax
    jnz .Lbi_number_done
    lea rdi, [rip + t_msc_cant_quote]
    mov rsi, rbx
    lea rdx, [rip + t_msc_quote_num]
    call msc_cat3                     # the message text
    mov rdi, rax
    xor esi, esi                      # no hint
    jmp p_fail
.Lbi_number_other:
    # any other value: "I can't turn <desc> into a number."
    lea rdi, [rip + t_msc_cant_turn]
    mov rsi, rax                      # the tag (rdx still holds the payload)
    lea rcx, [rip + t_msc_into_num]
    xor r8d, r8d
    jmp p_fail_msg3
.Lbi_number_done:
    pop rbx
    ret

# bi_int(args, n, name) -> int: int(x), a whole number. Decimals are cut off (toward zero).
#   An int comes back as it is. A float is cut (too big: "That number got too big").
#   Text is parsed: an int stays, a float is cut. Not a number:
#   "I can't turn "<the text>" into a whole number."  Anything else:
#   "I can't turn <desc> into a whole number."
    .section .text.bi_int,"ax",@progbits
    .globl bi_int
bi_int:
    push rbx
    mov rax, QWORD PTR [rdi]
    mov rdx, QWORD PTR [rdi + 8]
    cmp rax, TAG_INT
    je .Lbi_int_done
    cmp rax, TAG_FLOAT
    je .Lbi_int_float
    cmp rax, TAG_TEXT
    jne .Lbi_int_other
    mov rbx, rdx
    lea rdi, [rbx + 8]
    mov rsi, QWORD PTR [rbx]
    call p_parse_number
    cmp rax, TAG_INT
    je .Lbi_int_done
    cmp rax, TAG_FLOAT
    je .Lbi_int_float
    lea rdi, [rip + t_msc_cant_quote]     # not a number (tag 0)
    mov rsi, rbx
    lea rdx, [rip + t_msc_quote_whole]
    call msc_cat3
    mov rdi, rax
    xor esi, esi
    jmp p_fail
.Lbi_int_float:
    mov rdi, rdx                      # the float's bits
    call msc_f2i                      # cut it, or fail when it does not fit
    jmp .Lbi_int_done
.Lbi_int_other:
    lea rdi, [rip + t_msc_cant_turn]
    mov rsi, rax
    lea rcx, [rip + t_msc_into_whole]
    xor r8d, r8d
    jmp p_fail_msg3
.Lbi_int_done:
    pop rbx
    ret

# bi_float(args, n, name) -> float: float(x), a decimal number.
#   An int becomes a float (rounded to the nearest double). A float comes back as it is.
#   Text: parsed like number(), and an int from the text becomes a float too.
#   Not a number: "I can't turn "<the text>" into a number."  Anything else:
#   "I can't turn <desc> into a number."
    .section .text.bi_float,"ax",@progbits
    .globl bi_float
bi_float:
    push rbx
    mov rax, QWORD PTR [rdi]
    mov rdx, QWORD PTR [rdi + 8]
    cmp rax, TAG_INT
    je .Lbi_float_from_int
    cmp rax, TAG_FLOAT
    je .Lbi_float_done
    cmp rax, TAG_TEXT
    jne .Lbi_float_other
    mov rbx, rdx
    lea rdi, [rbx + 8]
    mov rsi, QWORD PTR [rbx]
    call p_parse_number
    test rax, rax
    jz .Lbi_float_not_number
    cmp rax, TAG_INT
    je .Lbi_float_from_int            # an int from the text: make it a float
    jmp .Lbi_float_done               # a float from the text: as it is
.Lbi_float_from_int:
    cvtsi2sd xmm0, rdx                # the int, as the nearest double
    movq rdx, xmm0
    mov eax, TAG_FLOAT
.Lbi_float_done:
    pop rbx
    ret
.Lbi_float_not_number:
    lea rdi, [rip + t_msc_cant_quote]
    mov rsi, rbx
    lea rdx, [rip + t_msc_quote_num]
    call msc_cat3
    mov rdi, rax
    xor esi, esi
    jmp p_fail
.Lbi_float_other:
    lea rdi, [rip + t_msc_cant_turn]
    mov rsi, rax
    lea rcx, [rip + t_msc_into_num]
    xor r8d, r8d
    jmp p_fail_msg3

# bi_text(args, n, name) -> text: text(x). The Display form of any value, as `say` shows it.
    .section .text.bi_text,"ax",@progbits
    .globl bi_text
bi_text:
    sub rsp, 8                        # keeps rsp aligned for the call
    mov rsi, QWORD PTR [rdi + 8]      # the payload first: rdi is about to be reused
    mov rdi, QWORD PTR [rdi]          # the tag
    call p_to_text                    # -> rax = the text object
    mov rdx, rax
    mov eax, TAG_TEXT
    add rsp, 8
    ret

# bi_round, bi_floor, bi_ceil (args, n, name) -> int: round(x), floor(x), ceil(x).
#   An int comes back as it is. A float becomes the whole number next to it: round goes to
#   the nearest, and halves go AWAY from zero (round(2.5) is 3, round(-2.5) is -3); floor
#   goes down; ceil goes up. Anything else: "'<name>' wants a number, but got <desc>."
#   Each one only picks its mode and jumps to msc_rounding.
    .section .text.bi_round,"ax",@progbits
    .globl bi_round
bi_round:
    xor ecx, ecx                      # mode 0: round
    jmp msc_rounding

    .section .text.bi_floor,"ax",@progbits
    .globl bi_floor
bi_floor:
    mov ecx, 1                        # mode 1: floor
    jmp msc_rounding

    .section .text.bi_ceil,"ax",@progbits
    .globl bi_ceil
bi_ceil:
    mov ecx, 2                        # mode 2: ceil
    jmp msc_rounding

# msc_rounding(args, n, name, ecx = mode 0 round / 1 floor / 2 ceil) -> value
#   The shared body of round, floor and ceil (see bi_round above).
    .section .text.msc_rounding,"ax",@progbits
msc_rounding:
    push rbx
    push r12
    push r13                          # three pushes: rsp is aligned again
    mov r12, rdx                      # the name, for the message
    mov r13d, ecx                     # the mode
    mov rax, QWORD PTR [rdi]          # the tag
    mov rdx, QWORD PTR [rdi + 8]      # the payload
    cmp rax, TAG_INT
    je .Lmsc_rounding_done            # an int is already a whole number
    cmp rax, TAG_FLOAT
    jne .Lmsc_rounding_bad
    mov rdi, rdx                      # the float's bits
    mov esi, r13d
    call msc_round_int                # -> (TAG_INT, the whole number)
    jmp .Lmsc_rounding_done
.Lmsc_rounding_bad:
    mov rcx, rdx                      # p_fail_wants(name, "a number", tag, payload)
    mov rdx, rax
    mov rdi, r12
    lea rsi, [rip + p_txt_k_number]
    pop r13
    pop r12
    pop rbx
    jmp p_fail_wants
.Lmsc_rounding_done:
    pop r13
    pop r12
    pop rbx
    ret

# msc_round_int(rdi = the bits of a float, esi = mode 0 round / 1 floor / 2 ceil)
#   -> (rax = TAG_INT, rdx = the whole number), or "That number got too big" when it does not fit.
#   There is no roundsd here (that is SSE4.1, and we only use the baseline). So we do it by hand:
#   cut the float to an integer t (cvttsd2si truncates toward zero, exactly), then step t up
#   or down by one when the rule says so. Floats of 2^52 and up are already whole numbers.
    .section .text.msc_round_int,"ax",@progbits
msc_round_int:
    mov rax, rdi
    btr rax, 63                       # rax = |f|. A positive double's bits sort like its value.
    movabs rcx, 0x4330000000000000    # 2^52
    cmp rax, rcx
    jae msc_f2i                       # already a whole number: only the range check is left
    movq xmm0, rdi                    # xmm0 = f
    cvttsd2si rdx, xmm0               # rdx = t = f cut toward zero (exact, since |f| < 2^52)
    cvtsi2sd xmm1, rdx                # xmm1 = t as a double (exact too)
    cmp esi, 1
    je .Lmsc_round_int_floor
    cmp esi, 2
    je .Lmsc_round_int_ceil
    # round: d = f - t is exact (it is the fraction of f). Halves go away from zero:
    # d >= 0.5 steps up, d <= -0.5 steps down, anything else stays at t.
    movapd xmm2, xmm0
    subsd xmm2, xmm1                  # xmm2 = d
    movabs rax, 0x3FE0000000000000    # 0.5
    movq xmm3, rax
    ucomisd xmm2, xmm3
    jae .Lmsc_round_int_up
    movabs rax, 0xBFE0000000000000    # -0.5
    movq xmm3, rax
    ucomisd xmm2, xmm3
    jbe .Lmsc_round_int_down
    jmp .Lmsc_round_int_done
.Lmsc_round_int_floor:
    # floor: t is above f only when f is a negative fraction (t = -2 for -2.5), so step down
    ucomisd xmm1, xmm0
    ja .Lmsc_round_int_down
    jmp .Lmsc_round_int_done
.Lmsc_round_int_ceil:
    # ceil: t is below f only when f is a positive fraction, so step up
    ucomisd xmm0, xmm1
    ja .Lmsc_round_int_up
    jmp .Lmsc_round_int_done
.Lmsc_round_int_up:
    inc rdx
    jmp .Lmsc_round_int_done
.Lmsc_round_int_down:
    dec rdx
.Lmsc_round_int_done:
    mov eax, TAG_INT
    ret

# msc_f2i(rdi = the bits of a float) -> (rax = TAG_INT, rdx = the float cut to an int)
#   The interpreter's float_to_int: a float from -9.223372036854776e18 (included) up to
#   9.223372036854776e18 (not included) becomes an int by cutting toward zero. Anything else,
#   including inf, is "That number got too big for a potato." (p_too_big, which never returns).
#   (Cutting first and then checking gives the same answer, so we check the float itself.)
    .section .text.msc_f2i,"ax",@progbits
msc_f2i:
    movq xmm0, rdi
    movabs rax, 0x43E0000000000000    # 2^63 as a double
    movq xmm1, rax
    ucomisd xmm0, xmm1
    jae .Lmsc_f2i_too_big             # f >= 2^63
    movabs rax, 0xC3E0000000000000    # -2^63
    movq xmm1, rax
    ucomisd xmm0, xmm1
    jb .Lmsc_f2i_too_big              # f < -2^63 (a NaN would land here too)
    cvttsd2si rdx, xmm0               # cut toward zero: the int we want
    mov eax, TAG_INT
    ret
.Lmsc_f2i_too_big:
    jmp p_too_big

# bi_abs(args, n, name) -> value: abs(x).
#   An int: its size, with no minus sign. The smallest int has no positive partner, so that
#   one is "That number got too big for a potato." A float: its sign bit is cleared.
#   Anything else: "'abs' wants a number, but got <desc>."
    .section .text.bi_abs,"ax",@progbits
    .globl bi_abs
bi_abs:
    mov rax, QWORD PTR [rdi]
    mov rdx, QWORD PTR [rdi + 8]
    cmp rax, TAG_INT
    je .Lbi_abs_int
    cmp rax, TAG_FLOAT
    je .Lbi_abs_float
    mov rcx, rdx                      # p_fail_wants("abs", "a number", tag, payload)
    mov rdx, rax
    lea rdi, [rip + t_msc_abs]
    lea rsi, [rip + p_txt_k_number]
    jmp p_fail_wants
.Lbi_abs_int:
    movabs rcx, 0x8000000000000000    # the smallest int, -9223372036854775808
    cmp rdx, rcx
    je p_too_big
    test rdx, rdx
    jns .Lbi_abs_done
    neg rdx
.Lbi_abs_done:
    mov eax, TAG_INT
    ret
.Lbi_abs_float:
    btr rdx, 63                       # clear the sign bit: -2.5 becomes 2.5, -0.0 becomes 0.0
    mov eax, TAG_FLOAT
    ret

# bi_sqrt(args, n, name) -> float: sqrt(x). An int counts as its float value.
#   A negative number: "Negative numbers don't have a real square root." (no hint).
#   Anything else: "'sqrt' wants a number, but got <desc>."
    .section .text.bi_sqrt,"ax",@progbits
    .globl bi_sqrt
bi_sqrt:
    push rbx
    mov rbx, rdx                      # the name, for the message
    mov rax, QWORD PTR [rdi]
    mov rdx, QWORD PTR [rdi + 8]
    cmp rax, TAG_INT
    je .Lbi_sqrt_int
    cmp rax, TAG_FLOAT
    jne .Lbi_sqrt_bad
    movq xmm0, rdx
    jmp .Lbi_sqrt_check
.Lbi_sqrt_int:
    cvtsi2sd xmm0, rdx
.Lbi_sqrt_check:
    xorpd xmm1, xmm1                  # 0.0
    ucomisd xmm0, xmm1
    jb .Lbi_sqrt_negative             # below zero (-0.0 is not below zero)
    sqrtsd xmm0, xmm0                 # the hardware square root, correctly rounded
    movq rdx, xmm0
    mov eax, TAG_FLOAT
    pop rbx
    ret
.Lbi_sqrt_negative:
    pop rbx
    lea rdi, [rip + t_msc_neg_sqrt]
    xor esi, esi
    jmp p_fail
.Lbi_sqrt_bad:
    mov rcx, rdx                      # p_fail_wants(name, "a number", tag, payload)
    mov rdx, rax
    mov rdi, rbx
    lea rsi, [rip + p_txt_k_number]
    pop rbx
    jmp p_fail_wants

# bi_time(args, n, name) -> int: time(), milliseconds since 1970.
    .section .text.bi_time,"ax",@progbits
    .globl bi_time
bi_time:
    sub rsp, 8                        # keeps rsp aligned for the call
    call p_now_ms
    add rsp, 8
    mov rdx, rax
    mov eax, TAG_INT
    ret

# ==================================================================================
#  Chance: random, potato, potato_fact
# ==================================================================================

# bi_random(args, n, name) -> value
#   No arguments: a float from 0 up to, not including, 1 (p_rng_float).
#   Two whole numbers lo and hi: a whole number from lo to hi, both included (p_rng_range,
#   the same dice as the interpreter, so a seed gives the same numbers in both).
#   One argument: "'random' wants two numbers (a smallest and a biggest), or none at all."
#   A number that is not whole: "'random' wants a whole number, but got <desc>."
#   lo > hi: "random(<lo>, <hi>) is backwards: the first number has to be the smaller one."
    .section .text.bi_random,"ax",@progbits
    .globl bi_random
bi_random:
    push rbx
    push r12
    push r13                          # three pushes: rsp is aligned again
    mov rbx, rdx                      # the name, for "wants a whole number"
    mov r12, rdi                      # the arguments
    mov r13, rsi                      # how many of them
    test r13, r13
    jnz .Lbi_random_with_args
    call p_rng_float                  # no arguments: a float in [0, 1)
    mov rdx, rax
    mov eax, TAG_FLOAT
    jmp .Lbi_random_done
.Lbi_random_with_args:
    cmp r13, 1
    je .Lbi_random_one
    cmp QWORD PTR [r12], TAG_INT      # lo must be a whole number (checked first, like the interpreter)
    jne .Lbi_random_lo_bad
    cmp QWORD PTR [r12 + 16], TAG_INT # then hi
    jne .Lbi_random_hi_bad
    mov r13, QWORD PTR [r12 + 8]      # r13 = lo
    mov r12, QWORD PTR [r12 + 24]     # r12 = hi
    cmp r13, r12
    jg .Lbi_random_backwards
    mov rdi, r13
    mov rsi, r12
    call p_rng_range                  # a whole number from lo to hi
    mov rdx, rax
    mov eax, TAG_INT
    jmp .Lbi_random_done
.Lbi_random_one:
    lea rdi, [rip + t_msc_random_two]
    xor esi, esi
    jmp p_fail
.Lbi_random_lo_bad:
    mov rdi, rbx
    lea rsi, [rip + p_txt_k_int]
    mov rdx, QWORD PTR [r12]
    mov rcx, QWORD PTR [r12 + 8]
    pop r13
    pop r12
    pop rbx
    jmp p_fail_wants
.Lbi_random_hi_bad:
    mov rdi, rbx
    lea rsi, [rip + p_txt_k_int]
    mov rdx, QWORD PTR [r12 + 16]
    mov rcx, QWORD PTR [r12 + 24]
    pop r13
    pop r12
    pop rbx
    jmp p_fail_wants
.Lbi_random_backwards:
    # "random(<lo>, <hi>) is backwards: ..." with r13 = lo and r12 = hi. Five pieces for p_cat.
    sub rsp, 80
    mov QWORD PTR [rsp], TAG_TEXT
    lea rax, [rip + t_msc_random_open]
    mov QWORD PTR [rsp + 8], rax
    mov QWORD PTR [rsp + 16], TAG_INT
    mov QWORD PTR [rsp + 24], r13
    mov QWORD PTR [rsp + 32], TAG_TEXT
    lea rax, [rip + p_txt_comma_sp]
    mov QWORD PTR [rsp + 40], rax
    mov QWORD PTR [rsp + 48], TAG_INT
    mov QWORD PTR [rsp + 56], r12
    mov QWORD PTR [rsp + 64], TAG_TEXT
    lea rax, [rip + t_msc_random_tail]
    mov QWORD PTR [rsp + 72], rax
    mov rdi, rsp
    mov esi, 5
    call p_cat                        # rdx = the message text
    mov rdi, rdx
    xor esi, esi
    jmp p_fail
.Lbi_random_done:
    pop r13
    pop r12
    pop rbx
    ret

# bi_potato(args, n, name) -> text: a random potato variety, from the baker's p_varieties table.
#   The table is .quad count, then count text objects. One random index, chosen like pick().
    .section .text.bi_potato,"ax",@progbits
    .globl bi_potato
bi_potato:
    push rbx                          # rbx = the table
    lea rbx, [rip + p_varieties]
    mov rsi, QWORD PTR [rbx]          # the count
    dec rsi                           # the largest index
    xor edi, edi                      # the smallest index is 0
    call p_rng_range                  # rax = the index
    mov rdx, QWORD PTR [rbx + rax * 8 + 8]
    mov eax, TAG_TEXT
    pop rbx
    ret

# bi_potato_fact(args, n, name) -> text: a random true potato fact, from p_facts (same shape).
    .section .text.bi_potato_fact,"ax",@progbits
    .globl bi_potato_fact
bi_potato_fact:
    push rbx
    lea rbx, [rip + p_facts]
    mov rsi, QWORD PTR [rbx]
    dec rsi
    xor edi, edi
    call p_rng_range
    mov rdx, QWORD PTR [rbx + rax * 8 + 8]
    mov eax, TAG_TEXT
    pop rbx
    ret

# bi_spud(args, n, name) -> text: spud(), the potato emoji.
    .section .text.bi_spud,"ax",@progbits
    .globl bi_spud
bi_spud:
    lea rdx, [rip + t_msc_spud]
    mov eax, TAG_TEXT
    ret

# bi_type_of(args, n, name) -> text: "int", "float", "text", "truth", "list" or "nothing".
#   The tag is the index into msc_type_names (the tags are 0 to 5 in that order).
    .section .text.bi_type_of,"ax",@progbits
    .globl bi_type_of
bi_type_of:
    mov rax, QWORD PTR [rdi]          # the tag
    cmp rax, TAG_LIST
    jbe .Lbi_type_of_ok
    xor eax, eax                      # a tag we do not know counts as nothing (never happens)
.Lbi_type_of_ok:
    lea rcx, [rip + msc_type_names]
    mov rdx, QWORD PTR [rcx + rax * 8]
    mov eax, TAG_TEXT
    ret

# ==================================================================================
#  Text to number helpers
# ==================================================================================

# msc_parse_i64(rdi = bytes, rsi = length) -> rax = the value, edx = 1 (or 0 for "no")
#   Rust's i64::from_str: an optional + or -, then one or more ASCII digits, and the number must
#   fit an i64. -9223372036854775808 fits, 9223372036854775808 does not. Nothing else is allowed.
#   We build the magnitude as an unsigned number and stop as soon as it passes the limit.
    .section .text.msc_parse_i64,"ax",@progbits
msc_parse_i64:
    xor r8d, r8d                      # r8 = the index of the next byte
    xor r9d, r9d                      # r9 = 1 when the number is negative
    xor r10d, r10d                    # r10 = how many digits we have seen
    xor eax, eax                      # rax = the magnitude so far
    test rsi, rsi
    jz .Lmsc_parse_i64_bad            # no bytes at all
    movzx ecx, BYTE PTR [rdi]
    cmp ecx, '+'
    je .Lmsc_parse_i64_skip_sign
    cmp ecx, '-'
    jne .Lmsc_parse_i64_digits
    mov r9d, 1
.Lmsc_parse_i64_skip_sign:
    inc r8
.Lmsc_parse_i64_digits:
    cmp r8, rsi
    jae .Lmsc_parse_i64_end
    movzx ecx, BYTE PTR [rdi + r8]
    sub ecx, '0'                      # ecx = the digit, if this is a digit at all
    cmp ecx, 9
    ja .Lmsc_parse_i64_bad            # not an ASCII digit
    mov r11, 10
    mul r11                           # rdx:rax = magnitude * 10
    jc .Lmsc_parse_i64_bad            # it no longer fits in 64 bits
    add rax, rcx                      # + the digit
    jc .Lmsc_parse_i64_bad
    mov r11, 0x7FFFFFFFFFFFFFFF      # the biggest magnitude: 2^63 - 1
    add r11, r9                       # ...or 2^63 when the number is negative
    cmp rax, r11
    ja .Lmsc_parse_i64_bad            # too big for an i64
    inc r10
    inc r8
    jmp .Lmsc_parse_i64_digits
.Lmsc_parse_i64_end:
    test r10, r10
    jz .Lmsc_parse_i64_bad            # a sign with no digits after it
    test r9, r9
    jz .Lmsc_parse_i64_positive
    neg rax                           # -2^63 is fine: neg leaves 2^63 as it is
.Lmsc_parse_i64_positive:
    mov edx, 1
    ret
.Lmsc_parse_i64_bad:
    xor eax, eax
    xor edx, edx
    ret

# msc_to_u64(xmm0 = a double that is 0 or more, or +inf) -> rax = that number as a u64,
#   cut toward zero, and u64::MAX when it is too big (the way Rust's `as u64` works).
    .section .text.msc_to_u64,"ax",@progbits
msc_to_u64:
    movabs rax, 0x43E0000000000000    # 2^63
    movq xmm1, rax
    ucomisd xmm0, xmm1
    jae .Lmsc_to_u64_high
    cvttsd2si rax, xmm0               # below 2^63 it fits a signed int already
    ret
.Lmsc_to_u64_high:
    movabs rax, 0x43F0000000000000    # 2^64
    movq xmm1, rax
    ucomisd xmm0, xmm1
    jae .Lmsc_to_u64_max
    movabs rax, 0x43E0000000000000    # 2^63 again: take it off, convert, then put it back
    movq xmm1, rax
    subsd xmm0, xmm1                  # now 0 up to 2^63
    cvttsd2si rax, xmm0
    bts rax, 63                       # bit 63 is the 2^63 we took off
    ret
.Lmsc_to_u64_max:
    mov rax, -1                       # u64::MAX
    ret

# ==================================================================================
#  Text helpers for messages
# ==================================================================================

# msc_cat3(rdi, rsi, rdx = text objects) -> rax = a new text: the three joined together.
    .section .text.msc_cat3,"ax",@progbits
msc_cat3:
    sub rsp, 56                       # room for three (tag, payload) pieces, and aligned
    mov QWORD PTR [rsp], TAG_TEXT
    mov QWORD PTR [rsp + 8], rdi
    mov QWORD PTR [rsp + 16], TAG_TEXT
    mov QWORD PTR [rsp + 24], rsi
    mov QWORD PTR [rsp + 32], TAG_TEXT
    mov QWORD PTR [rsp + 40], rdx
    mov rdi, rsp
    mov esi, 3
    call p_cat                        # rdx = the joined text
    mov rax, rdx
    add rsp, 56
    ret

# msc_cat5(rdi, rsi, rdx, rcx, r8 = text objects) -> rax = a new text: the five joined together.
    .section .text.msc_cat5,"ax",@progbits
msc_cat5:
    sub rsp, 88                       # room for five (tag, payload) pieces, and aligned
    mov QWORD PTR [rsp], TAG_TEXT
    mov QWORD PTR [rsp + 8], rdi
    mov QWORD PTR [rsp + 16], TAG_TEXT
    mov QWORD PTR [rsp + 24], rsi
    mov QWORD PTR [rsp + 32], TAG_TEXT
    mov QWORD PTR [rsp + 40], rdx
    mov QWORD PTR [rsp + 48], TAG_TEXT
    mov QWORD PTR [rsp + 56], rcx
    mov QWORD PTR [rsp + 64], TAG_TEXT
    mov QWORD PTR [rsp + 72], r8
    mov rdi, rsp
    mov esi, 5
    call p_cat
    mov rax, rdx
    add rsp, 88
    ret

# ==================================================================================
#  Input: ask, and in con
# ==================================================================================

# msc_refill(): one read(2) of up to msc_inbuf_size bytes from stdin (again on EINTR).
#   On success: msc_in_pos = 0, msc_in_end = the bytes read. At the end of the input, or on an
#   error (which we treat the same way), msc_in_eof = 1 and nothing is waiting.
    .section .text.msc_refill,"ax",@progbits
msc_refill:
.Lmsc_refill_again:
    mov eax, SYS_READ                 # read(0, msc_inbuf, msc_inbuf_size)
    xor edi, edi                      # fd 0 is stdin
    lea rsi, [rip + msc_inbuf]
    mov edx, msc_inbuf_size
    syscall                           # trashes rcx and r11 (we do not need them), returns in rax
    cmp rax, -4                       # EINTR: a signal came in, so just read again
    je .Lmsc_refill_again
    test rax, rax
    jle .Lmsc_refill_eof              # 0 is the end of the input; negative is an error (same thing)
    mov QWORD PTR [rip + msc_in_pos], 0
    mov QWORD PTR [rip + msc_in_end], rax
    ret
.Lmsc_refill_eof:
    mov QWORD PTR [rip + msc_in_pos], 0
    mov QWORD PTR [rip + msc_in_end], 0
    mov QWORD PTR [rip + msc_in_eof], 1
    ret

# msc_clean_line(rdi = a line text object) -> rax = the same object, or 0 when it is not valid UTF-8.
#   Trailing '\r' bytes are dropped (the length is just made shorter), like the interpreter's
#   line reader does for Windows line ends. A line whose bytes are not valid UTF-8 counts as
#   "no line" there too, so we say the same here.
    .section .text.msc_clean_line,"ax",@progbits
msc_clean_line:
    push rbx
    mov rbx, rdi
    mov rcx, QWORD PTR [rbx]          # the length
.Lmsc_clean_line_cr:
    test rcx, rcx
    jz .Lmsc_clean_line_check
    cmp BYTE PTR [rbx + rcx + 7], 13  # the last byte is at rbx + 8 + (len - 1)
    jne .Lmsc_clean_line_check
    dec rcx
    jmp .Lmsc_clean_line_cr
.Lmsc_clean_line_check:
    mov QWORD PTR [rbx], rcx
    lea rdi, [rbx + 8]
    mov rsi, rcx
    call msc_utf8_valid
    test eax, eax
    jz .Lmsc_clean_line_bad
    mov rax, rbx
    pop rbx
    ret
.Lmsc_clean_line_bad:
    xor eax, eax
    pop rbx
    ret

# msc_utf8_valid(rdi = bytes, rsi = length) -> eax = 1 when the bytes are valid UTF-8, else 0.
#   The same rules as Rust's str::from_utf8: no overlong forms (C0, C1, E0 80.., F0 80..),
#   no surrogates (ED A0..), and nothing past U+10FFFF (F4 90.., F5 and up are out).
    .section .text.msc_utf8_valid,"ax",@progbits
msc_utf8_valid:
    xor ecx, ecx                      # rcx = the index of the next character's first byte
.Lmsc_utf8_next:
    cmp rcx, rsi
    jae .Lmsc_utf8_yes                # every character checked out
    movzx eax, BYTE PTR [rdi + rcx]
    cmp eax, 0x80
    jb .Lmsc_utf8_ascii               # 00..7F: one byte
    cmp eax, 0xC2
    jb .Lmsc_utf8_no                  # 80..C1: a stray continuation byte, or an overlong lead
    cmp eax, 0xE0
    jb .Lmsc_utf8_two                 # C2..DF: two bytes
    cmp eax, 0xF0
    jb .Lmsc_utf8_three               # E0..EF: three bytes
    cmp eax, 0xF4
    jbe .Lmsc_utf8_four               # F0..F4: four bytes
    jmp .Lmsc_utf8_no                 # F5..FF never appear in UTF-8
.Lmsc_utf8_ascii:
    inc rcx
    jmp .Lmsc_utf8_next
.Lmsc_utf8_two:
    mov edx, 2                        # how many bytes this character has
    mov r8d, 0x80                     # the range the second byte must be in
    mov r9d, 0xBF
    jmp .Lmsc_utf8_rest
.Lmsc_utf8_three:
    mov edx, 3
    mov r8d, 0x80
    mov r9d, 0xBF
    cmp eax, 0xE0
    jne .Lmsc_utf8_three_ed
    mov r8d, 0xA0                     # E0 must be followed by A0..BF (no overlong forms)
    jmp .Lmsc_utf8_rest
.Lmsc_utf8_three_ed:
    cmp eax, 0xED
    jne .Lmsc_utf8_rest
    mov r9d, 0x9F                     # ED must be followed by 80..9F (no surrogates)
    jmp .Lmsc_utf8_rest
.Lmsc_utf8_four:
    mov edx, 4
    mov r8d, 0x80
    mov r9d, 0xBF
    cmp eax, 0xF0
    jne .Lmsc_utf8_four_f4
    mov r8d, 0x90                     # F0 must be followed by 90..BF (no overlong forms)
    jmp .Lmsc_utf8_rest
.Lmsc_utf8_four_f4:
    cmp eax, 0xF4
    jne .Lmsc_utf8_rest
    mov r9d, 0x8F                     # F4 must be followed by 80..8F (nothing past U+10FFFF)
.Lmsc_utf8_rest:
    lea r10, [rcx + rdx]              # the index just past this character
    cmp r10, rsi
    ja .Lmsc_utf8_no                  # the bytes stop in the middle of the character
    movzx eax, BYTE PTR [rdi + rcx + 1]
    cmp eax, r8d                      # the second byte, against its own range
    jb .Lmsc_utf8_no
    cmp eax, r9d
    ja .Lmsc_utf8_no
    lea r11, [rcx + 2]                # the third byte onward must each be 10xxxxxx
.Lmsc_utf8_more:
    cmp r11, r10
    jae .Lmsc_utf8_char_done
    movzx eax, BYTE PTR [rdi + r11]
    and eax, 0xC0
    cmp eax, 0x80
    jne .Lmsc_utf8_no
    inc r11
    jmp .Lmsc_utf8_more
.Lmsc_utf8_char_done:
    mov rcx, r10                      # on to the next character
    jmp .Lmsc_utf8_next
.Lmsc_utf8_yes:
    mov eax, 1
    ret
.Lmsc_utf8_no:
    xor eax, eax
    ret

# msc_read_line() -> rax = the next line of stdin as a text object, or 0 when there is none.
#   The line has no '\n' and no trailing '\r'. Lines of any length work: the stdin buffer is
#   64 KiB, and a longer line is gathered piece by piece in a string builder (sb_*).
#   Before we wait for input, p_input has already flushed the prompt.
    .section .text.msc_read_line,"ax",@progbits
msc_read_line:
    push rbx                          # rbx = where the next unread byte is
    push r12                          # r12 = the builder for a line that spans reads (0 = none yet)
    push r13                          # r13 = where the bytes waiting in the buffer end
    xor r12d, r12d
.Lmsc_read_line_again:
    mov rbx, QWORD PTR [rip + msc_in_pos]
    mov r13, QWORD PTR [rip + msc_in_end]
    cmp rbx, r13
    jb .Lmsc_read_line_scan           # some bytes are waiting in the buffer
    cmp QWORD PTR [rip + msc_in_eof], 0
    jne .Lmsc_read_line_end           # the input has ended
    call msc_refill                   # read more (or find out that the input has ended)
    jmp .Lmsc_read_line_again
.Lmsc_read_line_scan:
    # look for '\n' among the waiting bytes. repne scasb stops just past the first match.
    lea rdi, [rip + msc_inbuf]
    add rdi, rbx
    mov rcx, r13
    sub rcx, rbx                      # how many bytes to look at
    mov al, 10                        # '\n'
    repne scasb
    jne .Lmsc_read_line_partial       # no newline yet: keep these bytes and read more
    # found it: rdi is just past the '\n', so the line ends one byte before rdi
    lea rax, [rip + msc_inbuf]
    sub rdi, rax                      # as an offset into the buffer
    mov QWORD PTR [rip + msc_in_pos], rdi   # the '\n' is used up too
    dec rdi                           # the offset of the '\n' is where the line's bytes end
    mov r13, rdi
    test r12, r12
    jnz .Lmsc_read_line_finish_builder
    # the whole line is in the buffer: copy it into a text object of its own
    lea rdi, [rip + msc_inbuf]
    add rdi, rbx
    mov rsi, r13
    sub rsi, rbx                      # the length
    call p_text_from
    jmp .Lmsc_read_line_check
.Lmsc_read_line_finish_builder:
    # the line began in an earlier read: add its last piece, then finish the text
    mov rdi, r12
    lea rsi, [rip + msc_inbuf]
    add rsi, rbx
    mov rdx, r13
    sub rdx, rbx
    call sb_bytes
    mov rdi, r12
    call sb_finish                    # rax = the whole line
    jmp .Lmsc_read_line_check
.Lmsc_read_line_partial:
    # no newline among the waiting bytes: they belong to this line, so add them to the builder
    mov QWORD PTR [rip + msc_in_pos], r13
    test r12, r12
    jnz .Lmsc_read_line_have_builder
    call sb_new
    mov r12, rax
.Lmsc_read_line_have_builder:
    mov rdi, r12
    lea rsi, [rip + msc_inbuf]
    add rsi, rbx
    mov rdx, r13
    sub rdx, rbx
    call sb_bytes
    jmp .Lmsc_read_line_again
.Lmsc_read_line_end:
    # the input has ended. A last line with no '\n' still counts, but only if it has bytes.
    test r12, r12
    jz .Lmsc_read_line_none
    mov rdi, r12
    call sb_finish
    jmp .Lmsc_read_line_check
.Lmsc_read_line_none:
    xor eax, eax
    jmp .Lmsc_read_line_out
.Lmsc_read_line_check:
    mov rdi, rax
    call msc_clean_line               # drop trailing '\r's, check the UTF-8 (rax = the line or 0)
.Lmsc_read_line_out:
    pop r13
    pop r12
    pop rbx
    ret

# p_input(edi = kind, (rsi, rdx) = the prompt value, rcx = the variable's name text) -> value
#   kind 0: a whole number (int), 1: a float, 2: text, 3: a number (asks again until it gets one).
#   The prompt is turned into text once, then, for every try: it is written out (no newline),
#   stdout is flushed (always, before we wait for the user), and one line is read and trimmed
#   (trim = Rust's trim, white space on both ends).
#   When it goes wrong, the program stops with the interpreter's words (p_fail):
#     no line at all:  "The program asked for input, but there is no more."
#     kind 0, not a whole number that fits an i64:  "You typed '<t>', but '<name>' needs a whole
#                      number like 12." + the hint about "ask ... as number"
#     kind 1, not a number:  "You typed '<t>', but '<name>' needs a number like 2.5."
#   The one soft case: kind 3, not a number, prints "🥔 That's not a number. Try again!" and
#   asks again, with the prompt.
    .section .text.p_input,"ax",@progbits
    .globl p_input
p_input:
    push rbx
    push r12
    push r13
    push r14
    push r15                          # five pushes: rsp is aligned again
    mov r12d, edi                     # the kind
    mov r13, rcx                      # the variable's name
    mov rdi, rsi                      # the prompt's tag
    mov rsi, rdx                      # the prompt's payload
    call p_to_text
    mov r14, rax                      # the prompt, as text (the same for every try)
.Lp_input_ask:
    mov rdi, r14
    call p_out_text                   # show the prompt, with no newline
    call p_out_flush                  # always flush before we wait for the user
    call msc_read_line                # rax = the line as text, or 0 when there is none
    test rax, rax
    jz .Lp_input_no_more
    mov r15, rax                      # r15 = the line
    lea rdi, [r15 + 8]
    mov rsi, QWORD PTR [r15]
    call p_trim_bounds                # rax = start, rdx = end of the trimmed part
    mov rbx, rax                      # rbx = start
    mov rsi, rdx
    sub rsi, rax                      # rsi = the trimmed length
    lea rdi, [r15 + rbx + 8]          # the trimmed bytes
    call p_text_from                  # a copy of them: t, the trimmed line
    mov r15, rax                      # r15 = t
    cmp r12d, 2
    je .Lp_input_text
    cmp r12d, 0
    je .Lp_input_int
    cmp r12d, 1
    je .Lp_input_float
    # kind 3: a number. Anything else says so, and then the prompt comes again.
    lea rdi, [r15 + 8]
    mov rsi, QWORD PTR [r15]
    call p_parse_number
    test rax, rax
    jnz .Lp_input_ret                 # (rax, rdx) is the number
    lea rdi, [rip + t_msc_not_number]
    call p_out_text
    jmp .Lp_input_ask
.Lp_input_text:
    mov rdx, r15
    mov eax, TAG_TEXT
    jmp .Lp_input_ret
.Lp_input_int:
    lea rdi, [r15 + 8]
    mov rsi, QWORD PTR [r15]
    call msc_parse_i64                # rax = the value, edx = 1 when it is a whole number
    test edx, edx
    jz .Lp_input_bad_int
    mov rdx, rax
    mov eax, TAG_INT
    jmp .Lp_input_ret
.Lp_input_bad_int:
    # "You typed '<t>', but '<name>' needs a whole number like 12." + the "ask" hint
    lea rdi, [rip + t_msc_typed_head]
    mov rsi, r15
    lea rdx, [rip + t_msc_typed_mid]
    mov rcx, r13
    lea r8, [rip + t_msc_whole_tail]
    call msc_cat5
    mov rbx, rax                      # the message
    lea rdi, [rip + t_msc_ask_head]   # the hint: ask "..." into <name> as number ...
    mov rsi, r13
    lea rdx, [rip + t_msc_ask_tail]
    call msc_cat3
    mov rsi, rax
    mov rdi, rbx
    jmp p_fail
.Lp_input_float:
    lea rdi, [r15 + 8]
    mov rsi, QWORD PTR [r15]
    call p_parse_number
    test rax, rax
    jz .Lp_input_bad_float
    cmp rax, TAG_INT
    jne .Lp_input_ret                 # already a float
    cvtsi2sd xmm0, rdx                # a whole number becomes a float
    movq rdx, xmm0
    mov eax, TAG_FLOAT
    jmp .Lp_input_ret
.Lp_input_bad_float:
    lea rdi, [rip + t_msc_typed_head]
    mov rsi, r15
    lea rdx, [rip + t_msc_typed_mid]
    mov rcx, r13
    lea r8, [rip + t_msc_float_tail]
    call msc_cat5
    mov rdi, rax
    xor esi, esi                      # no hint
    jmp p_fail
.Lp_input_no_more:
    # "The program asked for input, but there is no more." + its hint
    lea rdi, [rip + t_msc_eof]
    lea rsi, [rip + t_msc_eof_hint]
    jmp p_fail
.Lp_input_ret:
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# bi_ask(prompt) and bi_ask_num(prompt): the built-ins ask() and ask_num(). They are
#   p_input with kind 2 (text) or 3 (a number, asking again until it is one). With no prompt,
#   the prompt is empty text. (The name in rcx is only used by kinds 0 and 1.)
    .section .text.bi_ask,"ax",@progbits
    .globl bi_ask, bi_ask_num
bi_ask:
    mov r8d, 2
    jmp .Lbi_ask_go
bi_ask_num:
    mov r8d, 3
.Lbi_ask_go:
    test esi, esi
    jz .Lbi_ask_empty
    mov rsi, QWORD PTR [rdi]          # the prompt's tag...
    mov rdx, QWORD PTR [rdi + 8]      # ...and payload
    jmp .Lbi_ask_call
.Lbi_ask_empty:
    mov esi, TAG_TEXT
    lea rdx, [rip + p_txt_empty]
.Lbi_ask_call:
    mov edi, r8d
    lea rcx, [rip + p_txt_empty]
    jmp p_input                       # a tail call: p_input returns the value to our caller

# ==================================================================================
#  Sleep and exit
# ==================================================================================

# p_sleep(rdi = tag, rsi = payload, rdx = ms per unit): `sleep <amount>`, or `sleep <amount> <unit>`
#   (the codegen passes 1000 for seconds, 60000 for minutes, 1 for ms and for a bare amount).
#   An int or a float is the amount (below zero counts as zero). Milliseconds = amount * unit,
#   cut to a whole number (a huge amount becomes the largest u64). Anything else:
#   "'sleep' needs a number, not <desc>." The amount is checked even when we do not sleep.
#   With POTATO_NO_SLEEP=1 nothing waits. Otherwise stdout is flushed and nanosleep runs
#   (again, with what is left, if a signal wakes it up).
    .section .text.p_sleep,"ax",@progbits
    .globl p_sleep
p_sleep:
    push rbx
    push r12
    push r13                          # three pushes: rsp is aligned again
    mov rbx, rdx                      # the unit
    cmp rdi, TAG_INT
    je .Lp_sleep_int
    cmp rdi, TAG_FLOAT
    jne .Lp_sleep_bad
    movq xmm0, rsi                    # the float amount
    xorpd xmm1, xmm1
    ucomisd xmm0, xmm1
    ja .Lp_sleep_have                 # above zero: keep it
    xorpd xmm0, xmm0                  # zero or less: no time at all
    jmp .Lp_sleep_have
.Lp_sleep_int:
    xorpd xmm0, xmm0
    test rsi, rsi
    js .Lp_sleep_have                 # a negative int: no time at all
    cvtsi2sd xmm0, rsi
.Lp_sleep_have:
    cvtsi2sd xmm1, rbx                # the unit, as a double
    mulsd xmm0, xmm1                  # xmm0 = milliseconds
    call msc_to_u64                   # rax = milliseconds as a whole number
    mov r12, rax
    cmp BYTE PTR [rip + p_no_sleep], 0
    jne .Lp_sleep_done                # POTATO_NO_SLEEP=1: the check was enough
    call p_out_flush                  # let the user see what came before the nap
    # nanosleep wants seconds and nanoseconds
    mov rax, r12
    xor edx, edx
    mov ecx, 1000
    div rcx                           # rax = whole seconds, rdx = the leftover milliseconds
    imul rdx, rdx, 1000000            # the leftover, in nanoseconds
    mov QWORD PTR [rip + msc_sleep_req], rax
    mov QWORD PTR [rip + msc_sleep_req + 8], rdx
.Lp_sleep_again:
    mov eax, SYS_NANOSLEEP
    lea rdi, [rip + msc_sleep_req]
    lea rsi, [rip + msc_sleep_rem]
    syscall
    cmp rax, -4                       # EINTR: a signal woke us early, so sleep for what is left
    jne .Lp_sleep_done
    mov rax, QWORD PTR [rip + msc_sleep_rem]
    mov QWORD PTR [rip + msc_sleep_req], rax
    mov rax, QWORD PTR [rip + msc_sleep_rem + 8]
    mov QWORD PTR [rip + msc_sleep_req + 8], rax
    jmp .Lp_sleep_again
.Lp_sleep_done:
    pop r13
    pop r12
    pop rbx
    ret
.Lp_sleep_bad:
    mov r12, rdi                      # the tag
    mov r13, rsi                      # the payload
    lea rdi, [rip + t_msc_sleep_head]
    mov rsi, r12
    mov rdx, r13
    lea rcx, [rip + t_msc_dot]
    xor r8d, r8d                      # no hint
    jmp p_fail_msg3

# p_exit(rdi = tag, rsi = payload): `exit` or `exit <code>`. An int is the exit code: its low
#   32 bits, like the interpreter's `as i32` (the kernel keeps the low 8 bits, as usual). Output
#   is flushed first (p_exit_now does that). Anything else: "'exit' wants a whole number, but got <desc>."
    .section .text.p_exit,"ax",@progbits
    .globl p_exit
p_exit:
    cmp rdi, TAG_INT
    jne .Lp_exit_bad
    mov edi, esi                      # the exit code: the low 32 bits of the payload
    jmp p_exit_now
.Lp_exit_bad:
    mov rdx, rdi                      # p_fail_wants("exit", "a whole number", tag, payload)
    mov rcx, rsi
    lea rdi, [rip + t_msc_exit]
    lea rsi, [rip + p_txt_k_int]
    jmp p_fail_wants

# ===================================== end of the misc part ==========================

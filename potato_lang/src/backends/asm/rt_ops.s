# =====================================================================================
#  PotatoLang x86-64 runtime, part 3 of 6: THE OPERATORS                          🥔
#
#  Plus, minus, times, divided by, remainder, power, and the minus sign in front. Is, is not,
#  less than, in, not in. Square brackets to read a list or a text, and to write into a list.
#  And "add to" and "remove from" for lists.
#
#  Every function here does what the matching op_* function in src/interp.rs does, error texts
#  and hints included. Whole numbers are checked: a result that does not fit in 64 bits is
#  "too big for a potato". Floats are always finite, so an infinite or NaN float result is
#  "too big" too (a NaN power has its own message).
#
#  Conventions: a value is a (tag, payload) pair. In the comments, "a" is the pair in
#  (rdi, rsi) and "b" is the pair in (rdx, rcx). Results come back in (rax, rdx). Helpers
#  named ops_* are private to this file.
# =====================================================================================

# ----------------------------------------------------------------------------------
#  Three small macros. A macro is a stamp: the assembler pastes its lines wherever we write
#  its name, so the same few instructions are not typed out again and again.
# ----------------------------------------------------------------------------------

# OPS_JNOTNUM tag, label: fall through when the tag is a number (int or float), jump to
# label when it is anything else. Changes no registers.
    .macro OPS_JNOTNUM tag, label
    cmp \tag, TAG_INT
    je .Lops_isnum\@
    cmp \tag, TAG_FLOAT
    jne \label
.Lops_isnum\@:
    .endm

# OPS_DOUBLE xmm, tag, payload: load a number into an xmm register as a double. An int is
# converted with cvtsi2sd (rounded the same way as Rust's `as f64`); a float is copied as-is.
    .macro OPS_DOUBLE xmm, tag, payload
    movq \xmm, \payload
    cmp \tag, TAG_INT
    jne .Lops_dbl\@
    cvtsi2sd \xmm, \payload
.Lops_dbl\@:
    .endm

# OPS_FINITE bits, scratch: a float result must be finite. When it is not, the answer is
# "too big for a potato". Infinity and NaN both have an exponent of all ones (0x7FF), so
# only the exponent bits need a look.
    .macro OPS_FINITE bits, scratch
    mov \scratch, \bits
    shr \scratch, 52              # drop the 52 mantissa bits: the sign and exponent are left
    and \scratch, 0x7FF           # drop the sign bit: the exponent alone
    cmp \scratch, 0x7FF
    je p_too_big
    .endm

# ----------------------------------------------------------------------------------
#  The words the operators say. Copied from interp.rs, byte for byte.
# ----------------------------------------------------------------------------------
    TEXTLIT t_ops_dot, "."
    TEXTLIT t_ops_add_head, "I can't add "
    TEXTLIT t_ops_and, " and "
    TEXTLIT t_ops_take_head, "I can't take "
    TEXTLIT t_ops_away, " away from "
    TEXTLIT t_ops_take_hint, "Text can be joined with +, but not subtracted. Try replace(text, \"old\", \"\")."
    TEXTLIT t_ops_sub_head, "I can't subtract "
    TEXTLIT t_ops_from, " from "
    TEXTLIT t_ops_neg_repeat, "I can't repeat text a negative number of times."
    TEXTLIT t_ops_big_repeat, "That much repeated text would fill the whole potato field."
    TEXTLIT t_ops_mul_head, "I can't multiply "
    TEXTLIT t_ops_by, " by "
    TEXTLIT t_ops_div_zero, "You divided by zero."
    TEXTLIT t_ops_div_zero_hint, "No potato can be split into zero pieces."
    TEXTLIT t_ops_div_head, "I can't divide "
    TEXTLIT t_ops_mod_zero, "You asked for the remainder after dividing by zero."
    TEXTLIT t_ops_mod_head, "I can't do "
    TEXTLIT t_ops_pct, " % "
    TEXTLIT t_ops_pow_nan, "That power doesn't have a real answer."
    TEXTLIT t_ops_pow_head, "I can't raise "
    TEXTLIT t_ops_pow_of, " to the power of "
    TEXTLIT t_ops_neg_head, "I can't put a minus sign in front of "
    TEXTLIT t_ops_cmp_head, "I can't compare "
    TEXTLIT t_ops_with, " with "
    TEXTLIT t_ops_using, " using '"
    TEXTLIT t_ops_quote_dot, "'."
    TEXTLIT t_ops_lt, "<"
    TEXTLIT t_ops_gt, ">"
    TEXTLIT t_ops_le, "<="
    TEXTLIT t_ops_ge, ">="
    TEXTLIT t_ops_in_text_head, "I can only look for text inside text, not "
    TEXTLIT t_ops_in_head, "I can't look inside "
    TEXTLIT t_ops_in_tail, ". 'in' works with lists and text."
    TEXTLIT t_ops_pos_head, "Positions have to be whole numbers, not "
    TEXTLIT t_ops_this, "This "
    TEXTLIT t_ops_only_has, " only has "
    TEXTLIT t_ops_item, " item"
    TEXTLIT t_ops_empty_tail, " is empty, so there is nothing at position "
    TEXTLIT t_ops_nothing_at, ", so there is nothing at position "
    TEXTLIT t_ops_last_head, "Positions start at 0, so the last one is "
    TEXTLIT t_ops_last_tail, ". You can also use -1 for the last one."
    TEXTLIT t_ops_list, "list"
    TEXTLIT t_ops_text, "text"
    TEXTLIT t_ops_index_head, "I can only use [ ] on lists and text, not on "
    TEXTLIT t_ops_set_text, "Text can't be changed one letter at a time."
    TEXTLIT t_ops_set_text_hint, "Build new text instead, for example with slice() and +."
    TEXTLIT t_ops_set_head, "I can only use [ ] on lists, not on "
    TEXTLIT t_ops_remove_head, "I can't remove "
    TEXTLIT t_ops_remove_tail, " because it isn't in the list."
    TEXTLIT t_ops_remove_bad, "I can only remove things from lists, not from "

# ==================================================================================
#  Private helpers
# ==================================================================================

# ops_fail_pair(rdi = head text, rsi = middle text, (rdx, rcx) = first value,
#               (r8, r9) = second value, r10 = hint text or 0)
# Fails with:  <head><first value><middle><second value>.  (and the hint, when there is one)
# Never returns.
    .section .text.ops_fail_pair,"ax",@progbits
ops_fail_pair:
    and rsp, -16
    sub rsp, 64                   # room to keep the arguments while the text is built
    mov QWORD PTR [rsp], rdi
    mov QWORD PTR [rsp + 8], rsi
    mov QWORD PTR [rsp + 16], rdx
    mov QWORD PTR [rsp + 24], rcx
    mov QWORD PTR [rsp + 32], r8
    mov QWORD PTR [rsp + 40], r9
    mov QWORD PTR [rsp + 48], r10
    call sb_new
    mov rbx, rax                  # the builder (we never return, so rbx is ours)
    mov rdi, rbx
    mov rsi, QWORD PTR [rsp]
    call sb_text
    mov rdi, rbx
    mov rsi, QWORD PTR [rsp + 16]
    mov rdx, QWORD PTR [rsp + 24]
    call sb_desc
    mov rdi, rbx
    mov rsi, QWORD PTR [rsp + 8]
    call sb_text
    mov rdi, rbx
    mov rsi, QWORD PTR [rsp + 32]
    mov rdx, QWORD PTR [rsp + 40]
    call sb_desc
    mov rdi, rbx
    lea rsi, [rip + t_ops_dot]
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov rdi, rax
    mov rsi, QWORD PTR [rsp + 48]
    call p_fail

# ops_resolve_index(rdi = the length, rsi = "list" or "text", (rdx, rcx) = the index)
# -> rax = the position to use, from 0 to length - 1. A negative index counts from the end
# (-1 is the last item). Fails when the index is not a whole number, or is out of range.
    .section .text.ops_resolve_index,"ax",@progbits
ops_resolve_index:
    push rbx
    push r12
    push r13
    push r14
    push r15                      # five pushes: rsp is 16-byte aligned again for the calls
    mov r14, rdi                  # the length
    mov r12, rsi                  # "list" or "text", for the messages
    mov r13, rcx                  # the index as the program wrote it, for the messages
    cmp rdx, TAG_INT
    jne .Lops_resolve_not_int
    mov rax, r13
    test r13, r13
    jns .Lops_resolve_check
    add rax, r14                  # a negative index counts back from the length
.Lops_resolve_check:
    cmp rax, r14                  # unsigned: a position below 0 looks huge, so this one test
    jae .Lops_resolve_range       # catches "too far back" and "too far on" alike
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
.Lops_resolve_not_int:
    mov rsi, rdx                  # the index's tag
    mov rdx, r13                  # the index's payload
    lea rdi, [rip + t_ops_pos_head]
    lea rcx, [rip + t_ops_dot]
    xor r8d, r8d
    jmp p_fail_msg3
.Lops_resolve_range:
    test r14, r14
    jnz .Lops_resolve_some
    # "This list is empty, so there is nothing at position 3."   (no hint)
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    lea rsi, [rip + t_ops_this]
    call sb_text
    mov rdi, rbx
    mov rsi, r12
    call sb_text
    mov rdi, rbx
    lea rsi, [rip + t_ops_empty_tail]
    call sb_text
    mov rdi, rbx
    mov rsi, r13
    call sb_int
    mov rdi, rbx
    lea rsi, [rip + t_ops_dot]
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov rdi, rax
    xor esi, esi
    call p_fail
.Lops_resolve_some:
    # "This list only has 3 items, so there is nothing at position 7."
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    lea rsi, [rip + t_ops_this]
    call sb_text
    mov rdi, rbx
    mov rsi, r12
    call sb_text
    mov rdi, rbx
    lea rsi, [rip + t_ops_only_has]
    call sb_text
    mov rdi, rbx
    mov rsi, r14
    call sb_int
    mov rdi, rbx
    lea rsi, [rip + t_ops_item]
    call sb_text
    cmp r14, 1
    je .Lops_resolve_one_item
    mov rdi, rbx
    mov esi, 's'
    call sb_byte                  # "items" for anything but exactly one
.Lops_resolve_one_item:
    mov rdi, rbx
    lea rsi, [rip + t_ops_nothing_at]
    call sb_text
    mov rdi, rbx
    mov rsi, r13
    call sb_int
    mov rdi, rbx
    lea rsi, [rip + t_ops_dot]
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov r15, rax                  # the message text
    # the hint: "Positions start at 0, so the last one is 2. You can also use -1 ..."
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    lea rsi, [rip + t_ops_last_head]
    call sb_text
    mov rdi, rbx
    lea rsi, [r14 - 1]
    call sb_int
    mov rdi, rbx
    lea rsi, [rip + t_ops_last_tail]
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov rdi, r15
    mov rsi, rax
    call p_fail

# ops_join_text((rdi, rsi) = a, (rdx, rcx) = b): one of them is text. The result is a NEW text
# made of the two values as they would be printed (Display), one after the other.
    .section .text.ops_join_text,"ax",@progbits
ops_join_text:
    push rbx
    push r12
    push r13
    push r14
    push r15                      # five pushes: aligned
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    mov r15, rcx
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    mov rsi, r12
    mov rdx, r13
    call sb_value                 # the first value, as printed
    mov rdi, rbx
    mov rsi, r14
    mov rdx, r15
    call sb_value                 # then the second one
    mov rdi, rbx
    call sb_finish
    mov rdx, rax                  # the new text is the payload
    mov eax, TAG_TEXT
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# ops_concat_lists((rdi, rsi) = list a, (rdx, rcx) = list b): a NEW list with a's items
# first, then b's items. The two lists themselves are not changed.
    .section .text.ops_concat_lists,"ax",@progbits
ops_concat_lists:
    push rbx
    push r12
    push r13                      # three pushes: aligned
    mov r12, rsi                  # list a
    mov r13, rcx                  # list b
    mov rdi, QWORD PTR [r12 + LIST_LEN]
    add rdi, QWORD PTR [r13 + LIST_LEN]
    call p_list_new               # room for all the items in one go
    mov rbx, rax                  # the new list
    mov rdi, QWORD PTR [rbx + LIST_ITEMS]
    mov rsi, QWORD PTR [r12 + LIST_ITEMS]
    mov rcx, QWORD PTR [r12 + LIST_LEN]
    shl rcx, 4                    # 16 bytes per item
    rep movsb                     # copy a's items
    mov rsi, QWORD PTR [r13 + LIST_ITEMS]
    mov rcx, QWORD PTR [r13 + LIST_LEN]
    shl rcx, 4
    rep movsb                     # then b's items (rdi carried on from the first copy)
    mov rax, QWORD PTR [r12 + LIST_LEN]
    add rax, QWORD PTR [r13 + LIST_LEN]
    mov QWORD PTR [rbx + LIST_LEN], rax
    mov rdx, rbx
    mov eax, TAG_LIST
    pop r13
    pop r12
    pop rbx
    ret

# ops_repeat_text(rdi = the text object, rsi = n as a signed number) -> (rax, rdx) = a NEW
# text with n copies of it. Fails on a negative n, or when the result would be over 100 MB.
    .section .text.ops_repeat_text,"ax",@progbits
ops_repeat_text:
    push rbx
    push r12
    push r13
    push r14
    push r15                      # five pushes: aligned
    test rsi, rsi
    js .Lops_repeat_negative
    mov rbx, rdi                  # the text
    mov r12, rsi                  # n
    mov r13, QWORD PTR [rbx + TEXT_LEN]     # the length of one copy
    mov rax, r12
    mul r13                       # rdx:rax = n * length, as an unsigned 128-bit number
    test rdx, rdx
    jnz .Lops_repeat_too_much     # more than 64 bits: certainly too much
    cmp rax, 100000000
    ja .Lops_repeat_too_much
    mov r14, rax                  # the total length in bytes
    mov rdi, r14
    call p_text_new
    mov r15, rax                  # the new text
    test r14, r14
    jz .Lops_repeat_done          # nothing to copy (n = 0, or an empty text)
    # The first copy: the text itself, into the start of the new one.
    lea rdi, [r15 + TEXT_BYTES]
    lea rsi, [rbx + TEXT_BYTES]
    mov rcx, r13
    rep movsb
    # Then keep doubling: copy what is already there, to the end of it. This is quick even for
    # a huge n, because a copy is always as long as everything made so far (or what is left).
    mov r8, r13                   # filled so far: always a multiple of the text length
.Lops_repeat_fill:
    cmp r8, r14
    jae .Lops_repeat_done
    mov r9, r14
    sub r9, r8                    # what is still missing
    cmp r9, r8
    jbe .Lops_repeat_chunk        # less missing than filled: copy just that much
    mov r9, r8                    # otherwise copy as much as is filled
.Lops_repeat_chunk:
    lea rdi, [r15 + TEXT_BYTES]
    add rdi, r8                   # write after what is filled
    lea rsi, [r15 + TEXT_BYTES]   # read from the start
    mov rcx, r9
    rep movsb
    add r8, r9
    jmp .Lops_repeat_fill
.Lops_repeat_done:
    mov rdx, r15
    mov eax, TAG_TEXT
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
.Lops_repeat_negative:
    lea rdi, [rip + t_ops_neg_repeat]
    xor esi, esi
    jmp p_fail
.Lops_repeat_too_much:
    lea rdi, [rip + t_ops_big_repeat]
    xor esi, esi
    jmp p_fail

# ops_pow_int(rdi = base, esi = exponent as an unsigned 32-bit number) -> rax = base ^ exponent.
# Fails "too big" on overflow. This is Rust's checked_pow, step for step: square and multiply,
# so a number is too big exactly when the interpreter says so. (A leaf: it calls nothing.)
    .section .text.ops_pow_int,"ax",@progbits
ops_pow_int:
    mov r9d, 1                    # acc = 1
    test esi, esi
    jz .Lops_pow_int_done         # anything to the power 0 is 1
    mov r8, rdi                   # base
    mov ecx, esi                  # exp
.Lops_pow_int_loop:
    test ecx, 1                   # is the lowest bit of exp set?
    jz .Lops_pow_int_square
    imul r9, r8                   # acc *= base
    jo p_too_big
    cmp ecx, 1
    je .Lops_pow_int_done         # that was the highest bit: we are done
.Lops_pow_int_square:
    shr ecx, 1                    # exp /= 2
    imul r8, r8                   # base *= base
    jo p_too_big
    jmp .Lops_pow_int_loop
.Lops_pow_int_done:
    mov rax, r9
    ret

# ops_text_eq(rdi = text object, rsi = text object) -> eax = 1 when the bytes are the same.
# (rt_core's p_text_eq says "different" for two different EMPTY texts, because an add to a
# pointer clobbers the zero flag that repe cmpsb then leaves alone. This version does not.)
    .section .text.ops_text_eq,"ax",@progbits
ops_text_eq:
    mov eax, 1
    cmp rdi, rsi
    je .Lops_text_eq_done         # the very same text object
    xor eax, eax
    mov rcx, QWORD PTR [rdi + TEXT_LEN]
    cmp rcx, QWORD PTR [rsi + TEXT_LEN]
    jne .Lops_text_eq_done        # different lengths: different texts
    lea rdi, [rdi + TEXT_BYTES]
    lea rsi, [rsi + TEXT_BYTES]
    test rcx, rcx
    jz .Lops_text_eq_same         # two empty texts: nothing to compare, so they are equal
    repe cmpsb                    # compare the bytes one by one, until one differs
    jne .Lops_text_eq_done
.Lops_text_eq_same:
    mov eax, 1
.Lops_text_eq_done:
    ret

# ops_values_equal((rdi, rsi) = a, (rdx, rcx) = b) -> eax = 1 when they are equal. The rule is
# value.rs values_equal: 2 == 2.0, and lists are equal when their items are. This is
# p_values_equal from rt_core with one fix: texts and lists are compared here (through
# ops_text_eq and this function again), so the fix reaches inside lists as well.
    .section .text.ops_values_equal,"ax",@progbits
ops_values_equal:
    cmp rdi, TAG_TEXT
    jne .Lops_veq_not_text
    cmp rdx, TAG_TEXT
    jne p_values_equal           # a text never equals something that is not a text
    mov rdi, rsi
    mov rsi, rcx
    jmp ops_text_eq
.Lops_veq_not_text:
    cmp rdi, TAG_LIST
    jne p_values_equal           # numbers, truths and nothing: rt_core has those right
    cmp rdx, TAG_LIST
    jne p_values_equal
    cmp rsi, rcx
    je .Lops_veq_yes             # the very same list
    push rbx
    push r12
    push r13
    push r14
    push r15                     # five pushes: aligned for the recursive calls
    mov r12, rsi                 # list a
    mov r13, rcx                 # list b
    mov rax, QWORD PTR [r12 + LIST_LEN]
    cmp rax, QWORD PTR [r13 + LIST_LEN]
    jne .Lops_veq_differ         # different lengths
    xor ebx, ebx                 # i = 0
.Lops_veq_item:
    cmp rbx, QWORD PTR [r12 + LIST_LEN]
    jae .Lops_veq_same           # every item matched
    mov r14, rbx
    shl r14, 4                   # the byte offset of item i
    mov r15, r14
    add r14, QWORD PTR [r12 + LIST_ITEMS]        # &a[i]
    add r15, QWORD PTR [r13 + LIST_ITEMS]        # &b[i]
    mov rdi, QWORD PTR [r14]
    mov rsi, QWORD PTR [r14 + 8]
    mov rdx, QWORD PTR [r15]
    mov rcx, QWORD PTR [r15 + 8]
    call ops_values_equal
    test eax, eax
    jz .Lops_veq_differ
    inc rbx
    jmp .Lops_veq_item
.Lops_veq_same:
    mov eax, 1
    jmp .Lops_veq_pop
.Lops_veq_differ:
    xor eax, eax
.Lops_veq_pop:
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
.Lops_veq_yes:
    mov eax, 1
    ret

# ==================================================================================
#  Plus, minus, times, divided by, remainder
# ==================================================================================

# p_add(a, b) -> value. Ints add (checked). Text on either side joins: a NEW text of the two
# values as they print. Lists on both sides join: a NEW list. Two numbers add as floats.
# Anything else: "I can't add <a> and <b>."
    .section .text.p_add,"ax",@progbits
    .globl p_add
p_add:
    cmp rdi, TAG_INT
    jne .Lp_add_not_int
    cmp rdx, TAG_INT
    jne .Lp_add_not_int
    mov rdx, rsi
    add rdx, rcx
    jo p_too_big
    mov eax, TAG_INT
    ret
.Lp_add_not_int:
    cmp rdi, TAG_TEXT
    je ops_join_text
    cmp rdx, TAG_TEXT
    je ops_join_text
    cmp rdi, TAG_LIST
    jne .Lp_add_num
    cmp rdx, TAG_LIST
    je ops_concat_lists
.Lp_add_num:
    OPS_JNOTNUM rdi, .Lp_add_bad
    OPS_JNOTNUM rdx, .Lp_add_bad
    OPS_DOUBLE xmm0, rdi, rsi
    OPS_DOUBLE xmm1, rdx, rcx
    addsd xmm0, xmm1
    movq rdx, xmm0
    OPS_FINITE rdx, rcx
    mov eax, TAG_FLOAT
    ret
.Lp_add_bad:
    mov r8, rdx                   # b goes to the second slot...
    mov r9, rcx
    mov rdx, rdi                  # ...and a to the first
    mov rcx, rsi
    lea rdi, [rip + t_ops_add_head]
    lea rsi, [rip + t_ops_and]
    xor r10d, r10d
    jmp ops_fail_pair

# p_sub(a, b) -> value. Ints subtract (checked). Two numbers subtract as floats.
# Text on the left: "I can't take <b> away from <a>." with a hint about replace().
# Anything else: "I can't subtract <b> from <a>."
    .section .text.p_sub,"ax",@progbits
    .globl p_sub
p_sub:
    cmp rdi, TAG_INT
    jne .Lp_sub_num
    cmp rdx, TAG_INT
    jne .Lp_sub_num
    mov rdx, rsi
    sub rdx, rcx
    jo p_too_big
    mov eax, TAG_INT
    ret
.Lp_sub_num:
    OPS_JNOTNUM rdi, .Lp_sub_not_numbers
    OPS_JNOTNUM rdx, .Lp_sub_not_numbers
    OPS_DOUBLE xmm0, rdi, rsi
    OPS_DOUBLE xmm1, rdx, rcx
    subsd xmm0, xmm1
    movq rdx, xmm0
    OPS_FINITE rdx, rcx
    mov eax, TAG_FLOAT
    ret
.Lp_sub_not_numbers:
    mov r8, rdi                   # the message wants b first and a second, so a goes to
    mov r9, rsi                   # the second slot (b is already in (rdx, rcx))
    cmp rdi, TAG_TEXT
    je .Lp_sub_take
    lea rdi, [rip + t_ops_sub_head]
    lea rsi, [rip + t_ops_from]
    xor r10d, r10d
    jmp ops_fail_pair
.Lp_sub_take:
    lea rdi, [rip + t_ops_take_head]
    lea rsi, [rip + t_ops_away]
    lea r10, [rip + t_ops_take_hint]
    jmp ops_fail_pair

# p_mul(a, b) -> value. Ints multiply (checked). Text times a whole number, or a whole number
# times text, repeats the text (see ops_repeat_text). Two numbers multiply as floats.
# Anything else: "I can't multiply <a> by <b>."
    .section .text.p_mul,"ax",@progbits
    .globl p_mul
p_mul:
    cmp rdi, TAG_INT
    jne .Lp_mul_not_int
    cmp rdx, TAG_INT
    jne .Lp_mul_not_int
    imul rsi, rcx
    jo p_too_big
    mov rdx, rsi
    mov eax, TAG_INT
    ret
.Lp_mul_not_int:
    cmp rdi, TAG_TEXT
    jne .Lp_mul_int_text
    cmp rdx, TAG_INT
    jne .Lp_mul_num
    mov rdi, rsi                  # text * count: the text object, then the count
    mov rsi, rcx
    jmp ops_repeat_text
.Lp_mul_int_text:
    cmp rdi, TAG_INT
    jne .Lp_mul_num
    cmp rdx, TAG_TEXT
    jne .Lp_mul_num
    mov rdi, rcx                  # count * text: the count is already in rsi
    jmp ops_repeat_text
.Lp_mul_num:
    OPS_JNOTNUM rdi, .Lp_mul_bad
    OPS_JNOTNUM rdx, .Lp_mul_bad
    OPS_DOUBLE xmm0, rdi, rsi
    OPS_DOUBLE xmm1, rdx, rcx
    mulsd xmm0, xmm1
    movq rdx, xmm0
    OPS_FINITE rdx, rcx
    mov eax, TAG_FLOAT
    ret
.Lp_mul_bad:
    mov r8, rdx
    mov r9, rcx
    mov rdx, rdi
    mov rcx, rsi
    lea rdi, [rip + t_ops_mul_head]
    lea rsi, [rip + t_ops_by]
    xor r10d, r10d
    jmp ops_fail_pair

# p_div(a, b) -> value. Ints divide and round toward zero (7 / -2 is -3). Dividing by zero is
# an error, and so is i64::MIN / -1 (too big). Two numbers divide as floats; a divisor of 0.0
# (or -0.0) is the same "divided by zero" error. Anything else: "I can't divide <a> by <b>."
    .section .text.p_div,"ax",@progbits
    .globl p_div
p_div:
    cmp rdi, TAG_INT
    jne .Lp_div_num
    cmp rdx, TAG_INT
    jne .Lp_div_num
    test rcx, rcx
    jz .Lp_div_by_zero
    cmp rcx, -1
    je .Lp_div_by_minus_one       # idiv would fault on i64::MIN / -1, so negate instead
    mov rax, rsi
    cqo                           # sign-extend rax into rdx:rax for idiv
    idiv rcx                      # rax = the quotient, rounded toward zero
    mov rdx, rax
    mov eax, TAG_INT
    ret
.Lp_div_by_minus_one:
    mov rdx, rsi
    neg rdx                       # x / -1 is -x; only i64::MIN overflows (neg sets OF)
    jo p_too_big
    mov eax, TAG_INT
    ret
.Lp_div_num:
    OPS_JNOTNUM rdi, .Lp_div_bad
    OPS_JNOTNUM rdx, .Lp_div_bad
    OPS_DOUBLE xmm0, rdi, rsi
    OPS_DOUBLE xmm1, rdx, rcx
    xorpd xmm2, xmm2
    ucomisd xmm1, xmm2            # is the divisor 0.0 (or -0.0)?
    jp .Lp_div_float              # (unordered cannot happen: floats are finite)
    je .Lp_div_by_zero
.Lp_div_float:
    divsd xmm0, xmm1
    movq rdx, xmm0
    OPS_FINITE rdx, rcx
    mov eax, TAG_FLOAT
    ret
.Lp_div_by_zero:
    lea rdi, [rip + t_ops_div_zero]
    lea rsi, [rip + t_ops_div_zero_hint]
    jmp p_fail
.Lp_div_bad:
    mov r8, rdx
    mov r9, rcx
    mov rdx, rdi
    mov rcx, rsi
    lea rdi, [rip + t_ops_div_head]
    lea rsi, [rip + t_ops_by]
    xor r10d, r10d
    jmp ops_fail_pair

# p_mod(a, b) -> value. Ints: the remainder, with the sign of a (-7 % 2 is -1, 7 % -2 is 1).
# A remainder by zero is an error. x % -1 is 0 (idiv would fault on i64::MIN % -1). Two
# numbers: the float remainder (fmod, from rt_float). Anything else: "I can't do <a> % <b>."
    .section .text.p_mod,"ax",@progbits
    .globl p_mod
p_mod:
    cmp rdi, TAG_INT
    jne .Lp_mod_num
    cmp rdx, TAG_INT
    jne .Lp_mod_num
    test rcx, rcx
    jz .Lp_mod_by_zero
    cmp rcx, -1
    je .Lp_mod_by_minus_one
    mov rax, rsi
    cqo
    idiv rcx                      # rdx = the remainder, with the sign of the dividend
    mov eax, TAG_INT
    ret
.Lp_mod_by_minus_one:
    xor edx, edx                  # anything % -1 is 0
    mov eax, TAG_INT
    ret
.Lp_mod_num:
    OPS_JNOTNUM rdi, .Lp_mod_bad
    OPS_JNOTNUM rdx, .Lp_mod_bad
    OPS_DOUBLE xmm0, rdi, rsi
    OPS_DOUBLE xmm1, rdx, rcx
    xorpd xmm2, xmm2
    ucomisd xmm1, xmm2            # a divisor of 0.0 (or -0.0) is the same error as for ints
    jp .Lp_mod_float
    je .Lp_mod_by_zero
.Lp_mod_float:
    movq rdi, xmm0                # p_fmodf takes the two doubles as bit patterns
    movq rsi, xmm1
    sub rsp, 8                    # keep rsp 16-byte aligned for the call
    call p_fmodf
    add rsp, 8
    mov rdx, rax
    OPS_FINITE rdx, rcx
    mov eax, TAG_FLOAT
    ret
.Lp_mod_by_zero:
    lea rdi, [rip + t_ops_mod_zero]
    xor esi, esi
    jmp p_fail
.Lp_mod_bad:
    mov r8, rdx
    mov r9, rcx
    mov rdx, rdi
    mov rcx, rsi
    lea rdi, [rip + t_ops_mod_head]
    lea rsi, [rip + t_ops_pct]
    xor r10d, r10d
    jmp ops_fail_pair

# p_pow(a, b) -> value. Ints with a power of 0 or more: checked, exactly like Rust's
# checked_pow. A power above u32::MAX only works for 0, 1 and -1. A negative power, or any
# float, is a float power from rt_float instead: 2 ^ -1 is 0.5. A NaN answer is "That power
# doesn't have a real answer." If either side is not a number: "I can't raise <a> to the
# power of <b>."
    .section .text.p_pow,"ax",@progbits
    .globl p_pow
p_pow:
    cmp rdi, TAG_INT
    jne .Lp_pow_num
    cmp rdx, TAG_INT
    jne .Lp_pow_num
    test rcx, rcx
    js .Lp_pow_num                # a negative power gives a float answer
    mov eax, 0xFFFFFFFF
    cmp rcx, rax
    ja .Lp_pow_huge               # the power does not fit in 32 bits
    sub rsp, 8
    mov rdi, rsi                  # the base
    mov esi, ecx                  # the power, which fits in 32 bits
    call ops_pow_int
    add rsp, 8
    mov rdx, rax
    mov eax, TAG_INT
    ret
.Lp_pow_huge:
    # The power is above 4294967295. Only 0, 1 and -1 can be raised to it.
    cmp rsi, 1                    # unsigned: this is true for the bases 0 and 1 only
    ja .Lp_pow_huge_other
    mov rdx, rsi                  # 0 ^ n is 0 and 1 ^ n is 1
    mov eax, TAG_INT
    ret
.Lp_pow_huge_other:
    cmp rsi, -1
    jne p_too_big
    mov rdx, 1                    # (-1) ^ n is 1 for an even n...
    test ecx, 1
    jz .Lp_pow_huge_done
    mov rdx, -1                   # ...and -1 for an odd one
.Lp_pow_huge_done:
    mov eax, TAG_INT
    ret
.Lp_pow_num:
    OPS_JNOTNUM rdi, .Lp_pow_bad
    OPS_JNOTNUM rdx, .Lp_pow_bad
    OPS_DOUBLE xmm0, rdi, rsi
    OPS_DOUBLE xmm1, rdx, rcx
    movq rdi, xmm0
    movq rsi, xmm1
    sub rsp, 8
    call p_powf
    add rsp, 8
    # Infinity and NaN both have an all-ones exponent. NaN has some mantissa bits set too.
    mov rcx, rax
    shr rcx, 52
    and ecx, 0x7FF
    cmp ecx, 0x7FF
    jne .Lp_pow_finite
    mov rcx, rax
    shl rcx, 12                   # keep only the mantissa bits (they move to the top)
    jnz .Lp_pow_nan
    jmp p_too_big                 # plus or minus infinity
.Lp_pow_finite:
    mov rdx, rax
    mov eax, TAG_FLOAT
    ret
.Lp_pow_nan:
    lea rdi, [rip + t_ops_pow_nan]
    xor esi, esi
    jmp p_fail
.Lp_pow_bad:
    mov r8, rdx
    mov r9, rcx
    mov rdx, rdi
    mov rcx, rsi
    lea rdi, [rip + t_ops_pow_head]
    lea rsi, [rip + t_ops_pow_of]
    xor r10d, r10d
    jmp ops_fail_pair

# p_neg(a) -> value. The minus sign: an int is negated (i64::MIN is too big), a float has its
# sign bit flipped. Anything else: "I can't put a minus sign in front of <a>."
    .section .text.p_neg,"ax",@progbits
    .globl p_neg
p_neg:
    cmp rdi, TAG_INT
    jne .Lp_neg_not_int
    mov rdx, rsi
    neg rdx                       # neg sets the overflow flag for i64::MIN
    jo p_too_big
    mov eax, TAG_INT
    ret
.Lp_neg_not_int:
    cmp rdi, TAG_FLOAT
    jne .Lp_neg_bad
    movabs rax, 0x8000000000000000    # just the sign bit
    mov rdx, rsi
    xor rdx, rax                  # flip it
    mov eax, TAG_FLOAT
    ret
.Lp_neg_bad:
    mov rdx, rsi
    mov rsi, rdi
    lea rdi, [rip + t_ops_neg_head]
    lea rcx, [rip + t_ops_dot]
    xor r8d, r8d
    jmp p_fail_msg3

# ==================================================================================
#  Is it equal? Is it less than? Is it in?
# ==================================================================================

# p_eq(a, b) -> truth. Uses ops_values_equal (values_equal from value.rs). 2 == 2.0 is true.
    .section .text.p_eq,"ax",@progbits
    .globl p_eq
p_eq:
    sub rsp, 8
    call ops_values_equal
    add rsp, 8
    mov edx, eax
    mov eax, TAG_TRUTH
    ret

# p_ne(a, b) -> truth. The opposite of p_eq.
    .section .text.p_ne,"ax",@progbits
    .globl p_ne
p_ne:
    sub rsp, 8
    call ops_values_equal
    add rsp, 8
    xor eax, 1
    mov edx, eax
    mov eax, TAG_TRUTH
    ret

# p_order(a, b, r8 = the operator's text, like "<") -> eax = -1, 0 or 1.
# Two ints compare as ints. Two numbers compare as floats (an unordered pair counts as equal).
# Two texts compare alphabetically (p_text_cmp). Anything else is an error:
# "I can't compare <a> with <b> using '<op>'."
    .section .text.p_order,"ax",@progbits
    .globl p_order
p_order:
    cmp rdi, TAG_INT
    jne .Lp_order_not_ints
    cmp rdx, TAG_INT
    jne .Lp_order_not_ints
    xor eax, eax
    xor edx, edx
    cmp rsi, rcx
    setg al                       # 1 when a > b
    setl dl                       # 1 when a < b
    sub eax, edx                  # so the answer is 1, 0 or -1
    ret
.Lp_order_not_ints:
    OPS_JNOTNUM rdi, .Lp_order_not_numbers
    OPS_JNOTNUM rdx, .Lp_order_not_numbers
    OPS_DOUBLE xmm0, rdi, rsi
    OPS_DOUBLE xmm1, rdx, rcx
    xor eax, eax
    xor edx, edx
    ucomisd xmm0, xmm1
    seta al                       # above: a > b (false when unordered, as it cannot happen)
    ucomisd xmm1, xmm0
    seta dl                       # b above a: a < b
    sub eax, edx
    ret
.Lp_order_not_numbers:
    cmp rdi, TAG_TEXT
    jne .Lp_order_bad
    cmp rdx, TAG_TEXT
    jne .Lp_order_bad
    mov rdi, rsi                  # p_text_cmp takes the two text objects and returns -1/0/1
    mov rsi, rcx
    jmp p_text_cmp
.Lp_order_bad:
    # "I can't compare <a> with <b> using '<op>'."   We never return from here, so the
    # callee-saved registers may be used freely.
    and rsp, -16
    mov r12, rdi                  # a: tag
    mov r13, rsi                  # a: payload
    mov r14, rdx                  # b: tag
    mov r15, rcx                  # b: payload
    mov rbp, r8                   # the operator's text
    call sb_new
    mov rbx, rax
    mov rdi, rbx
    lea rsi, [rip + t_ops_cmp_head]
    call sb_text
    mov rdi, rbx
    mov rsi, r12
    mov rdx, r13
    call sb_desc
    mov rdi, rbx
    lea rsi, [rip + t_ops_with]
    call sb_text
    mov rdi, rbx
    mov rsi, r14
    mov rdx, r15
    call sb_desc
    mov rdi, rbx
    lea rsi, [rip + t_ops_using]
    call sb_text
    mov rdi, rbx
    mov rsi, rbp
    call sb_text
    mov rdi, rbx
    lea rsi, [rip + t_ops_quote_dot]
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov rdi, rax
    xor esi, esi
    call p_fail

# p_lt(a, b) -> truth: a < b. Uses p_order.
    .section .text.p_lt,"ax",@progbits
    .globl p_lt
p_lt:
    sub rsp, 8
    lea r8, [rip + t_ops_lt]
    call p_order
    add rsp, 8
    cmp eax, 0
    setl dl
    movzx edx, dl
    mov eax, TAG_TRUTH
    ret

# p_gt(a, b) -> truth: a > b. Uses p_order.
    .section .text.p_gt,"ax",@progbits
    .globl p_gt
p_gt:
    sub rsp, 8
    lea r8, [rip + t_ops_gt]
    call p_order
    add rsp, 8
    cmp eax, 0
    setg dl
    movzx edx, dl
    mov eax, TAG_TRUTH
    ret

# p_le(a, b) -> truth: a <= b. Uses p_order.
    .section .text.p_le,"ax",@progbits
    .globl p_le
p_le:
    sub rsp, 8
    lea r8, [rip + t_ops_le]
    call p_order
    add rsp, 8
    cmp eax, 0
    setle dl
    movzx edx, dl
    mov eax, TAG_TRUTH
    ret

# p_ge(a, b) -> truth: a >= b. Uses p_order.
    .section .text.p_ge,"ax",@progbits
    .globl p_ge
p_ge:
    sub rsp, 8
    lea r8, [rip + t_ops_ge]
    call p_order
    add rsp, 8
    cmp eax, 0
    setge dl
    movzx edx, dl
    mov eax, TAG_TRUTH
    ret

# p_in(a, b) -> truth. If b is a list: is any item equal to a? If b is text: a must be text,
# and a must appear inside b (an empty a always does). Anything else is an error.
    .section .text.p_in,"ax",@progbits
    .globl p_in
p_in:
    push rbx
    push r12
    push r13
    push r14
    push r15                      # five pushes: aligned for the calls
    mov r12, rdi                  # a: tag
    mov r13, rsi                  # a: payload
    mov r14, rdx                  # b: tag
    mov r15, rcx                  # b: payload
    cmp r14, TAG_LIST
    jne .Lp_in_not_list
    xor ebx, ebx                  # i = 0
.Lp_in_scan:
    cmp rbx, QWORD PTR [r15 + LIST_LEN]
    jae .Lp_in_no
    mov rax, rbx
    shl rax, 4
    add rax, QWORD PTR [r15 + LIST_ITEMS]         # &items[i]
    mov rdi, QWORD PTR [rax]      # items[i] first...
    mov rsi, QWORD PTR [rax + 8]
    mov rdx, r12                  # ...then a
    mov rcx, r13
    call ops_values_equal
    test eax, eax
    jnz .Lp_in_yes
    inc rbx
    jmp .Lp_in_scan
.Lp_in_yes:
    mov edx, 1
    jmp .Lp_in_done
.Lp_in_no:
    xor edx, edx
.Lp_in_done:
    mov eax, TAG_TRUTH
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
.Lp_in_not_list:
    cmp r14, TAG_TEXT
    jne .Lp_in_bad_container
    cmp r12, TAG_TEXT
    jne .Lp_in_bad_needle
    mov rdi, r15                  # the text to search in
    mov rsi, r13                  # the text to look for
    xor edx, edx                  # from byte 0
    call p_text_find              # rax = byte offset, or -1 when it is not there
    test rax, rax
    setns dl                      # 0 or more means found
    movzx edx, dl
    jmp .Lp_in_done
.Lp_in_bad_container:
    # "I can't look inside <b>. 'in' works with lists and text."
    lea rdi, [rip + t_ops_in_head]
    mov rsi, r14
    mov rdx, r15
    lea rcx, [rip + t_ops_in_tail]
    xor r8d, r8d
    jmp p_fail_msg3
.Lp_in_bad_needle:
    # "I can only look for text inside text, not <a>."
    lea rdi, [rip + t_ops_in_text_head]
    mov rsi, r12
    mov rdx, r13
    lea rcx, [rip + t_ops_dot]
    xor r8d, r8d
    jmp p_fail_msg3

# p_not_in(a, b) -> truth: the opposite of p_in (the same errors).
    .section .text.p_not_in,"ax",@progbits
    .globl p_not_in
p_not_in:
    sub rsp, 8
    call p_in
    add rsp, 8
    xor edx, 1
    ret

# ==================================================================================
#  Square brackets: reading and writing a position
# ==================================================================================

# p_index(x, i) -> value: x[i]. A list gives the item. A text gives a NEW text of ONE character
# (characters, not bytes). Anything else: "I can only use [ ] on lists and text, not on <x>."
    .section .text.p_index,"ax",@progbits
    .globl p_index
p_index:
    cmp rdi, TAG_LIST
    je ops_index_list
    cmp rdi, TAG_TEXT
    je ops_index_text
    mov rdx, rsi
    mov rsi, rdi
    lea rdi, [rip + t_ops_index_head]
    lea rcx, [rip + t_ops_dot]
    xor r8d, r8d
    jmp p_fail_msg3

# ops_index_list(rsi = the list object, (rdx, rcx) = the index) -> the item, copied.
    .section .text.ops_index_list,"ax",@progbits
ops_index_list:
    push rbx                      # one push: rsp is aligned for the call below
    mov rbx, rsi
    mov rdi, QWORD PTR [rbx + LIST_LEN]
    lea rsi, [rip + t_ops_list]
    call ops_resolve_index        # rax = the position
    shl rax, 4
    add rax, QWORD PTR [rbx + LIST_ITEMS]
    mov rdx, QWORD PTR [rax + 8]  # the payload first, because rax is about to change
    mov rax, QWORD PTR [rax]
    pop rbx
    ret

# ops_index_text(rsi = the text object, (rdx, rcx) = the index) -> a NEW one-character text.
# The position counts characters, so an emoji is one position, however many bytes it takes.
    .section .text.ops_index_text,"ax",@progbits
ops_index_text:
    push rbx
    push r12
    push r13
    push r14
    push r15                      # five pushes: aligned
    mov rbx, rsi                  # the text object
    mov r13, rdx                  # the index, kept for the second call
    mov r14, rcx
    lea rdi, [rbx + TEXT_BYTES]
    mov rsi, QWORD PTR [rbx + TEXT_LEN]
    call p_utf8_count             # rax = how many characters there are
    mov rdi, rax
    mov rdx, r13
    mov rcx, r14
    lea rsi, [rip + t_ops_text]
    call ops_resolve_index        # rax = the character position
    mov r12, rax
    lea rdi, [rbx + TEXT_BYTES]   # where is that character, in bytes?
    mov rsi, QWORD PTR [rbx + TEXT_LEN]
    mov rdx, r12
    call p_utf8_offset            # rax = the byte offset of the character
    mov r12, rax
    lea rdi, [rbx + TEXT_BYTES]
    add rdi, r12                  # the character's first byte
    mov rsi, QWORD PTR [rbx + TEXT_LEN]
    sub rsi, r12                  # the bytes left from there
    call p_utf8_decode            # edx = how many bytes that character takes (1 to 4)
    mov r13d, edx
    lea rdi, [rbx + TEXT_BYTES]
    add rdi, r12
    mov rsi, r13
    call p_text_from              # a new text with just that character
    mov rdx, rax
    mov eax, TAG_TEXT
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# p_set_index(x, i, v in (r8, r9)) -> nothing. x[i] = v for a list. Text can't be changed one
# letter at a time. Anything else: "I can only use [ ] on lists, not on <x>."
    .section .text.p_set_index,"ax",@progbits
    .globl p_set_index
p_set_index:
    cmp rdi, TAG_LIST
    jne .Lp_set_index_not_list
    push rbx
    push r12
    push r13                      # three pushes: aligned
    mov rbx, rsi                  # the list
    mov r12, r8                   # the value to store
    mov r13, r9
    mov rdi, QWORD PTR [rbx + LIST_LEN]
    lea rsi, [rip + t_ops_list]
    call ops_resolve_index        # rax = the position; (rdx, rcx) still hold the index
    shl rax, 4
    add rax, QWORD PTR [rbx + LIST_ITEMS]
    mov QWORD PTR [rax], r12
    mov QWORD PTR [rax + 8], r13
    pop r13
    pop r12
    pop rbx
    ret
.Lp_set_index_not_list:
    cmp rdi, TAG_TEXT
    jne .Lp_set_index_bad
    lea rdi, [rip + t_ops_set_text]
    lea rsi, [rip + t_ops_set_text_hint]
    jmp p_fail
.Lp_set_index_bad:
    mov rdx, rsi
    mov rsi, rdi
    lea rdi, [rip + t_ops_set_head]
    lea rcx, [rip + t_ops_dot]
    xor r8d, r8d
    jmp p_fail_msg3

# p_add_to(current, v) -> value. "add v to current": a list gets v at the end (the SAME list
# comes back, so every name for it sees the change). Anything else is p_add(current, v).
    .section .text.p_add_to,"ax",@progbits
    .globl p_add_to
p_add_to:
    cmp rdi, TAG_LIST
    jne p_add
    push rbx                      # one push: aligned for the call
    mov rbx, rsi                  # the list
    mov rdi, rsi
    mov rsi, rdx                  # v's tag and payload
    mov rdx, rcx
    call p_list_push
    mov rdx, rbx                  # hand back the same list
    mov eax, TAG_LIST
    pop rbx
    ret

# p_remove_from(current, v) -> nothing. "remove v from current": the FIRST item equal to v goes,
# and the items after it move down one place. If there is none: "I can't remove <v> because it
# isn't in the list." If current is not a list: "I can only remove things from lists, not from
# <current>."
    .section .text.p_remove_from,"ax",@progbits
    .globl p_remove_from
p_remove_from:
    cmp rdi, TAG_LIST
    jne .Lp_remove_from_not_list
    push rbx
    push r12
    push r13
    push r14
    push r15                      # five pushes: aligned
    mov rbx, rsi                  # the list
    mov r12, rdx                  # v: tag
    mov r13, rcx                  # v: payload
    xor r14d, r14d                # i = 0
.Lp_remove_from_scan:
    cmp r14, QWORD PTR [rbx + LIST_LEN]
    jae .Lp_remove_from_missing
    mov r15, r14
    shl r15, 4
    add r15, QWORD PTR [rbx + LIST_ITEMS]         # &items[i]
    mov rdi, QWORD PTR [r15]
    mov rsi, QWORD PTR [r15 + 8]
    mov rdx, r12
    mov rcx, r13
    call ops_values_equal         # items[i] == v ?
    test eax, eax
    jnz .Lp_remove_from_found
    inc r14
    jmp .Lp_remove_from_scan
.Lp_remove_from_found:
    # Slide the items after it down by one place (copy len - i - 1 items, 16 bytes each).
    # The source starts one item above the destination and rep movsb copies forwards, so the
    # overlapping copy is safe here.
    mov rdi, r15                  # to &items[i]
    lea rsi, [r15 + 16]           # from &items[i + 1]
    mov rcx, QWORD PTR [rbx + LIST_LEN]
    sub rcx, r14
    dec rcx                       # the number of items to move (at least 0)
    shl rcx, 4
    rep movsb
    dec QWORD PTR [rbx + LIST_LEN]
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
.Lp_remove_from_missing:
    mov rsi, r12
    mov rdx, r13
    lea rdi, [rip + t_ops_remove_head]
    lea rcx, [rip + t_ops_remove_tail]
    xor r8d, r8d
    jmp p_fail_msg3
.Lp_remove_from_not_list:
    mov rdx, rsi
    mov rsi, rdi
    lea rdi, [rip + t_ops_remove_bad]
    lea rcx, [rip + t_ops_dot]
    xor r8d, r8d
    jmp p_fail_msg3

# ===================================== end of the operators ==========================

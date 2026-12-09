# =====================================================================================
#  PotatoLang x86-64 runtime, part 5 of 6: THE LIST SHELF                          🥔
#
#  The built-ins that work on lists: range, sort, copy, pop, pick, shuffle, sum, min, max.
#  Each one does exactly what call_builtin() does in src/interp.rs, error texts included.
#
#  Every built-in gets three things: a pointer to its arguments (16 bytes each, in rdi),
#  how many there are (rsi), and the name it was called by, as a text object (rdx). It
#  answers with a value in (rax, rdx). See src/backends/asm/ABI.md, section 5.
#
#  Lists are [len][cap][items*] and every item is a 16-byte (tag, payload) pair, so item i
#  sits at items + 16 * i.
#
#  Sorting (bi_sort) is stable: when two items are equal, the one that came first stays
#  first. Up to 20 items we use an insertion sort, the very steps Rust's sort_by takes for
#  small lists, so the interpreter and this runtime agree even on odd comparisons. Longer
#  lists use a bottom-up merge sort: the items first go into rows of one, then the rows are
#  merged into rows of two, then of four, and so on, until one row holds them all.
# =====================================================================================

# -------------------------------------------------------------------------------------
#  Texts the list shelf needs (each one is a text object in its own rodata section)
# -------------------------------------------------------------------------------------
    TEXTLIT t_lst_range_big, "That range is too big. A potato sack only holds ten million things."
    TEXTLIT t_lst_range_zero, "range's step can't be 0."
    TEXTLIT t_lst_sort_kind, "'sort' needs a list of only numbers or only text."
    TEXTLIT t_lst_pop_head, "'pop' wants a list, but got "
    TEXTLIT t_lst_pop_empty, "I can't pop from an empty list."
    TEXTLIT t_lst_pick_empty, "I can't pick from an empty list."
    TEXTLIT t_lst_sum_head, "'sum' needs a list of numbers, but it has "
    TEXTLIT t_lst_sum_tail, " in it."
    TEXTLIT t_lst_least_tail, "' needs at least one value, but the list is empty."
    TEXTLIT t_lst_dot, "."
    TEXTLIT t_lst_op_lt, "<"
    TEXTLIT t_lst_op_gt, ">"

# -------------------------------------------------------------------------------------
#  lst_want_list(rdi = the first argument, rdx = the name it was called by) -> rax = list
#  Returns the list object, or fails with "'<name>' wants a list, but got <desc>." when the
#  argument is not a list. Every built-in that wants a list starts with this.
# -------------------------------------------------------------------------------------
    .section .text.lst_want_list,"ax",@progbits
lst_want_list:
    cmp QWORD PTR [rdi], TAG_LIST
    jne .Llst_want_list_bad
    mov rax, QWORD PTR [rdi + 8]          # the list object
    ret
.Llst_want_list_bad:
    mov rcx, QWORD PTR [rdi + 8]          # the value we got: its payload...
    mov rax, QWORD PTR [rdi]              # ...and its tag
    mov rdi, rdx                          # the name, for the message
    lea rsi, [rip + p_txt_k_list]         # "a list"
    mov rdx, rax                          # the tag
    jmp p_fail_wants                      # never returns

# -------------------------------------------------------------------------------------
#  bi_range(a, b [, step]): the list a, a+step, a+2*step, ... that stops before reaching b
#  (step is 1 when it is not given). A step below zero counts down. All of them must be whole
#  numbers (checked in the order a, b, step, like the interpreter), the step can't be 0, and
#  the list may hold at most ten million numbers, so the potato sack stays a sane size.
#  How many numbers: with gap = |b - a| as an UNSIGNED 64-bit number (it always fits, even
#  when it doesn't fit an i64) and s = |step|, it is (gap - 1) / s + 1 when b is ahead of a
#  in the step's direction, and 0 otherwise. (That is the "128-bit care" the interpreter
#  gets from i128.)
# -------------------------------------------------------------------------------------
    .section .text.bi_range,"ax",@progbits
    .globl bi_range
bi_range:
    push rbx
    push r12
    push r13
    push r14                              # 4 pushes: rsp is still 8 mod 16...
    sub rsp, 8                            # ...so take 8 more. Now calls see an aligned stack.
    mov rbx, rdi                          # rbx = the arguments
    mov r12, rdx                          # r12 = the name (for the messages)
    mov r13, rsi                          # r13 = how many arguments
    cmp QWORD PTR [rbx], TAG_INT          # a must be a whole number...
    jne .Lbi_range_want_a
    cmp QWORD PTR [rbx + 16], TAG_INT     # ...and so must b...
    jne .Lbi_range_want_b
    mov r14d, 1                           # r14 = the step (1 unless one is given)
    cmp r13, 2
    jbe .Lbi_range_step_ok
    cmp QWORD PTR [rbx + 32], TAG_INT     # ...and the step
    jne .Lbi_range_want_step
    mov r14, QWORD PTR [rbx + 40]
    test r14, r14
    jz .Lbi_range_zero
.Lbi_range_step_ok:
    mov rax, QWORD PTR [rbx + 8]          # rax = a
    mov rcx, QWORD PTR [rbx + 24]         # rcx = b
    test r14, r14
    js .Lbi_range_down
    cmp rax, rcx
    jge .Lbi_range_empty                  # counting up, and b is not above a
    mov r8, rcx
    sub r8, rax                           # r8 = b - a, as a u64
    mov r9, r14                           # r9 = s
    jmp .Lbi_range_count
.Lbi_range_down:
    cmp rax, rcx
    jle .Lbi_range_empty                  # counting down, and b is not below a
    mov r8, rax
    sub r8, rcx                           # r8 = a - b, as a u64
    mov r9, r14
    neg r9                                # r9 = s (2^63 for the smallest i64: fine as a u64)
.Lbi_range_count:
    lea rax, [r8 - 1]
    xor edx, edx
    div r9                                # rax = (gap - 1) / s
    inc rax                               # how many numbers
    cmp rax, 10000000
    ja .Lbi_range_big
    mov r13, rax
    jmp .Lbi_range_make
.Lbi_range_empty:
    xor r13d, r13d
.Lbi_range_make:
    mov r12, QWORD PTR [rbx + 8]          # r12 = the first number (a); the name is no longer needed
    mov rdi, r13
    call p_list_new                       # rax = an empty list with room for them all
    mov rbx, rax                          # rbx = the new list (the arguments are done with)
    mov rdx, QWORD PTR [rbx + LIST_ITEMS] # rdx = where the next item goes
    mov rsi, r12                          # rsi = the number to write next
    xor eax, eax                          # eax = how many items are written
.Lbi_range_fill:
    cmp rax, r13
    jae .Lbi_range_filled
    mov QWORD PTR [rdx], TAG_INT          # the item: tag int...
    mov QWORD PTR [rdx + 8], rsi          # ...and the number
    add rdx, 16
    add rsi, r14                          # step to the next number (it may wrap after the last one: fine)
    inc rax
    jmp .Lbi_range_fill
.Lbi_range_filled:
    mov QWORD PTR [rbx + LIST_LEN], r13   # the list now holds every item
    mov eax, TAG_LIST
    mov rdx, rbx                          # the answer: (list, the list object)
    add rsp, 8
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
.Lbi_range_want_a:
    mov rdi, r12                          # 'range' wants a whole number, but got <a>.
    lea rsi, [rip + p_txt_k_int]
    mov rcx, QWORD PTR [rbx + 8]          # the payload of a
    mov rdx, QWORD PTR [rbx]              # the tag of a
    jmp p_fail_wants
.Lbi_range_want_b:
    mov rdi, r12                          # 'range' wants a whole number, but got <b>.
    lea rsi, [rip + p_txt_k_int]
    mov rcx, QWORD PTR [rbx + 24]         # the payload of b
    mov rdx, QWORD PTR [rbx + 16]         # the tag of b
    jmp p_fail_wants
.Lbi_range_want_step:
    mov rdi, r12                          # 'range' wants a whole number, but got <step>.
    lea rsi, [rip + p_txt_k_int]
    mov rcx, QWORD PTR [rbx + 40]
    mov rdx, QWORD PTR [rbx + 32]
    jmp p_fail_wants
.Lbi_range_zero:
    lea rdi, [rip + t_lst_range_zero]
    xor esi, esi
    jmp p_fail
.Lbi_range_big:
    lea rdi, [rip + t_lst_range_big]
    xor esi, esi                          # no hint
    jmp p_fail

# -------------------------------------------------------------------------------------
#  lst_cmp_items(rdi = address of item A, rsi = address of item B) -> eax = -1, 0 or 1
#  How sort compares two items. Two ints: as signed numbers. Two texts: byte order (which is
#  code point order), through p_text_cmp. Any other number pair (an int and a float, or two
#  floats): both become doubles and go through ucomisd. Equal gives 0. A pair that cannot be
#  compared (floats are always finite, so this never happens) also gives 0.
# -------------------------------------------------------------------------------------
    .section .text.lst_cmp_items,"ax",@progbits
lst_cmp_items:
    mov rax, QWORD PTR [rdi]              # the tag of A
    mov rdx, QWORD PTR [rsi]              # the tag of B
    cmp rax, TAG_INT
    jne .Llst_cmp_items_not_ints
    cmp rdx, TAG_INT
    jne .Llst_cmp_items_not_ints
    mov rax, QWORD PTR [rdi + 8]          # two ints: a signed compare of the payloads
    cmp rax, QWORD PTR [rsi + 8]
    jl .Llst_cmp_items_less
    jg .Llst_cmp_items_greater
    xor eax, eax
    ret
.Llst_cmp_items_not_ints:
    cmp rax, TAG_TEXT
    jne .Llst_cmp_items_numbers
    cmp rdx, TAG_TEXT
    jne .Llst_cmp_items_numbers
    mov rdi, QWORD PTR [rdi + 8]          # two texts: p_text_cmp(text A, text B) gives -1, 0 or 1
    mov rsi, QWORD PTR [rsi + 8]
    jmp p_text_cmp                        # a tail jump: its answer is our answer
.Llst_cmp_items_numbers:
    # At least one float is here. Turn both into doubles in xmm0 (A) and xmm1 (B).
    mov rax, QWORD PTR [rdi + 8]
    cmp QWORD PTR [rdi], TAG_INT
    jne 1f
    cvtsi2sd xmm0, rax                    # an int: convert it (rounds like Rust's `as f64`)
    jmp 2f
1:  movq xmm0, rax                        # a float: its bits already are a double
2:  mov rax, QWORD PTR [rsi + 8]
    cmp QWORD PTR [rsi], TAG_INT
    jne 3f
    cvtsi2sd xmm1, rax
    jmp 4f
3:  movq xmm1, rax
4:  ucomisd xmm0, xmm1                    # flags: CF = A < B, ZF = equal, PF = unordered
    jp .Llst_cmp_items_equal              # unordered (a NaN): equal, like partial_cmp().unwrap_or(Equal)
    ja .Llst_cmp_items_greater            # A > B
    jb .Llst_cmp_items_less               # A < B
.Llst_cmp_items_equal:
    xor eax, eax
    ret
.Llst_cmp_items_less:
    mov eax, -1
    ret
.Llst_cmp_items_greater:
    mov eax, 1
    ret

# -------------------------------------------------------------------------------------
#  lst_merge_runs(rdi = left run start, rsi = left run end, rdx = right run start,
#                 rcx = right run end, r8 = output start) -> nothing
#  Merges two sorted runs of items into the output, stably. The pointers are ADDRESSES: each
#  one walks forward through its run. A tie takes the left item first. When one run runs
#  out, the rest of the other run is copied to the end, unchanged.
# -------------------------------------------------------------------------------------
    .section .text.lst_merge_runs,"ax",@progbits
lst_merge_runs:
    push rbx
    push r12
    push r13
    push r14
    push r15                              # 5 pushes: the stack is aligned for lst_cmp_items
    mov rbx, rdi                          # rbx = next item of the left run
    mov r12, rsi                          # r12 = end of the left run
    mov r13, rdx                          # r13 = next item of the right run
    mov r14, rcx                          # r14 = end of the right run
    mov r15, r8                           # r15 = next free slot of the output
.Llst_merge_runs_loop:
    cmp rbx, r12
    jae .Llst_merge_runs_rest             # the left run is used up
    cmp r13, r14
    jae .Llst_merge_runs_rest             # the right run is used up
    mov rdi, r13                          # is the right item strictly smaller than the left one?
    mov rsi, rbx
    call lst_cmp_items                    # eax = -1, 0 or 1 for (right vs left)
    test eax, eax
    jl .Llst_merge_runs_take_right        # strictly smaller: the right one goes first
    mov rax, QWORD PTR [rbx]              # otherwise the left one goes first (ties stay in order)
    mov rdx, QWORD PTR [rbx + 8]
    mov QWORD PTR [r15], rax
    mov QWORD PTR [r15 + 8], rdx
    add rbx, 16
    add r15, 16
    jmp .Llst_merge_runs_loop
.Llst_merge_runs_take_right:
    mov rax, QWORD PTR [r13]
    mov rdx, QWORD PTR [r13 + 8]
    mov QWORD PTR [r15], rax
    mov QWORD PTR [r15 + 8], rdx
    add r13, 16
    add r15, 16
    jmp .Llst_merge_runs_loop
.Llst_merge_runs_rest:
    # Only one run can still have items. Copy the leftovers of both (one copy is empty).
    mov rdi, r15
    mov rsi, rbx
    mov rcx, r12
    sub rcx, rbx                          # bytes left in the left run
    rep movsb                             # rdi and rsi move on by themselves
    mov rsi, r13
    mov rcx, r14
    sub rcx, r13                          # bytes left in the right run
    rep movsb
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# -------------------------------------------------------------------------------------
#  lst_insertion_sort(rdi = items, rsi = how many) -> nothing
#  Stable insertion sort, IN PLACE. Each item in turn slides left past the bigger items in
#  front of it. It makes the same comparisons, in the same order, as Rust's sort_by does for
#  up to 20 items (its "small sort"). So even a comparison that is not transitive (an int
#  above 2^53 next to a float that rounds to the same double) gives the interpreter's answer.
#  The item being inserted is copied to a stack slot, because the comparison needs an address.
# -------------------------------------------------------------------------------------
    .section .text.lst_insertion_sort,"ax",@progbits
lst_insertion_sort:
    push rbx
    push r12
    push r13
    push r14
    push r15                              # 5 pushes: aligned for the calls below
    sub rsp, 16                           # [rsp] = the item being inserted (tag, payload)
    mov rbx, rdi                          # rbx = the first item
    mov r12, rsi                          # r12 = how many items
    mov r13d, 1                           # r13 = the index of the item being inserted
.Llst_insertion_sort_next:
    cmp r13, r12
    jae .Llst_insertion_sort_done
    mov r14, r13
    shl r14, 4
    add r14, rbx                          # r14 = the address of that item (the "tail")
    mov rdi, r14
    lea rsi, [r14 - 16]                   # the item just before it
    call lst_cmp_items                    # is the tail strictly smaller than its neighbour?
    test eax, eax
    jge .Llst_insertion_sort_advance      # no: it is already in place
    mov rax, QWORD PTR [r14]              # yes: lift the tail out into the stack slot...
    mov rdx, QWORD PTR [r14 + 8]
    mov QWORD PTR [rsp], rax
    mov QWORD PTR [rsp + 8], rdx
    mov r15, r14                          # ...leaving a hole at r15
.Llst_insertion_sort_shift:
    # The item before the hole moves into the hole, and the hole moves back to where it was.
    mov rax, QWORD PTR [r15 - 16]
    mov rdx, QWORD PTR [r15 - 8]
    mov QWORD PTR [r15], rax
    mov QWORD PTR [r15 + 8], rdx
    sub r15, 16
    cmp r15, rbx
    jbe .Llst_insertion_sort_place        # the hole is at the very front: stop here
    mov rdi, rsp                          # keep going while the lifted item is smaller...
    lea rsi, [r15 - 16]                   # ...than the item before the hole
    call lst_cmp_items
    test eax, eax
    jl .Llst_insertion_sort_shift
.Llst_insertion_sort_place:
    mov rax, QWORD PTR [rsp]              # drop the lifted item into the hole
    mov rdx, QWORD PTR [rsp + 8]
    mov QWORD PTR [r15], rax
    mov QWORD PTR [r15 + 8], rdx
.Llst_insertion_sort_advance:
    inc r13
    jmp .Llst_insertion_sort_next
.Llst_insertion_sort_done:
    add rsp, 16
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# -------------------------------------------------------------------------------------
#  lst_sort_items(rdi = items, rsi = how many) -> nothing
#  Sorts the items IN PLACE, smallest first, using lst_cmp_items. Up to 20 items: insertion
#  sort (see above). More than that: a bottom-up merge sort. Each pass merges pairs of
#  neighbouring runs from the source into the destination (a scratch array from p_alloc),
#  then the two arrays swap roles, and the runs double in length. When the number of passes
#  is odd, the answer sits in the scratch array, so it is copied back.
# -------------------------------------------------------------------------------------
    .section .text.lst_sort_items,"ax",@progbits
lst_sort_items:
    push rbx
    push r12
    push r13
    push r14
    push r15                              # 5 pushes: aligned again
    sub rsp, 16                           # two stack slots: [rsp] = run length, [rsp+8] = run start
    mov rbx, rdi                          # rbx = the items (where the answer must end up)
    mov r12, rsi                          # r12 = how many items
    cmp r12, 2
    jb .Llst_sort_items_done              # 0 or 1 items are already sorted
    cmp r12, 20
    ja .Llst_sort_items_merge             # more than 20: the merge sort below
    mov rdi, rbx
    mov rsi, r12
    call lst_insertion_sort               # 2 to 20 items: insertion sort, like Rust's small sort
    jmp .Llst_sort_items_done
.Llst_sort_items_merge:
    mov rdi, r12
    shl rdi, 4
    call p_alloc                          # rax = the scratch array (zeroed, 16-byte aligned)
    mov r13, rax                          # r13 = the scratch array (only used as a pointer)
    mov r14, rbx                          # r14 = where this pass reads from
    mov r15, r13                          # r15 = where this pass writes to
    mov QWORD PTR [rsp], 1                # the first runs hold one item each
.Llst_sort_items_pass:
    mov rax, QWORD PTR [rsp]
    cmp rax, r12
    jae .Llst_sort_items_copy_back        # one run as long as everything: the sort is finished
    mov QWORD PTR [rsp + 8], 0            # the first pair of runs starts at item 0
.Llst_sort_items_run:
    mov r10, QWORD PTR [rsp + 8]          # r10 = the start index of this pair of runs
    cmp r10, r12
    jae .Llst_sort_items_pass_done
    mov r11, QWORD PTR [rsp]              # r11 = the run length (in items)
    lea r9, [r10 + r11]                   # r9 = where the second run starts (the middle)...
    cmp r9, r12
    cmova r9, r12                         # ...but never past the end
    lea r8, [r9 + r11]                    # r8 = where the second run ends...
    cmp r8, r12
    cmova r8, r12                         # ...also never past the end
    # Now turn the indexes into addresses for lst_merge_runs (each item is 16 bytes).
    mov rdi, r10
    shl rdi, 4
    add rdi, r14                          # rdi = left run start
    mov rsi, r9
    shl rsi, 4
    add rsi, r14                          # rsi = left run end = right run start
    mov rdx, rsi                          # rdx = right run start
    mov rcx, r8
    shl rcx, 4
    add rcx, r14                          # rcx = right run end
    mov r8, r10
    shl r8, 4
    add r8, r15                           # r8 = output start
    call lst_merge_runs
    mov rax, QWORD PTR [rsp + 8]          # the next pair of runs starts two run lengths further on
    mov rdx, QWORD PTR [rsp]
    lea rax, [rax + rdx * 2]
    mov QWORD PTR [rsp + 8], rax
    jmp .Llst_sort_items_run
.Llst_sort_items_pass_done:
    mov rax, r14                          # this pass's output becomes the next pass's input
    mov r14, r15
    mov r15, rax
    mov rax, QWORD PTR [rsp]
    add rax, rax                          # the runs are twice as long now
    mov QWORD PTR [rsp], rax
    jmp .Llst_sort_items_pass
.Llst_sort_items_copy_back:
    cmp r14, rbx                          # is the answer in the items already?
    je .Llst_sort_items_done
    mov rdi, rbx
    mov rsi, r14
    mov rcx, r12
    shl rcx, 4                            # the number of bytes
    rep movsb                             # copy the scratch array back into the items
.Llst_sort_items_done:
    add rsp, 16
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# -------------------------------------------------------------------------------------
#  bi_sort(xs): a NEW list with the same items, smallest first (the list you gave is not
#  changed). Every item must be a number (ints and floats may be mixed) or every item must
#  be text. An empty list is fine. Equal items keep their order, so the int 2 stays ahead of
#  the float 2.0 when that is how they came in.
# -------------------------------------------------------------------------------------
    .section .text.bi_sort,"ax",@progbits
    .globl bi_sort
bi_sort:
    push rbx
    push r12
    push r13                              # 3 pushes: the stack is aligned for calls
    call lst_want_list                    # rax = the list (rdi and rdx are still the arguments)
    mov rbx, rax                          # rbx = the list we were given
    mov r12d, 1                           # r12 = "every item is a number" (so far)
    mov r13d, 1                           # r13 = "every item is text" (so far)
    mov rcx, QWORD PTR [rbx + LIST_LEN]
    shl rcx, 4
    mov rdx, QWORD PTR [rbx + LIST_ITEMS] # rdx = the current item
    lea r9, [rdx + rcx]                   # r9 = the end of the items
.Lbi_sort_scan:
    cmp rdx, r9
    jae .Lbi_sort_scanned
    mov rax, QWORD PTR [rdx]              # the tag of this item
    lea rcx, [rax - 1]                    # tag 1 (int) becomes 0, tag 2 (float) becomes 1
    cmp rcx, 1
    jbe 1f                                # a number: "all numbers" stays as it was
    xor r12d, r12d                        # not a number, so not all numbers
1:  cmp rax, TAG_TEXT
    je 2f                                 # text: "all text" stays as it was
    xor r13d, r13d                        # not text, so not all text
2:  add rdx, 16
    jmp .Lbi_sort_scan
.Lbi_sort_scanned:
    test r12d, r12d
    jnz .Lbi_sort_ok                      # all numbers
    test r13d, r13d
    jnz .Lbi_sort_ok                      # all text
    lea rdi, [rip + t_lst_sort_kind]      # a mix (or something else): the sort refuses
    xor esi, esi
    jmp p_fail
.Lbi_sort_ok:
    mov rdi, rbx
    call p_list_copy                      # rax = a new list with the same items
    mov rbx, rax
    mov rdi, QWORD PTR [rbx + LIST_ITEMS]
    mov rsi, QWORD PTR [rbx + LIST_LEN]
    call lst_sort_items                   # sort the NEW list's items in place
    mov rdx, rbx                          # the answer: (list, the new list)
    mov eax, TAG_LIST
    pop r13
    pop r12
    pop rbx
    ret

# -------------------------------------------------------------------------------------
#  bi_copy(x): a separate copy of a list (a shallow copy: the items themselves are shared).
#  Anything else comes back as the very same value.
# -------------------------------------------------------------------------------------
    .section .text.bi_copy,"ax",@progbits
    .globl bi_copy
bi_copy:
    cmp QWORD PTR [rdi], TAG_LIST
    jne 1f
    sub rsp, 8                            # align the stack for the call
    mov rdi, QWORD PTR [rdi + 8]          # the list object
    call p_list_copy                      # rax = the new list object
    add rsp, 8
    mov rdx, rax
    mov eax, TAG_LIST
    ret
1:  mov rax, QWORD PTR [rdi]              # not a list: the same value comes back
    mov rdx, QWORD PTR [rdi + 8]
    ret

# -------------------------------------------------------------------------------------
#  bi_pop(xs): take the LAST item off the list (the list gets one shorter) and give it back.
#  An empty list, or anything that is not a list, is an error.
# -------------------------------------------------------------------------------------
    .section .text.bi_pop,"ax",@progbits
    .globl bi_pop
bi_pop:
    cmp QWORD PTR [rdi], TAG_LIST
    jne .Lbi_pop_not_list
    mov rsi, QWORD PTR [rdi + 8]          # rsi = the list
    mov rcx, QWORD PTR [rsi + LIST_LEN]
    test rcx, rcx
    jz .Lbi_pop_empty
    dec rcx                               # the index of the last item
    mov QWORD PTR [rsi + LIST_LEN], rcx   # the list is one item shorter now
    shl rcx, 4
    add rcx, QWORD PTR [rsi + LIST_ITEMS] # rcx = the address of the item we removed
    mov rax, QWORD PTR [rcx]              # its tag...
    mov rdx, QWORD PTR [rcx + 8]          # ...and its payload (the old slot is left alone)
    ret
.Lbi_pop_not_list:
    mov rsi, QWORD PTR [rdi]              # the tag of what we got...
    mov rdx, QWORD PTR [rdi + 8]          # ...and its payload: "'pop' wants a list, but got <desc>."
    lea rdi, [rip + t_lst_pop_head]
    lea rcx, [rip + t_lst_dot]
    xor r8d, r8d                          # no hint
    jmp p_fail_msg3
.Lbi_pop_empty:
    lea rdi, [rip + t_lst_pop_empty]
    xor esi, esi                          # no hint
    jmp p_fail

# -------------------------------------------------------------------------------------
#  bi_pick(xs): one random item from the list (the list itself does not change). It uses
#  one random number, from 0 to len - 1, exactly like the interpreter's rng.range.
# -------------------------------------------------------------------------------------
    .section .text.bi_pick,"ax",@progbits
    .globl bi_pick
bi_pick:
    push rbx                              # one push: the stack is aligned for calls
    call lst_want_list                    # rax = the list (or it fails)
    mov rbx, rax
    mov rax, QWORD PTR [rbx + LIST_LEN]
    test rax, rax
    jz .Lbi_pick_empty
    lea rsi, [rax - 1]                    # the random index runs from 0 to len - 1
    xor edi, edi
    call p_rng_range                      # rax = the index
    shl rax, 4
    add rax, QWORD PTR [rbx + LIST_ITEMS] # rax = the address of the item
    mov rdx, QWORD PTR [rax + 8]          # its payload
    mov rax, QWORD PTR [rax]              # its tag (last, because rax held the address)
    pop rbx
    ret
.Lbi_pick_empty:
    lea rdi, [rip + t_lst_pick_empty]
    xor esi, esi                          # no hint
    jmp p_fail

# -------------------------------------------------------------------------------------
#  bi_shuffle(xs): a NEW list with the same items in a random order (the list you gave
#  does not change). Fisher-Yates: walk i down from the end, and swap item i with a random
#  item j from 0 to i. The random numbers are drawn in the same order as the interpreter.
#  A list of 0 or 1 items draws no numbers at all.
# -------------------------------------------------------------------------------------
    .section .text.bi_shuffle,"ax",@progbits
    .globl bi_shuffle
bi_shuffle:
    push rbx
    push r12
    push r13                              # 3 pushes: the stack is aligned for calls
    call lst_want_list                    # rax = the list we were given
    mov rdi, rax
    call p_list_copy                      # rax = the copy that we will shuffle
    mov rbx, rax                          # rbx = the copy
    mov r12, QWORD PTR [rbx + LIST_LEN]   # r12 = i, starting just past the end
.Lbi_shuffle_loop:
    cmp r12, 1
    jbe .Lbi_shuffle_done                 # while i > 1
    dec r12                               # i = i - 1
    xor edi, edi                          # j = a random number from 0 to i
    mov rsi, r12
    call p_rng_range
    mov r13, rax                          # r13 = j
    mov rdx, QWORD PTR [rbx + LIST_ITEMS]
    mov rax, r12
    shl rax, 4
    add rax, rdx                          # rax = the address of item i
    mov rcx, r13
    shl rcx, 4
    add rcx, rdx                          # rcx = the address of item j
    mov r8, QWORD PTR [rax]               # swap the two 16-byte items
    mov r9, QWORD PTR [rax + 8]
    mov r10, QWORD PTR [rcx]
    mov r11, QWORD PTR [rcx + 8]
    mov QWORD PTR [rax], r10
    mov QWORD PTR [rax + 8], r11
    mov QWORD PTR [rcx], r8
    mov QWORD PTR [rcx + 8], r9
    jmp .Lbi_shuffle_loop
.Lbi_shuffle_done:
    mov rdx, rbx                          # the answer: (list, the shuffled copy)
    mov eax, TAG_LIST
    pop r13
    pop r12
    pop rbx
    ret

# -------------------------------------------------------------------------------------
#  bi_sum(xs): add up a list of numbers. The total starts as int 0 and each item goes
#  through p_add, so an int overflow is an error and a float makes the total a float. The
#  check that each item is a number comes first, for each item, just like the interpreter.
# -------------------------------------------------------------------------------------
    .section .text.bi_sum,"ax",@progbits
    .globl bi_sum
bi_sum:
    push rbx
    push r12
    push r13
    push r14
    push r15                              # 5 pushes: the stack is aligned for calls
    call lst_want_list                    # rax = the list
    mov rbx, rax
    mov r12, QWORD PTR [rbx + LIST_ITEMS] # r12 = the current item
    mov rax, QWORD PTR [rbx + LIST_LEN]
    shl rax, 4
    lea r13, [r12 + rax]                  # r13 = the end of the items
    mov r14d, TAG_INT                     # the total starts as int 0: tag in r14...
    xor r15d, r15d                        # ...and payload in r15
.Lbi_sum_loop:
    cmp r12, r13
    jae .Lbi_sum_done
    mov rax, QWORD PTR [r12]              # the tag of this item
    lea rcx, [rax - 1]                    # tags 1 (int) and 2 (float) become 0 and 1
    cmp rcx, 1
    ja .Lbi_sum_not_number
    mov rdi, r14                          # p_add(total, item): the total goes in (rdi, rsi)...
    mov rsi, r15
    mov rdx, QWORD PTR [r12]              # ...and the item in (rdx, rcx)
    mov rcx, QWORD PTR [r12 + 8]
    call p_add                            # (rax, rdx) = the new total
    mov r14, rax
    mov r15, rdx
    add r12, 16
    jmp .Lbi_sum_loop
.Lbi_sum_done:
    mov rax, r14
    mov rdx, r15
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret
.Lbi_sum_not_number:
    mov rsi, QWORD PTR [r12]              # the tag of the item...
    mov rdx, QWORD PTR [r12 + 8]          # ...and its payload: "'sum' needs ... but it has <desc> in it."
    lea rdi, [rip + t_lst_sum_head]
    lea rcx, [rip + t_lst_sum_tail]
    xor r8d, r8d                          # no hint
    jmp p_fail_msg3

# -------------------------------------------------------------------------------------
#  bi_min(...) and bi_max(...): the smallest or the biggest value. Both do the work in
#  lst_minmax. The only difference is the flag in ecx (0 = min, 1 = max).
# -------------------------------------------------------------------------------------
    .section .text.bi_min,"ax",@progbits
    .globl bi_min
bi_min:
    xor ecx, ecx                          # 0: we want the smallest
    jmp lst_minmax

# -------------------------------------------------------------------------------------
#  bi_max(...): the biggest value, same arguments as bi_min. Only ecx differs (1 = max).
#  Inputs: rdi = the arguments, rsi = how many, rdx = the name. Output: (rax, rdx) = the value.
# -------------------------------------------------------------------------------------
    .section .text.bi_max,"ax",@progbits
    .globl bi_max
bi_max:
    mov ecx, 1                            # 1: we want the biggest
    jmp lst_minmax

# -------------------------------------------------------------------------------------
#  lst_minmax(rdi = the arguments, rsi = how many, rdx = the name, ecx = 0 for min, 1 for max)
#  -> (rax, rdx) = the winner.
#  If there is one argument and it is a list, its items are the candidates. Otherwise the
#  arguments themselves are. The first candidate is the best so far. Each next candidate is
#  compared with the best by p_order, which is the interpreter's op_cmp (so it also gives the
#  same errors). A candidate takes over only when it is STRICTLY smaller (min) or bigger (max),
#  so a tie keeps the one that came first.
# -------------------------------------------------------------------------------------
    .section .text.lst_minmax,"ax",@progbits
lst_minmax:
    push rbx
    push rbp
    push r12
    push r13
    push r14                              # 5 pushes: the stack is aligned for calls
    mov rbp, rcx                          # rbp = 0 for min, 1 for max
    mov r12, rdx                          # r12 = the name (for the empty-list message)
    cmp rsi, 1
    jne .Llst_minmax_many                 # two or more arguments: they are the candidates
    cmp QWORD PTR [rdi], TAG_LIST
    jne .Llst_minmax_one                  # one plain value: it is the only candidate
    mov rbx, QWORD PTR [rdi + 8]          # one list: its items are the candidates
    mov r13, QWORD PTR [rbx + LIST_LEN]   # r13 = how many candidates
    mov rbx, QWORD PTR [rbx + LIST_ITEMS] # rbx = the first candidate
    jmp .Llst_minmax_start
.Llst_minmax_one:
    mov rbx, rdi                          # the argument itself is the one candidate
    mov r13d, 1
    jmp .Llst_minmax_start
.Llst_minmax_many:
    mov rbx, rdi                          # the arguments are the candidates
    mov r13, rsi
.Llst_minmax_start:
    test r13, r13
    jz .Llst_minmax_empty
    mov r14, rbx                          # r14 = the best so far (as an address)
    mov r12d, 1                           # r12 = the index of the next candidate
.Llst_minmax_loop:
    cmp r12, r13
    jae .Llst_minmax_done
    mov rax, r12
    shl rax, 4
    add rax, rbx                          # rax = the address of the candidate
    mov rdi, QWORD PTR [rax]              # p_order(candidate, best, op): the candidate in (rdi, rsi)...
    mov rsi, QWORD PTR [rax + 8]
    mov rdx, QWORD PTR [r14]              # ...the best in (rdx, rcx)...
    mov rcx, QWORD PTR [r14 + 8]
    lea r8, [rip + t_lst_op_lt]           # ...and the op name for error messages: "<" for min
    test rbp, rbp
    jz 1f
    lea r8, [rip + t_lst_op_gt]           # ">" for max
1:  call p_order                          # eax = -1, 0 or 1 for (candidate vs best)
    test rbp, rbp
    jnz .Llst_minmax_max
    test eax, eax                         # min: the candidate wins when it is smaller
    jge .Llst_minmax_next
    jmp .Llst_minmax_take
.Llst_minmax_max:
    test eax, eax                         # max: the candidate wins when it is bigger
    jle .Llst_minmax_next
.Llst_minmax_take:
    mov rax, r12
    shl rax, 4
    add rax, rbx
    mov r14, rax                          # the candidate is the new best
.Llst_minmax_next:
    inc r12
    jmp .Llst_minmax_loop
.Llst_minmax_done:
    mov rax, QWORD PTR [r14]              # the answer: the best candidate's tag...
    mov rdx, QWORD PTR [r14 + 8]          # ...and payload
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret
.Llst_minmax_empty:
    # "'<name>' needs at least one value, but the list is empty."
    call sb_new
    mov rbx, rax                          # rbx = the message builder
    mov rdi, rbx
    mov esi, 0x27                         # the opening '
    call sb_byte
    mov rdi, rbx
    mov rsi, r12                          # the name
    call sb_text
    mov rdi, rbx
    lea rsi, [rip + t_lst_least_tail]     # ' needs at least one value, but the list is empty.
    call sb_text
    mov rdi, rbx
    call sb_finish
    mov rdi, rax
    xor esi, esi                          # no hint
    jmp p_fail

# ===================================== end of the list shelf ========================

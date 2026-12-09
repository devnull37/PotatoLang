# =====================================================================================
#  PotatoLang x86-64 runtime, part 2 of 7: MEMORY, and the garbage collector.
#
#  In plain words:
#   * The potato field (the heap) is ONE stretch of address space, reserved with mmap when
#     the program starts: 64 GiB if the system allows it, else less. The kernel only gives
#     real memory for a page once the program writes to it, so the reservation is cheap.
#   * Every object lives in a BLOCK: a 16-byte header ([+0] the block's size in bytes,
#     [+8] flags) followed by the payload. p_alloc returns the payload address, zeroed and
#     16-byte aligned. A block never moves.
#   * Free blocks wait on free lists. A block under 4 KiB has an exact-size bin of its own
#     (the bin is the size / 16), so a block in a bin always fits exactly. A bigger block
#     waits on the list of its size class (the position of its highest set bit). A bitmap
#     says which lists are not empty. p_alloc takes an exact fit when there is one, else the
#     first block that is big enough, else cuts fresh space off the top of the field. Only
#     the big blocks of one size class can be too small for a request, so only they are
#     walked (first fit); a list of small blocks is never walked.
#   * The collector is mark and sweep. It runs now and then: when the bytes handed out since
#     the last run pass a threshold (64 MiB, or the live data if that is more).
#     MARK: it starts from the ROOTS: every register, the machine stack, and the program's
#     static data (globals and constants). A word that points into a block (at its start,
#     inside it, or just past its last byte) keeps that block alive, and the words inside a
#     live block are checked the same way. Nothing is moved, so no pointer ever needs
#     updating.
#     SWEEP: walk the field block by block. Blocks that were not marked become free space,
#     and neighbouring free space merges into one run. Free space at the very top of the
#     field gives the top back. Then the free lists are rebuilt from the runs.
#   * The scan is CONSERVATIVE: a number that merely looks like an address keeps a block
#     alive by mistake. That only wastes memory; it never breaks a program. Blocks flagged
#     ATOMIC (text bytes, string-builder buffers) are never scanned, so their digits and
#     letters can never keep anything alive.
#   * Two switches for debugging: POTATO_GC_STRESS=n collects before every n-th allocation
#     (a torture test), and POTATO_GC_STATS=1 prints one summary line when the program ends.
#
#  The memory the collector keeps (every part is one mmap, zeroed by the kernel):
#   * the FIELD: blocks that tile [base, top) with no gaps between them;
#   * the START BITMAP: one bit per 16-byte granule, set where a block starts (free or used).
#     To find the block that holds an address, scan backwards for the nearest set bit;
#   * the MARK STACK: marked blocks still waiting to be scanned. It cannot overflow: a block
#     is pushed only once per collection, and every block is at least 32 bytes;
#   * the CONTROL BLOCK: one page with the collector's own state (the GCB_ offsets below).
#     It lies outside the field, so the root scan never looks at it.
#
#  Contract: p_alloc and p_alloc_atomic preserve every register except rax, and may collect
#  first. The collector never allocates, and it never touches xmm or x87 registers.
# =====================================================================================

    .equ GC_MARK, 1                      # block flags (header offset 8)
    .equ GC_ATOMIC, 2
    .equ GC_FREE, 4
    .equ GC_HEADER, 16                   # header bytes, before the payload
    .equ GC_MIN_BLOCK, 32                # the smallest block: a header and 16 payload bytes
    .equ GC_BIN_LIMIT, 4096              # blocks under this size wait in exact-size bins
    .equ GC_LISTS, 320                   # 256 bins (index = size / 16), then 64 classes (256 + class)
    .equ GC_MIN_THRESHOLD, 67108864      # 64 MiB of handed-out blocks between collections
    .equ GC_CONTROL_BYTES, 4096
    .equ SYS_MUNMAP, 11

    # The control block (qword offsets). Its pointer is kept in p_gc_ctl.
    .equ GCB_BASE, 0                     # the first byte of the field
    .equ GCB_TOP, 8                      # the end of the blocks handed out so far
    .equ GCB_LIMIT, 16                   # the end of the reserved field
    .equ GCB_DIRTY, 24                   # the highest address ever handed out (zero above it)
    .equ GCB_BITMAP, 32                  # the start bitmap
    .equ GCB_MSTACK, 40                  # the mark stack: its base
    .equ GCB_MSP, 48                     # the mark stack: the next free entry
    .equ GCB_THRESHOLD, 56               # collect when GCB_SINCE plus a new block passes this
    .equ GCB_SINCE, 64                   # block bytes handed out since the last collection
    .equ GCB_LIVE, 72                    # bytes that survived the last collection
    .equ GCB_COLLECTS, 80                # collections so far
    .equ GCB_STRESS_N, 88                # allocations counted for POTATO_GC_STRESS
    .equ GCB_LISTMAP, 96                 # 5 qwords: bit i is set when free list i is not empty
    .equ GCB_HEADS, 256                  # the 320 free-list heads (list i: see GC_LISTS)

    .section .bss.p_gc_ctl,"aw",@nobits
    .balign 8
p_gc_ctl:    .zero 8                     # the control block (0 until p_gc_init reserved the field)

    # Field sizes to try, biggest first: 64 GiB, 16 GiB, 4 GiB, 1 GiB, 256 MiB.
    .section .rodata.p_gc_sizes,"a",@progbits
    .balign 8
p_gc_sizes:
    .quad 0x1000000000, 0x400000000, 0x100000000, 0x40000000, 0x10000000

    # The words of the stats line (POTATO_GC_STATS=1).
    .section .rodata.p_gc_text,"a",@progbits
p_gc_t_head: .ascii "\360\237\245\224 gc: "        # 9 bytes
p_gc_t_coll: .ascii " collections, "                 # 14 bytes
p_gc_t_live: .ascii " KB live, "                     # 10 bytes
p_gc_t_used: .ascii " KB of field used\n"            # 18 bytes

# ==================================================================================
#  Reserving memory
# ==================================================================================

# p_gc_map(rsi = bytes) -> rax = a new private, zeroed, lazily committed mapping, or 0.
    .section .text.p_gc_map,"ax",@progbits
p_gc_map:
    mov eax, SYS_MMAP
    xor edi, edi
    mov edx, 3                           # PROT_READ | PROT_WRITE
    mov r10d, 0x4022                     # MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE
    mov r8, -1
    xor r9d, r9d
    syscall                              # clobbers only rcx and r11
    cmp rax, -4096
    jbe .Lgc_map_ok
    xor eax, eax                         # the kernel answered -errno: no memory
.Lgc_map_ok:
    ret

# p_gc_unmap(rdi = address, rsi = bytes): gives a mapping back (only when a reservation fails)
    .section .text.p_gc_unmap,"ax",@progbits
p_gc_unmap:
    mov eax, SYS_MUNMAP
    syscall
    ret

# p_gc_init(): reserve the control block, the field, the start bitmap and the mark stack.
# Tries the field sizes from the biggest down. If none fits, p_gc_ctl stays 0 and the first
# allocation fails with "The potato field ran out of memory."
    .section .text.p_gc_init,"ax",@progbits
    .globl p_gc_init
p_gc_init:
    push rbx
    push r12
    push r13
    push r14
    push r15                             # 5 pushes: rsp is 16-aligned for the calls below
    mov esi, GC_CONTROL_BYTES
    call p_gc_map
    test rax, rax
    jz .Lgc_init_done
    mov rbx, rax                         # rbx = the control block
    xor r13d, r13d                       # r13 = which field size to try next
.Lgc_init_try:
    cmp r13, 5
    jae .Lgc_init_give_up
    lea rax, [rip + p_gc_sizes]
    mov r12, QWORD PTR [rax + r13*8]     # r12 = the field size in bytes
    mov rsi, r12
    call p_gc_map                        # the field
    test rax, rax
    jz .Lgc_init_next
    mov QWORD PTR [rbx + GCB_BASE], rax
    mov rsi, r12
    shr rsi, 7                           # the start bitmap: one bit per 16 bytes = size / 128
    call p_gc_map
    test rax, rax
    jz .Lgc_init_undo_field
    mov QWORD PTR [rbx + GCB_BITMAP], rax
    mov rsi, r12
    shr rsi, 2                           # the mark stack: size / 4 bytes of 8-byte entries
    call p_gc_map
    test rax, rax
    jz .Lgc_init_undo_bitmap
    mov QWORD PTR [rbx + GCB_MSTACK], rax
    mov QWORD PTR [rbx + GCB_MSP], rax
    mov rax, QWORD PTR [rbx + GCB_BASE]
    mov QWORD PTR [rbx + GCB_TOP], rax
    mov QWORD PTR [rbx + GCB_DIRTY], rax
    add rax, r12
    mov QWORD PTR [rbx + GCB_LIMIT], rax
    mov QWORD PTR [rbx + GCB_THRESHOLD], GC_MIN_THRESHOLD
    mov QWORD PTR [rip + p_gc_ctl], rbx
    jmp .Lgc_init_done
.Lgc_init_undo_bitmap:
    mov rdi, QWORD PTR [rbx + GCB_BITMAP]
    mov rsi, r12
    shr rsi, 7
    call p_gc_unmap
.Lgc_init_undo_field:
    mov rdi, QWORD PTR [rbx + GCB_BASE]
    mov rsi, r12
    call p_gc_unmap
.Lgc_init_next:
    inc r13
    jmp .Lgc_init_try
.Lgc_init_give_up:
    mov rdi, rbx
    mov esi, GC_CONTROL_BYTES
    call p_gc_unmap
.Lgc_init_done:
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# ==================================================================================
#  Allocation
# ==================================================================================

# p_alloc(rdi = bytes) -> rax = zeroed, 16-byte aligned payload that the collector SCANS.
# p_alloc_atomic(rdi = bytes): the same, but the collector never looks inside the payload.
# Both preserve every register except rax, and may collect first.
    .section .text.p_alloc,"ax",@progbits
    .globl p_alloc, p_alloc_atomic
p_alloc:
    xor eax, eax                         # flags: none (the payload may hold pointers)
    jmp .Lgc_alloc_start
p_alloc_atomic:
    mov eax, GC_ATOMIC                   # flags: pointer-free, never scanned
.Lgc_alloc_start:
    push rbx
    push rcx
    push rdx
    push rsi
    push rdi
    push r8
    push r9
    push r10
    push r11                             # 9 pushes: rsp is 16-aligned for the calls below
    mov r11, rax                         # r11 = the flags for the header
    mov rbx, QWORD PTR [rip + p_gc_ctl]  # rbx = the control block
    test rbx, rbx
    jz .Lgc_alloc_oom                    # the field was never reserved
    mov rax, rdi
    shr rax, 47
    jnz .Lgc_alloc_oom                   # far bigger than any field
    cmp rdi, 16
    jae .Lgc_alloc_round
    mov edi, 16
.Lgc_alloc_round:
    add rdi, 15
    and rdi, -16
    add rdi, GC_HEADER                   # rdi = need: the whole block, header included
    xor r10d, r10d                       # r10 = 1 once this call has collected
    mov rax, QWORD PTR [rip + p_gc_stress]
    test rax, rax
    jz .Lgc_alloc_budget
    # POTATO_GC_STRESS=n: every n-th allocation collects first (the torture test)
    mov rdx, QWORD PTR [rbx + GCB_STRESS_N]
    inc rdx
    cmp rdx, rax
    jb .Lgc_alloc_count
    xor edx, edx
    mov QWORD PTR [rbx + GCB_STRESS_N], rdx
    call p_gc_collect
    mov r10d, 1
    jmp .Lgc_alloc_search
.Lgc_alloc_count:
    mov QWORD PTR [rbx + GCB_STRESS_N], rdx
    jmp .Lgc_alloc_search
.Lgc_alloc_budget:
    # normal mode: collect once the budget of this round is used up
    mov rax, QWORD PTR [rbx + GCB_SINCE]
    add rax, rdi
    cmp rax, QWORD PTR [rbx + GCB_THRESHOLD]
    jbe .Lgc_alloc_search
    call p_gc_collect
    mov r10d, 1
.Lgc_alloc_search:
    cmp rdi, GC_BIN_LIMIT
    jae .Lgc_alloc_big
    # 1. a small need: the bin of exactly that size holds blocks that fit exactly
    mov rdx, rdi
    shr rdx, 4                           # rdx = the bin (size / 16)
    mov r9, QWORD PTR [rbx + rdx*8 + GCB_HEADS]
    test r9, r9
    jnz .Lgc_alloc_pop
    lea rcx, [rdx + 1]                   # otherwise the first non-empty list above it
    jmp .Lgc_alloc_next
.Lgc_alloc_big:
    # 2. a big need: its own class first (blocks there may be too small: first fit)
    bsr rdx, rdi
    add rdx, 256                         # rdx = the list of its class
    lea r8, [rbx + rdx*8 + GCB_HEADS]    # r8 = the link that points at the candidate
    mov r9, QWORD PTR [r8]               # r9 = the candidate
.Lgc_alloc_fit:
    test r9, r9
    jz .Lgc_alloc_nofit
    cmp QWORD PTR [r9], rdi
    jae .Lgc_alloc_unlink
    lea r8, [r9 + 16]                    # too small: try the next one (its link is at +16)
    mov r9, QWORD PTR [r8]
    jmp .Lgc_alloc_fit
.Lgc_alloc_unlink:                       # r9 = the block, r8 = the link that points at it
    mov rax, QWORD PTR [r9 + 16]
    mov QWORD PTR [r8], rax
    cmp QWORD PTR [rbx + rdx*8 + GCB_HEADS], 0
    jne .Lgc_alloc_got_free
    mov rax, rdx
    shr rax, 6
    lea rax, [rbx + rax*8 + GCB_LISTMAP] # the bitmap word that holds this list
    mov rcx, QWORD PTR [rax]
    btr rcx, rdx                         # the list is empty now: clear its bit (rdx mod 64)
    mov QWORD PTR [rax], rcx
    jmp .Lgc_alloc_got_free
.Lgc_alloc_nofit:
    lea rcx, [rdx + 1]                   # the first non-empty list above this class
    # 3. the first non-empty list from rcx on: every block on it is big enough
.Lgc_alloc_next:
    cmp rcx, GC_LISTS
    jae .Lgc_alloc_bump
    mov rdx, rcx
    shr rdx, 6                           # rdx = the word of the bitmap that holds list rcx
    and ecx, 63                          # rcx = the bit of list rcx inside that word
    mov r8, -1
    shl r8, cl                           # r8 = that bit and the bits above it
.Lgc_alloc_scan:
    mov rax, QWORD PTR [rbx + rdx*8 + GCB_LISTMAP]
    and rax, r8
    jnz .Lgc_alloc_found
    inc rdx
    cmp rdx, 5
    jae .Lgc_alloc_bump
    mov r8, -1
    jmp .Lgc_alloc_scan
.Lgc_alloc_found:
    bsf rax, rax                         # the lowest non-empty list in that word
    shl rdx, 6
    add rdx, rax                         # rdx = the list
    mov r9, QWORD PTR [rbx + rdx*8 + GCB_HEADS]
.Lgc_alloc_pop:                          # rdx = the list, r9 = its first block: take that block off
    mov rax, QWORD PTR [r9 + 16]
    mov QWORD PTR [rbx + rdx*8 + GCB_HEADS], rax
    test rax, rax
    jnz .Lgc_alloc_got_free
    mov rax, rdx
    shr rax, 6
    lea rax, [rbx + rax*8 + GCB_LISTMAP] # the bitmap word that holds this list
    mov rcx, QWORD PTR [rax]
    btr rcx, rdx                         # the list is empty now: clear its bit (rdx mod 64)
    mov QWORD PTR [rax], rcx
    jmp .Lgc_alloc_got_free
    # 4. fresh space at the top of the field
.Lgc_alloc_bump:
    mov r9, QWORD PTR [rbx + GCB_TOP]    # r9 = the new block
    lea rax, [r9 + rdi]
    cmp rax, QWORD PTR [rbx + GCB_LIMIT]
    ja .Lgc_alloc_full
    mov QWORD PTR [rbx + GCB_TOP], rax
    xor esi, esi                         # rsi = 1 when the payload must be zeroed
    cmp r9, QWORD PTR [rbx + GCB_DIRTY]
    jae .Lgc_alloc_bump_dirty
    mov esi, 1                           # this memory was handed out before: it is not zero
.Lgc_alloc_bump_dirty:
    cmp rax, QWORD PTR [rbx + GCB_DIRTY]
    jbe .Lgc_alloc_bump_start
    mov QWORD PTR [rbx + GCB_DIRTY], rax
.Lgc_alloc_bump_start:
    mov r10, rdi                         # keep the size (r10 is free now)
    mov rdi, r9
    call p_gc_set_start                  # a block starts here
    mov rdi, r10
    jmp .Lgc_alloc_finish
.Lgc_alloc_full:
    # no room at the top: collect once, search the lists again, and only then give up
    test r10, r10
    jnz .Lgc_alloc_oom
    call p_gc_collect
    mov r10d, 1
    jmp .Lgc_alloc_search
    # 5. a free block (r9) was taken off its list: split off the rest when it is big enough
.Lgc_alloc_got_free:
    mov rcx, QWORD PTR [r9]              # rcx = the size of the free block
    mov rax, rcx
    sub rax, rdi                         # rax = what is left over
    cmp rax, GC_MIN_BLOCK
    jb .Lgc_alloc_whole
    mov r10, rdi                         # r10 = the size we hand out
    lea rdi, [r9 + r10]                  # the rest becomes a free block of its own
    mov rsi, rax
    call p_gc_set_start
    call p_gc_list_push                  # rdi = the rest, rsi = its size
    mov rdi, r10
    mov esi, 1                           # the payload of a reused block must be zeroed
    jmp .Lgc_alloc_finish
.Lgc_alloc_whole:
    mov rdi, rcx                         # the whole free block is handed out
    mov esi, 1
.Lgc_alloc_finish:                       # r9 = block, rdi = its size, rsi = 1 to zero, r11 = flags
    mov QWORD PTR [r9], rdi
    mov QWORD PTR [r9 + 8], r11
    add QWORD PTR [rbx + GCB_SINCE], rdi
    test rsi, rsi
    jz .Lgc_alloc_ret
    mov rcx, rdi
    sub rcx, GC_HEADER
    shr rcx, 3                           # the payload, in qwords
    lea rdi, [r9 + GC_HEADER]
    xor eax, eax
    rep stosq
.Lgc_alloc_ret:
    lea rax, [r9 + GC_HEADER]
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdi
    pop rsi
    pop rdx
    pop rcx
    pop rbx
    ret
.Lgc_alloc_oom:
    lea rdi, [rip + p_txt_oom]
    xor esi, esi
    jmp p_fail

# p_gc_set_start(rdi = block): a block starts at rdi, so set its bit in the start bitmap.
# Preserves every register.
    .section .text.p_gc_set_start,"ax",@progbits
p_gc_set_start:
    push rax
    push rcx
    push rdx
    push r8
    mov r8, QWORD PTR [rip + p_gc_ctl]
    mov rax, rdi
    sub rax, QWORD PTR [r8 + GCB_BASE]
    shr rax, 4                           # rax = the granule of the block
    mov rcx, rax
    shr rax, 6                           # rax = the bitmap word that holds that granule
    mov rdx, QWORD PTR [r8 + GCB_BITMAP]
    lea rdx, [rdx + rax*8]
    mov rax, QWORD PTR [rdx]
    bts rax, rcx                         # register form: the bit is rcx modulo 64
    mov QWORD PTR [rdx], rax
    pop r8
    pop rdx
    pop rcx
    pop rax
    ret

# p_gc_clear_start(rdi = address): no block starts at rdi any more. Preserves every register.
    .section .text.p_gc_clear_start,"ax",@progbits
p_gc_clear_start:
    push rax
    push rcx
    push rdx
    push r8
    mov r8, QWORD PTR [rip + p_gc_ctl]
    mov rax, rdi
    sub rax, QWORD PTR [r8 + GCB_BASE]
    shr rax, 4
    mov rcx, rax
    shr rax, 6
    mov rdx, QWORD PTR [r8 + GCB_BITMAP]
    lea rdx, [rdx + rax*8]
    mov rax, QWORD PTR [rdx]
    btr rax, rcx
    mov QWORD PTR [rdx], rax
    pop r8
    pop rdx
    pop rcx
    pop rax
    ret

# p_gc_list_push(rdi = block, rsi = its size): make a free block of that size and put it on
# its free list (its bin when the size is under 4 KiB, else the list of its class). Writes the
# header (size, FREE). Preserves every register.
    .section .text.p_gc_list_push,"ax",@progbits
p_gc_list_push:
    push rax
    push rcx
    push rdx
    push r8
    mov r8, QWORD PTR [rip + p_gc_ctl]
    mov QWORD PTR [rdi], rsi
    mov QWORD PTR [rdi + 8], GC_FREE
    cmp rsi, GC_BIN_LIMIT
    jae .Lgc_push_big
    mov rcx, rsi
    shr rcx, 4                           # rcx = the bin: size / 16
    jmp .Lgc_push_link
.Lgc_push_big:
    bsr rcx, rsi
    add rcx, 256                         # rcx = the list of its class
.Lgc_push_link:
    mov rax, QWORD PTR [r8 + rcx*8 + GCB_HEADS]
    mov QWORD PTR [rdi + 16], rax        # its link points at the old first block
    mov QWORD PTR [r8 + rcx*8 + GCB_HEADS], rdi
    mov rdx, rcx
    shr rdx, 6
    lea rdx, [r8 + rdx*8 + GCB_LISTMAP]  # the bitmap word that holds this list
    mov rax, QWORD PTR [rdx]
    bts rax, rcx                         # the list is not empty now (rcx mod 64)
    mov QWORD PTR [rdx], rax
    pop r8
    pop rdx
    pop rcx
    pop rax
    ret

# ==================================================================================
#  Collecting: mark, then sweep
# ==================================================================================

# p_gc_mark_word(rdi = a word that may point into the field): when it points into a block
# that is not free and not marked yet, mark that block, and (unless it is ATOMIC) push it on
# the mark stack. The byte before the word decides which block: a pointer to a payload start,
# into the middle, or just past the end of a block all count. Preserves every register.
    .section .text.p_gc_mark_word,"ax",@progbits
p_gc_mark_word:
    push rax
    push rcx
    push rdx
    push rsi
    push rdi
    push r8
    push r9
    push r10
    push r11
    mov r8, QWORD PTR [rip + p_gc_ctl]
    mov r10, QWORD PTR [r8 + GCB_BASE]
    cmp rdi, r10
    jbe .Lgc_mw_out                      # not above the start of the field
    cmp rdi, QWORD PTR [r8 + GCB_TOP]
    ja .Lgc_mw_out                       # above the handed-out part of the field
    lea rdx, [rdi - 1]
    sub rdx, r10                         # rdx = the offset of the byte before the word
    shr rdx, 4                           # rdx = its granule
    mov rsi, rdx
    shr rsi, 6                           # rsi = the bitmap word of that granule
    mov rcx, rdx
    and ecx, 63                          # rcx = the bit of that granule inside the word
    mov r9d, 2
    shl r9, cl                           # r9 = 2 << bit ...
    dec r9                               # ... minus 1: the bits 0 through bit (0 when bit = 63)
    mov r11, QWORD PTR [r8 + GCB_BITMAP]
    mov rax, QWORD PTR [r11 + rsi*8]
    and rax, r9                          # the block starts at or below that granule, in this word
.Lgc_mw_find:
    test rax, rax
    jnz .Lgc_mw_found
    test rsi, rsi
    jz .Lgc_mw_out                       # no block starts at or below it (not in a valid field)
    dec rsi
    mov rax, QWORD PTR [r11 + rsi*8]
    jmp .Lgc_mw_find
.Lgc_mw_found:
    bsr rax, rax                         # the highest start bit of that word
    shl rsi, 6
    add rsi, rax                         # rsi = the granule where the block starts
    shl rsi, 4
    add rsi, r10                         # rsi = the block (its header)
    mov rax, QWORD PTR [rsi]
    add rax, rsi                         # rax = the end of the block
    lea r9, [rdi - 1]
    cmp r9, rax
    jae .Lgc_mw_out                      # the byte before the word is past this block
    mov rax, QWORD PTR [rsi + 8]         # rax = the flags
    test al, GC_FREE | GC_MARK
    jnz .Lgc_mw_out                      # free, or already marked: nothing to do
    or al, GC_MARK
    mov QWORD PTR [rsi + 8], rax
    test al, GC_ATOMIC
    jnz .Lgc_mw_out                      # pointer-free: no need to look inside
    mov rax, QWORD PTR [r8 + GCB_MSP]
    mov QWORD PTR [rax], rsi             # push the block on the mark stack
    add rax, 8
    mov QWORD PTR [r8 + GCB_MSP], rax
.Lgc_mw_out:
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdi
    pop rsi
    pop rdx
    pop rcx
    pop rax
    ret

# p_gc_scan(rdi = first word, rsi = end): offers every 8-byte word in [first, end) to
# p_gc_mark_word. Both ends are 8-aligned. Preserves every register.
# A word can only point into the field when base < word <= top. That is one unsigned compare:
# (word - (base + 1)) < (top - base). The field does not move during a collection, so the two
# numbers are worked out once, before the loop.
    .section .text.p_gc_scan,"ax",@progbits
p_gc_scan:
    push rbx
    push r12
    push r13
    push r14
    push r15                             # 5 pushes: aligned for the calls below
    mov r12, rdi
    mov r13, rsi
    mov rbx, QWORD PTR [rip + p_gc_ctl]
    mov r14, QWORD PTR [rbx + GCB_BASE]
    mov r15, QWORD PTR [rbx + GCB_TOP]
    sub r15, r14                         # r15 = the size of the handed-out field
    inc r14                              # r14 = base + 1
.Lgc_scan_loop:
    cmp r12, r13
    jae .Lgc_scan_out
    mov rdi, QWORD PTR [r12]
    mov rax, rdi
    sub rax, r14
    cmp rax, r15
    jae .Lgc_scan_next                   # not inside (base, top]
    call p_gc_mark_word
.Lgc_scan_next:
    add r12, 8
    jmp .Lgc_scan_loop
.Lgc_scan_out:
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# p_gc_drain(): scan the payload of every block on the mark stack, until the stack is empty.
    .section .text.p_gc_drain,"ax",@progbits
p_gc_drain:
    push rbx
    push r12
    push r13
    push r14
    push r15                             # 5 pushes: aligned for the calls below
    mov rbx, QWORD PTR [rip + p_gc_ctl]
    mov r15, QWORD PTR [rbx + GCB_TOP]
    sub r15, QWORD PTR [rbx + GCB_BASE]  # r15 = the size of the handed-out field
.Lgc_drain_pop:
    mov rax, QWORD PTR [rbx + GCB_MSP]
    cmp rax, QWORD PTR [rbx + GCB_MSTACK]
    je .Lgc_drain_out
    sub rax, 8
    mov QWORD PTR [rbx + GCB_MSP], rax
    mov r14, QWORD PTR [rax]             # r14 = a marked block whose payload must be scanned
    lea r12, [r14 + GC_HEADER]           # r12 = the first payload word
    mov r13, QWORD PTR [r14]
    add r13, r14                         # r13 = the end of the block
.Lgc_drain_word:
    cmp r12, r13
    jae .Lgc_drain_pop
    mov rdi, QWORD PTR [r12]
    mov rax, rdi
    sub rax, QWORD PTR [rbx + GCB_BASE]
    dec rax                              # base < word <= top, as one unsigned compare
    cmp rax, r15
    jae .Lgc_drain_next
    call p_gc_mark_word
.Lgc_drain_next:
    add r12, 8
    jmp .Lgc_drain_word
.Lgc_drain_out:
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# p_gc_collect(): a full collection. Preserves every register except rax.
    .section .text.p_gc_collect,"ax",@progbits
    .globl p_gc_collect
p_gc_collect:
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
    push r15                             # every register is on the stack now (15 pushes: aligned)
    mov rdi, rsp                         # root (a): the machine stack, from here up to the top
    mov rsi, QWORD PTR [rip + p_stack_top]
    call p_gc_scan
    lea rdi, [rip + etext]               # root (b): the static data, from etext to _end
    add rdi, 7
    and rdi, -8
    lea rsi, [rip + _end]
    call p_gc_scan
    call p_gc_drain
    call p_gc_sweep
    pop r15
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

# p_gc_sweep(): walk the field block by block. A marked block survives: its mark is cleared
# and it counts as live. Everything else becomes free space, and neighbouring free space
# merges into one run. Each run goes on its free list; a run at the very top gives the top
# back to the field instead. The free lists are rebuilt from scratch.
    .section .text.p_gc_sweep,"ax",@progbits
p_gc_sweep:
    push rbx
    push r12
    push r13
    push r14
    push r15
    push rbp
    sub rsp, 8                           # 6 pushes and 8 more: aligned for the calls below
    mov rbx, QWORD PTR [rip + p_gc_ctl]
    lea rdi, [rbx + GCB_LISTMAP]
    mov ecx, 5
    xor eax, eax
    rep stosq                            # empty the bitmap of non-empty lists
    lea rdi, [rbx + GCB_HEADS]
    mov ecx, GC_LISTS
    rep stosq                            # empty all the free lists
    mov r12, QWORD PTR [rbx + GCB_BASE]  # r12 = the block we look at
    mov r13, QWORD PTR [rbx + GCB_TOP]   # r13 = the end of the field
    xor r14d, r14d                       # r14 = where the open run of free space starts (0: none)
    xor r15d, r15d                       # r15 = the size of that run so far
    xor ebp, ebp                         # rbp = the live bytes
.Lgc_sweep_loop:
    cmp r12, r13
    jae .Lgc_sweep_end
    mov rax, QWORD PTR [r12]             # rax = the size of this block
    mov rdx, QWORD PTR [r12 + 8]         # rdx = its flags
    test dl, GC_MARK
    jnz .Lgc_sweep_live
    # not marked (or already free): this block joins the open run of free space
    test r14, r14
    jz .Lgc_sweep_run_start
    mov rdi, r12                         # only the first block of a run keeps a start bit
    call p_gc_clear_start
    jmp .Lgc_sweep_join
.Lgc_sweep_run_start:
    mov r14, r12
    xor r15d, r15d
.Lgc_sweep_join:
    add r15, rax
    add r12, rax
    jmp .Lgc_sweep_loop
.Lgc_sweep_live:
    and rdx, -2                          # clear the mark: the next collection starts clean
    mov QWORD PTR [r12 + 8], rdx
    add rbp, rax
    add r12, rax
    test r14, r14
    jz .Lgc_sweep_loop
    # the run of free space ends in front of this live block: list it
    mov rdi, r14
    mov rsi, r15
    call p_gc_list_push
    xor r14d, r14d
    jmp .Lgc_sweep_loop
.Lgc_sweep_end:
    test r14, r14
    jz .Lgc_sweep_stats
    # the last run reaches the top of the field: the top moves down to its start
    mov rdi, r14
    call p_gc_clear_start
    mov QWORD PTR [rbx + GCB_TOP], r14
.Lgc_sweep_stats:
    mov QWORD PTR [rbx + GCB_LIVE], rbp
    mov rax, rbp
    mov rcx, GC_MIN_THRESHOLD
    cmp rax, rcx
    cmovb rax, rcx                       # threshold = max(64 MiB, live)
    mov QWORD PTR [rbx + GCB_THRESHOLD], rax
    mov QWORD PTR [rbx + GCB_SINCE], 0
    inc QWORD PTR [rbx + GCB_COLLECTS]
    add rsp, 8
    pop rbp
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    ret

# ==================================================================================
#  The stats line (POTATO_GC_STATS=1). It never allocates: the line is built on the stack.
# ==================================================================================

# p_gc_put_text(rsi = bytes, rdx = length, r12 = where to write): copies the bytes, and moves
# r12 past them.
    .section .text.p_gc_put_text,"ax",@progbits
p_gc_put_text:
    mov rcx, rdx
    mov rdi, r12
    rep movsb
    mov r12, rdi
    ret

# p_gc_put_num(rsi = value, r12 = where to write, r13 = the end of the scratch digits): writes
# the decimal digits of the value at r12, and moves r12 past them.
    .section .text.p_gc_put_num,"ax",@progbits
p_gc_put_num:
    mov rdi, r13
    call p_fmt_u64                       # rax = the first digit; the digits are [rax, r13)
    mov rsi, rax
    mov rcx, r13
    sub rcx, rax
    mov rdi, r12
    rep movsb
    mov r12, rdi
    ret

# p_gc_report(): with POTATO_GC_STATS=1, one line on stderr:
#   🥔 gc: <collections> collections, <live> KB live, <used> KB of field used
    .section .text.p_gc_report,"ax",@progbits
    .globl p_gc_report
p_gc_report:
    cmp QWORD PTR [rip + p_gc_stats], 0
    je .Lgc_report_out
    push rbx
    push r12
    push r13
    push r14
    push r15                             # 5 pushes: aligned
    sub rsp, 208                         # the line is built here (the digits go at its end)
    mov r12, rsp                         # r12 = where the next byte of the line goes
    lea r13, [rsp + 208]                 # r13 = the end of the buffer
    mov rbx, QWORD PTR [rip + p_gc_ctl]
    xor r14d, r14d                       # the numbers stay 0 when there is no field at all
    xor r15d, r15d
    test rbx, rbx
    jz .Lgc_report_text
    mov r14, QWORD PTR [rbx + GCB_COLLECTS]
    mov r15, QWORD PTR [rbx + GCB_LIVE]
    shr r15, 10                          # live, in KB
.Lgc_report_text:
    lea rsi, [rip + p_gc_t_head]
    mov edx, 9
    call p_gc_put_text
    mov rsi, r14
    call p_gc_put_num
    lea rsi, [rip + p_gc_t_coll]
    mov edx, 14
    call p_gc_put_text
    mov rsi, r15
    call p_gc_put_num
    lea rsi, [rip + p_gc_t_live]
    mov edx, 10
    call p_gc_put_text
    xor esi, esi
    test rbx, rbx
    jz .Lgc_report_used
    mov rsi, QWORD PTR [rbx + GCB_TOP]
    sub rsi, QWORD PTR [rbx + GCB_BASE]
    shr rsi, 10                          # used, in KB
.Lgc_report_used:
    call p_gc_put_num
    lea rsi, [rip + p_gc_t_used]
    mov edx, 18
    call p_gc_put_text
    mov edi, 2                           # stderr
    mov rsi, rsp
    mov rdx, r12
    sub rdx, rsp
    call p_write_all
    add rsp, 208
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
.Lgc_report_out:
    ret

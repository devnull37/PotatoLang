# The PotatoLang x86-64 runtime: ABI and module contract

`potato bake prog.ptl --to asm` writes ONE GNU assembler file (`prog.s`, Intel syntax) that
contains the whole runtime (the `rt_*.s` files in this folder, concatenated in a fixed order)
followed by the code generated for the program (`src/backends/asm.rs`). It assembles and links
with plain binutils and needs no libc, no runtime library, nothing:

```
as prog.s -o prog.o && ld -z noseparate-code --gc-sections -s -e _start prog.o -o prog && ./prog
```

Target: Linux, x86-64, System V. Only the baseline x86-64 instruction set: integer ops, SSE2,
x87 and `cmov`. **Do not use** SSE3+/SSE4 (`roundsd`), AVX, BMI, `lzcnt`, `tzcnt`, `popcnt`
(use `bsr`/`bsf`). Talk to the kernel with `syscall` only.

The interpreter (`src/interp.rs`, `src/value.rs`) is the source of truth. A baked program must
print exactly what `potato run` prints (stdout and exit code), and its runtime error messages
must match the baked JavaScript prelude (`src/backends/prelude.js`) word for word.

## 1. File order and assembly rules

Concatenation order: `rt_core.s`, `rt_gc.s`, `rt_float.s`, `rt_ops.s`, `rt_text.s`,
`rt_list.s`, `rt_misc.s`, then the generated program. It is one assembly unit, so:

- Every label is visible everywhere. **Never define a label twice.** Name every global with the
  prefixes below, and local labels as `.L<function>_<what>` (or numeric labels `1:` / `1b` / `1f`
  inside one function).
- `.intel_syntax noprefix` is set once at the top of `rt_core.s`. Write memory operands as
  `QWORD PTR [rip + sym]`, `BYTE PTR [rdi + rcx]`, etc.
- Put **every function in its own section** so `ld --gc-sections` drops unused code:
  ```
      .section .text.bi_upper,"ax",@progbits
      .globl bi_upper
  bi_upper:
  ```
  Put constant data in `.section .rodata.<name>,"a",@progbits` and mutable data in
  `.section .bss.<name>,"aw",@nobits` (or `.data.<name>`). Use `.balign 8` before objects.
- Constant texts: use the `TEXTLIT name, "string"` macro from `rt_core.s`. It makes a real text
  object (see below) in its own rodata section. Escapes: `\"`, `\\`, `\n`, `\t`, octal `\ooo`.
  The potato emoji is `\360\237\245\224`.
- Comment your code well (users read the baked output: make it a fun, readable tour of
  hand-rolled assembly). One header comment per function: what it does, inputs, outputs.

Symbol prefixes: `p_` runtime functions/data, `bi_` built-in functions, `sb_` string builder,
`big_` bignums (float module), `.L` local labels. The generated program uses `potato_main`,
`pf_<n>` (user functions), `p_globals`, and `.Lc<n>`/`.Lt<n>`... local labels.

## 2. Calling convention

System V AMD64, with no exceptions:

- Integer args in `rdi, rsi, rdx, rcx, r8, r9` (then the stack). Return in `rax` (and `rdx`).
- Callee-saved: `rbx, rbp, r12, r13, r14, r15` (save/restore them if you use them).
  Everything else (`rax rcx rdx rsi rdi r8-r11`, all `xmm`, the x87 stack) may be clobbered.
  Leave the x87 stack empty and the x87 control word unchanged when you return.
- `rsp` is 16-byte aligned at every `call` (so `rsp % 16 == 8` on function entry).
- Direction flag is clear. No red-zone use is needed.

## 3. Values

A value is 16 bytes: a **tag** (u64) and a **payload** (u64). In memory: tag at +0, payload at
+8. In registers: a pair. A function that takes one value takes it in `(rdi, rsi)`; two values in
`(rdi, rsi)` and `(rdx, rcx)`; a third in `(r8, r9)`. A value is returned in `(rax, rdx)`.

| tag | `.equ` | type | payload |
|---|---|---|---|
| 0 | `TAG_NOTHING` | nothing | 0 |
| 1 | `TAG_INT` | int | signed 64-bit integer |
| 2 | `TAG_FLOAT` | float | IEEE-754 double bits (always finite) |
| 3 | `TAG_TEXT` | text | pointer to a text object |
| 4 | `TAG_TRUTH` | truth | 0 = false, 1 = true |
| 5 | `TAG_LIST` | list | pointer to a list object |

Zeroed memory is `nothing`. Tag 6 (`TAG_UNSET`) is never a value: the baker puts it in every
global and local variable before its `let`/`var` runs, and the generated code checks for it when it
reads a variable (`p_used_before`, `p_undef`) or changes a global (`p_no_var_to_change`), so a
baked program reports these mistakes exactly like the interpreter.

**Text object** (immutable once made, 8-aligned): `[+0] u64 byte length`, `[+8] the UTF-8
bytes` (`.equ TEXT_LEN, 0` / `TEXT_BYTES, 8`). Text is always valid UTF-8. Characters are
Unicode scalar values (like Rust `chars()`); "length" and positions count characters, not
bytes. Byte-wise comparison of UTF-8 equals code-point order, so text `<` is `memcmp` then length.

**List object** (mutable, shared by reference, 8-aligned): `[+0] u64 len`, `[+8] u64 cap`,
`[+16] u64 items` = pointer to `cap` 16-byte values (`.equ LIST_LEN, 0` / `LIST_CAP, 8` /
`LIST_ITEMS, 16`). Growing a list allocates a bigger items array and updates `items`/`cap`;
the list object itself never moves.

**Memory:** `rt_gc.s` owns the heap: a conservative mark-and-sweep garbage collector.
`p_alloc(rdi = bytes)` returns zeroed, 16-byte aligned memory that the collector scans for
pointers; `p_alloc_atomic(rdi = bytes)` returns memory that is never scanned (text bytes and
other pointer-free buffers). Both preserve **every** register except `rax`. Rules for runtime
code, so the collector never frees something that is still in use:

- While you call anything that can allocate, keep a pointer to (or into, or just past the end
  of) every live heap object somewhere the collector looks: a general-purpose register, the
  machine stack, or static data (`.data`/`.bss`). Never keep the only reference in an `xmm`
  register, or only as an offset.
- The collector finds roots in all general-purpose registers (at the moment of the call), the
  whole stack up to `p_stack_top`, and every writable static section. Interior pointers count.
- `POTATO_GC_STRESS=n` makes it collect every n allocations (n = 1 is a great torture test);
  `POTATO_GC_STATS=1` prints a short report to stderr when the program ends.

## 4. Errors

Runtime errors print to stderr, exactly like the JS prelude, then exit with code 1:

```
🥔 Potato problem on line <p_line> (while running)
   <message>
   = hint: <hint>            (only when there is a hint)
```

`p_line` is set at the start of every statement. Two places set it again: before each
`elif` condition (it is written on a line of its own), and before every check of a
`while` condition (the check runs again after each pass, so its errors name the `while` line,
not the last line of the body). After a user call, the generated code restores the line of the
statement it is in.

Call `p_fail(rdi = message text object, rsi = hint text object or 0)`. It flushes stdout, prints,
and never returns. Build messages with the string builder (`sb_*`), e.g. for
`"I can't add " + desc(a) + " and " + desc(b) + "."`:

```
    call sb_new            ; rax = builder
    mov rbx, rax
    mov rdi, rbx
    lea rsi, [rip + p_txt_cant_add]   ; TEXTLIT p_txt_cant_add, "I can't add "
    call sb_text
    mov rdi, rbx
    mov rsi, <tag a>
    mov rdx, <payload a>
    call sb_desc
    ...
    mov rdi, rbx
    call sb_finish         ; rax = text object
    mov rdi, rax
    xor esi, esi
    call p_fail
```

The exact message texts are in `src/interp.rs` (`oops(...)`) and `src/backends/prelude.js`
(`p_fail(...)`). Copy them byte for byte, including the hint texts.

## 5. Runtime functions by module

`→` shows the return. "value" means a `(rax, rdx)` pair. "text" means a text object pointer.
Functions marked **noreturn** call `p_fail` or exit.

### rt_core.s (written by the orchestrator; use, do not edit)

| Function | Contract |
|---|---|
| `_start` | entry point: init, move to a 512 MB stack (mmap, MAP_NORESERVE; the kernel's 8 MB stack otherwise), `call potato_main`, `p_exit_ok`. The recursive runtime routines (equality and printing of deeply nested lists) need that room: the interpreter runs on a 512 MB thread too. `p_stack_top` is the top of the stack in use. |
| `p_line`, `p_depth` | `.bss` qwords: current source line, current call depth |
| `p_alloc(rdi=bytes)` / `p_alloc_atomic` | (in rt_gc.s) → `rax` zeroed, 16-aligned memory; see "Memory" above. Fails "The potato field ran out of memory." |
| `p_text_new(rdi=len)` | → text object with `len` set and zeroed bytes to fill |
| `p_text_from(rdi=ptr, rsi=len)` | → new text object copying the bytes |
| `p_out_bytes(rdi=ptr, rsi=len)` | append to the stdout buffer |
| `p_out_text(rdi=text)` | append a text object to stdout |
| `p_out_flush()` | flush stdout |
| `p_fail(rdi=msg text, rsi=hint text or 0)` | **noreturn**, see section 4 |
| `p_too_big()` | **noreturn** "That number got too big for a potato." + its hint |
| `p_fail_wants(rdi=func name text, rsi=kind text, rdx=tag, rcx=payload)` | **noreturn** `'<name>' wants <kind>, but got <desc>.` Kind texts provided: `p_txt_k_text` ("text"), `p_txt_k_list` ("a list"), `p_txt_k_int` ("a whole number"), `p_txt_k_number` ("a number") |
| `p_exit_ok()` / `p_exit_now(rdi=code)` | **noreturn**: flush stdout, `exit_group` |
| `p_enter(rdi=func name text)` | call-depth guard (`p_depth`+1, fails after 3000) |
| `p_undef(rdi=name text, rsi=hint text or 0)` | **noreturn** "There is no variable called '<name>'." (default hint: make it first) |
| `sb_new()` | → builder pointer (struct: `[+0] len`, `[+8] cap`, `[+16] obj`) |
| `sb_byte(rdi=sb, esi=byte)` | append one byte |
| `sb_bytes(rdi=sb, rsi=ptr, rdx=len)` | append bytes |
| `sb_text(rdi=sb, rsi=text)` | append a text object |
| `sb_int(rdi=sb, rsi=i64)` | append a decimal integer |
| `sb_value(rdi=sb, rsi=tag, rdx=payload)` | append Display text of a value (lists recurse with `sb_repr` for items: `[1, "two", [3]]`) |
| `sb_repr(rdi=sb, rsi=tag, rdx=payload)` | like `sb_value`, but text gets double quotes (no escaping) |
| `sb_desc(rdi=sb, rsi=tag, rdx=payload)` | append the error description: `the number 5`, `the text "<first 30 chars>"`, `true`, `a list of 3 items`, `nothing` |
| `sb_finish(rdi=sb)` | → text object (the builder is dead afterwards) |
| `p_to_text(rdi=tag, rsi=payload)` | → text object (Display form; text values return themselves) |
| `p_cat(rdi=values ptr, rsi=n)` | → text value: Display forms joined (interpolation) |
| `p_print(rdi=values ptr, rsi=n, edx=style)` | `say`: join with spaces; style 0 normal + `\n`, 1 yell (upper) + `\n`, 2 whisper (lower) + `\n`, 3 no newline |
| `p_list_new(rdi=cap)` | → empty list object |
| `p_list_push(rdi=list, rsi=tag, rdx=payload)` | append (grows ×2) |
| `p_list_from(rdi=values ptr, rsi=n)` | → list value (copies the n values) |
| `p_list_copy(rdi=list)` | → new list object with the same items (shallow) |
| `p_values_equal(rdi,rsi, rdx,rcx)` | → `eax` 0/1, `values_equal` from value.rs (2 == 2.0, deep lists) |
| `p_truth(rdi,rsi)` | → `eax` 0/1, fails "This needs to be true or false, but it was X." + hint |
| `p_not(rdi,rsi)` | → truth value |
| `p_want_count_int(rdi,rsi)` | → `rax` i64, fails `'for' wants a whole number, but got X.` |
| `p_repeat_count(rdi,rsi)` | → `rax` i64, fails `'repeat' needs a whole number of times, not X.` |
| `p_count_zero()` | **noreturn** "Counting by 0 would never get anywhere." |
| `p_items(rdi,rsi)` | → `rax` NEW list object to loop over (copy of a list, or the characters of a text); fails `'for' needs a list or text, not X.` |
| `p_utf8_decode(rdi=ptr, rsi=bytes left)` | → `eax` code point, `edx` its byte length (1..4) |
| `p_utf8_count(rdi=ptr, rsi=len)` | → `rax` number of characters |
| `p_utf8_offset(rdi=ptr, rsi=len, rdx=char index)` | → `rax` byte offset of that character (`len` if index == count) |
| `p_is_white(edi=code point)` | → `eax` 0/1, Unicode White_Space (Rust `char::is_whitespace`) |
| `p_trim_bounds(rdi=ptr, rsi=len)` | → `rax` start, `rdx` end byte offsets after trimming White_Space on both ends |
| `p_text_find(rdi=hay text, rsi=needle text, rdx=start byte)` | → `rax` byte offset of the first match at or after start, or -1 (empty needle matches at start) |
| `p_text_eq(rdi=text, rsi=text)` | → `eax` 0/1 |
| `p_text_cmp(rdi=text, rsi=text)` | → `eax` -1/0/1 (byte order, then length) |
| `p_rng_next()` | → `eax` next xorshift32 output (value.rs `Rng`) |
| `p_rng_range(rdi=a, rsi=b)` | → `rax` int from a to b inclusive (a ≤ b), exactly `Rng::range` |
| `p_rng_float()` | → `rax` double bits in [0, 1) = `next_u32 / 2^32` |
| `p_now_ms()` | → `rax` milliseconds since 1970 (CLOCK_REALTIME) |
| `p_no_sleep` | `.bss` byte: 1 when `POTATO_NO_SLEEP=1` |
| texts | `p_txt_clear` (ESC[2J ESC[H), `p_txt_true`, `p_txt_false`, `p_txt_nothing`, `p_txt_empty` |

### rt_float.s — numbers ↔ text, powers

| Function | Contract |
|---|---|
| `sb_float(rdi=sb, rsi=double bits)` | append `format_float` from value.rs EXACTLY: exponent form `1e+16`, `1.5e-7` when `abs >= 1e16` or `0 < abs < 1e-4`; integral values as `<int>.0` (incl. `-0.0`); otherwise the shortest round-trip decimal (Rust `{}`), e.g. `0.1`, `123456789.125`, `0.30000000000000004`. Shortest digits = Steele-White/Dragon4 shortest mode with bignums, identical to Rust's `flt2dec` (see the float spec in the module task). |
| `p_parse_number(rdi=ptr, rsi=len)` | → value: `parse_number` from interp.rs EXACTLY (trim White_Space; int if `[+-]?digits` and fits i64 — overflow gives "not a number"; else float grammar `[+-]? (digits[.digits?] \| .digits) ([eE][+-]?digits)?` correctly rounded like Rust's `str::parse::<f64>`, must be finite). Not a number → tag 0 with payload **1** (so it differs from a real `nothing`, which cannot happen here anyway). |
| `p_powf(rdi=a bits, rsi=b bits)` | → `rax` double bits of `a.powf(b)` (glibc `pow` semantics; may be NaN/±inf, the caller checks) |
| `p_fmodf(rdi=a bits, rsi=b bits)` | → `rax` double bits of Rust `a % b` (exact fmod, sign of a) |

### rt_ops.s — operators (all take/return values, see interp.rs `op_*`)

`p_add p_sub p_mul p_div p_mod p_pow` (a, b) → value. `p_neg(a)` → value.
`p_eq p_ne p_lt p_gt p_le p_ge p_in p_not_in` (a, b) → truth value.
`p_index(container, index)` → value. `p_set_index(container, index, value in r8/r9)` → nothing.
`p_add_to(current, v)` → value (`add_to`: a list gets `v` pushed and is returned; otherwise `op_add`).
`p_remove_from(current, v)` → nothing. `p_order(a, b, r8 = op symbol text)` → `eax` -1/0/1
(`op_cmp` ordering for int/int, numbers, text/text; else fails `I can't compare X with Y using 'op'.`).

### rt_text.s — text built-ins and helpers

Every built-in has the same ABI: `bi_<name>(rdi = pointer to args (n × 16-byte values), rsi = n,
rdx = the name it was called by, as a text object)` → value. Arity is already checked by the
parser. The name matters for aliases in error messages (`len`/`length`, `mash`/`join`,
`chips`/`chars`, `round`/`floor`/`ceil`...).

`bi_length bi_upper bi_lower bi_trim bi_peel bi_split bi_join bi_contains
bi_replace bi_starts_with bi_ends_with bi_chars bi_index_of bi_slice bi_reverse`
(aliases share one symbol: the code generator calls `len` → `bi_length`, `mash` → `bi_join`,
`chips` → `bi_chars`, and passes the alias name in `rdx` for error messages)
plus helpers `p_text_upper(rdi=text)` → text, `p_text_lower(rdi=text)` → text (Rust
`to_uppercase`/`to_lowercase`; ASCII fast path, other characters through the tables
`p_upper_table` / `p_lower_table` that the baker generates, see section 6),
`p_text_chars(rdi=text)` → list object of one-character texts.

### rt_list.s — list built-ins

`bi_range bi_sort bi_copy bi_pop bi_pick bi_shuffle bi_sum bi_min bi_max` (same built-in ABI).
`bi_range` takes 2 or 3 arguments (a, b, step = 1) and leaves out b, like `for i in a..b`.

### rt_misc.s — numbers, chance, input/output

`bi_number bi_int bi_float bi_text bi_round bi_floor bi_ceil bi_abs bi_sqrt bi_random bi_time
bi_type_of bi_potato bi_potato_fact bi_spud bi_ask bi_ask_num` (built-in ABI) and:
`p_input(edi=kind 0 int/1 float/2 text/3 number, rsi=prompt tag, rdx=prompt payload, rcx=variable name text)` → value
(`ask()` is kind 2 and `ask_num()` kind 3; 2.0 programs never use kinds 0 and 1),
`p_sleep(rdi=tag, rsi=payload, rdx=ms per unit; the 2.0 baker always passes 1)`, `p_exit(rdi=tag, rsi=payload)` **noreturn**.

## 6. Data the baker generates (available to the runtime)

| Symbol | Shape |
|---|---|
| `p_globals` | `.bss`, 16 bytes per global variable |
| `p_varieties` / `p_facts` | `.quad count` then `count` × `.quad <text object>` |
| `p_spud_art` | text object (the `draw potato` art) |
| `p_upper_table` / `p_lower_table` | `.quad count` then `count` entries of 8 bytes, sorted by code point: `.long cp, map`. If `map < 0x110000` it is the single replacement code point. Otherwise `map - 0x110000` is an index into `p_upper_multi` / `p_lower_multi` (`.quad count`, then `.quad <text object>` each) for multi-character results such as `ß` → `SS`. Empty (`count` 0) when the program never changes case. ASCII letters are in the tables too, but use a fast path. |

## 7. Generated code shape (for reference)

```
potato_main:                    # the top level of the program
    push rbp
    mov rbp, rsp
    sub rsp, 32                 # hidden loop slots
    # line 3: say "Hi {name}"
    mov QWORD PTR [rip + p_line], 3
    sub rsp, 16                 # 1 argument
    ...evaluate into (rax, rdx)...
    mov QWORD PTR [rsp], rax
    mov QWORD PTR [rsp + 8], rdx
    mov rdi, rsp
    mov esi, 1
    xor edx, edx
    call p_print
    add rsp, 16
```

Binary operators evaluate the left side, `push rdx; push rax`, evaluate the right side, move it to
`(rdx, rcx)`, `pop rdi; pop rsi`, and `call p_add`. User functions get a pointer to their
arguments in `rdi` and return a value in `(rax, rdx)`.

## 8. Testing

- `python3 scripts/asm-check.py [--only rt_x] [--rt DIR] prog.ptl...`: bake, assemble, link and
  run each program; compare stdout, exit code and error message/hint with the interpreter.
- `cargo test --release --test asm`: every program in `tests/asm/**` (by module, plus `fuzz/`
  regressions and `gc/` torture tests), `tests/parity` and `examples/`. `heavy_*.ptl` need
  hundreds of MB and only run with `POTATO_HEAVY_TESTS=1`.
- `cargo test --release --test asm_float`: the float harness (`tests/asm/float_harness.s`)
  against Rust's own formatting and parsing on about a million cases.
- `cargo test --release --test asm_gc`: programs under `POTATO_GC_STRESS=1` and memory limits.
- `python3 scripts/fuzz-asm.py --seed S --count N --out DIR`: random programs, differential.
- `cargo run --release --example asm_harness file.s`: runtime + your hand-written `potato_main`
  + default data, ready for `as` and `ld` (handy for unit-testing one routine).
- `POTATO_ASM_RUNTIME_DIR=dir` makes `potato bake` read the `rt_*.s` files from `dir`.

## 9. Yukon extension (P9)

`bake_source(source, file)` checks Yukon HIR and calls `bake_yukon(program, file, source)`.
The legacy `bake(legacy_ast, ...)` entry retains the contracts above. Yukon adds
`rt_yukon.s` after the legacy modules and redirects selected helper definitions to the
Yukon implementations. It still emits one GNU assembly unit and links with `as`/`ld`,
using baseline x86-64 instructions and Linux syscalls exclusively.

R3 (`interp::yukon`, `ptl_rt`) is the Yukon semantic oracle. Yukon values retain the
16-byte tag/payload representation. Tags 0–5 now mean None, int, float, str, bool, list;
explicit positive/negative infinity is legal and scalar NaN is rejected. Tag 6 remains
internal. The additional tags are:

| Tag | Kind | Payload |
| --- | --- | --- |
| 7 | tuple | list-shaped immutable descriptor |
| 8 | dict | list-shaped alternating key/value entries, in insertion order |
| 9 | set | list-shaped unique entries |
| 10 | record | list descriptor, followed by its type-name text pointer at +24 |
| 11 | function | descriptor: code address, parameter count, capture count, capture-array pointer |
| 12 | slice | list descriptor containing start, stop, step as optional values |

Dictionary keys and set entries compare using Yukon structural equality. The current
index is linear; replacing it with a hash index can preserve this descriptor layout.
A function receives its argument-value array in `rdi`, argument count in `rsi`, and its
closure descriptor in `rdx`. Captures are snapshots, held in scanned GC storage.
Closed integer recursion may have an unboxed body behind an argument-tag guard;
other argument kinds execute the tagged body. Checked arithmetic and the call-depth
guard remain active in both bodies.

Collections use value semantics. Heap-header flag `GC_SHARED = 8` marks a collection
that another value can observe. `p_y_share` sets it on assignment/capture; `p_y_unique`
copies a shared descriptor/items array and marks its collection children shared.
Generated mutation code makes each ancestor along the selected path unique before
writing. Sharing is conservative and may cause an extra copy after an observer dies.
The collector preserves the flag when clearing its mark bit.

Empty and scalar-only collection item arrays have `GC_ATOMIC` set. Pointer insertion
clears that flag before the next allocation; growth and copies preserve the distinction.
Descriptors, closure captures, and arrays containing pointers are scanned. Registers,
stack values, static values, and interior pointers retain the legacy rooting contract.
`POTATO_GC_STATS=1` adds `gc max pause ns: N`, measured around complete collections
with `CLOCK_MONOTONIC`; normal stdout is unchanged. A 256 MiB numeric-list fixture is
provided by `[0] * 16777216` followed by another allocation to trigger collection.

`p_y_site` points to a read-only source-site record `[at text, src text, sym text, line]`.
Potentially failing operations select their site; successful scalar fast paths avoid
metadata writes. Runtime faults flush stdout, emit a `ptl.diag/2` JSON object to stderr,
and exit 1. Faults contain `code`, `sev`, `msg`, source context, and `fixes`.
The initial fault implementation does not yet emit R3 stack/local-value evidence.
Unsupported lowering returns I799 at compile time rather than emitting a successful
program with omitted work.

Formatting uses exact binary64 significand scaling and ties-to-even decimal rounding.
Python string repr uses the same 714 nonprintable Unicode ranges as `ptl_rt::fmt`
(CPython 3.13), including C/Z categories and private/unassigned scalars. JSON quoting
has its own escape mode. F-string `!s`, `!r`, and `!a` conversions produce text before
width/precision processing; `!a` escapes non-ASCII scalars with `\x`, `\u`, or `\U`.
Fixed formatting supports up to 1100 fractional digits; scientific/general formatting
supports up to 750 significant digits. The legacy shortest-roundtrip routine supplies
ordinary float repr, with Python exponent zero-padding. Float `**` uses the standalone
`p_powf` routine; the existing documented one-ULP power difference remains applicable.
Three-argument integer `pow` uses unsigned 128-bit multiplication/reduction and modular
Euclid for negative exponents. It handles signed moduli, including `i64::MIN`, without
overflowing intermediate products, and rejects zero/noninvertible moduli with R213.

Integration: the coordinating CLI must call `backends::asm::dispatch(&args)` before
its legacy bake parser. `cargo run --release --example yukon_asm -- bake FILE --to asm
--run` exercises the owned adapter independently while that hook is being integrated.
`cargo test --release --test yukon_asm` compares native execution with R3, including
numeric boundaries, containers, callbacks, formatting, source codes, and GC stress.
The complete R5 corpus and the pointer-heavy 256 MiB GC gate remain acceptance checks;
passing the focused tests or the numeric GC fixture does not establish full P9 parity.

Verification on 2026-10-09 used sequential low-priority runs (`nice -n 10`), two Cargo
jobs, and two test/corpus workers. The full release suite passed before the final
numeric/repr additions; the final packaged `yukon_asm` target passed all 20 tests.
The emitted fib executable has no ELF dynamic section and links with GNU `as`/`ld`.

| P9 acceptance check | Observed result | Status |
| --- | --- | --- |
| Full R5 corpus vs R3 | 412 pass, 104 fail, 1 pending / 517 (79.7%) | Not met |
| fib(32), best of seven | 46.958 ms; samples 48.730, 75.431, 79.477, 50.841, 68.303, 71.382, 46.958 ms | Met |
| GC maximum pause, 256 MiB numeric list | 3.309 ms, 262144 KiB live | Numeric fixture only |
| GC maximum pause, 256 MiB text-pointer list | 104.784 ms, 262144 KiB live | Not met |

The two GC fixtures are `let xs = [0] * 16777216` and
`let xs = ["x"] * 16777216`, each followed by `let ys = [1, 2]` and
`print(len(xs), len(ys))`, with `POTATO_GC_STATS=1`. Timings are wall-clock measurements
on the shared VPS; the collector reports complete collection pauses, not slices.

Seventeen corpus failures also occur in the independent checker row; the remaining
87 are explicit I799 rejections. Missing corpus paths include JSON/files, sibling
modules, random/time, additional text methods, and tensors/autodiff/training. Full R3
diagnostic messages, hints, operand/stack/local-value evidence, some dynamic type
guards, arbitrary Unicode format fills, and the general GC pause target remain open.
The main CLI dispatch hook above is outside P9 ownership and still needs integration.
P9 is not complete.

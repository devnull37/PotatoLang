# ptl2 "Yukon": the design

Status: **decided** (2026-10-09). This file replaces `DESIGN-2.0.md` wherever the two differ. `SPEC.md`
describes phase 1 and stays as it is until work package F1 rewrites it from section 2 of this file.

Inputs: `DESIGN-2.0.md`, `SPEC.md`, and every note in `docs/research/` (agents-correctness, tokens-and-syntax,
agent-tooling, learning-new-language, bug-patterns, ml-languages, speed-and-ml, performance-roadmap,
semantics-for-speed, bench-run1-sonnet). Citations like `[AC E16]` point into those notes:
AC = agents-correctness, TS = tokens-and-syntax, AT = agent-tooling, LN = learning-new-language,
BP = bug-patterns, ML = ml-languages, SM = speed-and-ml, PR = performance-roadmap, SS = semantics-for-speed,
B1 = bench-run1-sonnet.

Goal: the best language for AI agents, fast as hell, good for ML. Human readability is not a goal.
Breaking changes are allowed. Spud, `draw potato` and potato facts stay.

## 0. Yukon in one sentence

**Yukon is Python 3's expression and library surface, with `end`-closed blocks, `let`/`var`
declarations, value semantics, inferred static types and shape-typed tensors. Every Python spelling
Yukon accepts means exactly what it means in Python. Every other Python spelling is a check error with
a machine fix.**

Why this shape: the first agent run on phase-1 ptl (Sonnet 5.5, 50 tasks) gave **72% first-try pass vs
100% for Python**, 12 of 14 first-try failures were compile errors, and first-try programs were **2.2x
longer** because maps and helpers were missing [B1]. The evidence says the gap closes by removing
unfamiliarity, not by adding cleverness [AC R3–R5, LN §1].

```ptl
type Stat(word: str, count: int)

fn top_words(text: str, k: int) -> list[Stat]
    var counts = {}
    for w in text.lower().split()
        counts[w] = counts.get(w, 0) + 1
    end
    let stats = [Stat(w, c) for w, c in counts.items()]
    return sorted(stats, key=lambda s: (-s.count, s.word))[:k]
end

for s in top_words(read_all(), 3)
    print(f"{s.word:<10} {s.count:>4}")
end

test "top words"
    assert top_words("b a b c b a", 2) == [Stat("b", 3), Stat("a", 2)]
end
```

---

## 1. Decisions

### 1.1 The top 15

| # | Decision | Evidence (one line) |
|---|---|---|
| 1 | **Same look ⇒ same meaning.** Any Python spelling Yukon accepts has Python's meaning (numbers, slicing, `print`, `sorted`, f-strings, comprehensions, repr). Where Yukon differs, the spelling differs or the checker stops it. | Swapped meanings of familiar tokens: o3-mini 100% → 41%, DS-Llama-70B 88% → 2% [AC E16]; "Python with 1-based indexing" is consistently worse [LN 9]. |
| 2 | **Desire paths.** The parser accepts known foreign forms that have one meaning (`def`, trailing `:`, `'x'`, `math.` prefix, `import math`), warns (W51x) with a machine fix, and `fmt` prints the one canonical form. Ambiguous foreign forms are errors with a fix. | ~83% of direct Cangjie failures are foreign syntax [LN 1]; RustAssistant fixes ~74% of compile errors from diagnostics [AC E9]. |
| 3 | **Blocks close with `end` and indentation must agree with `end`.** 4 spaces, never tabs. No one-line block forms. | Mutation test: indent-only 9% silent meaning changes, `end`-only 10%, both checked **0%** [TS §2.3]; indent width is token-free [TS §2.2]. |
| 4 | **Python numerics.** `/` true division, `//` floor division, `%` floor modulo, `**` power, `^` xor, `round` half-to-even. `int` is i64 and overflow is an error. Scalar NaN is always an error. | Int `/` and `%` sign are the top silent traps in the spec audit [AC §2, LN rule 2]; checked overflow costs ~3.5% geomean when lowered late [SS §3]. |
| 5 | **Python's library names.** Python builtins plus `math`, `random`, `json`, `time` by Python names (no import needed), Python str/list/dict/set methods, dict/set/tuple types, f-strings, slices, comprehensions, `lambda`. | Undefined identifiers are the top static error class [AC E1]; once syntax is fixed, API errors become 35–42% of failures [LN 1]; missing maps made ptl programs 2.2x longer [B1]. |
| 6 | **Value semantics with copy-on-write.** Assignment copies. `let` is deeply immutable. Parameters are immutable. No references, no object identity. | Unique mutation gives Fortran-class no-alias facts (+12% to +35% on SPEC kernels) without a borrow checker [SS §5]; it also makes Python's aliasing reflex a loud error (E107), not a silent one. |
| 7 | **Static types inferred over the whole program; annotations optional.** "Untyped" never means "unchecked". A function whose types resolve to concrete types compiles unboxed. | 94% of LLM TypeScript compile errors are type errors [AC E5]; annotations barely change pass@1 [AC E1]; boxed vs primitive arrays ~10x [SS §11]. |
| 8 | **Faults abort with one JSON diagnostic. No `try`/`except`, no `Result`.** Expected absence is `T \| None` (narrowed by the checker) or a sentinel (`find` → -1). `fail(msg)` aborts on purpose. | `Result` on every call is ~4–5x slower on the happy path than abort-style errors [SS §7]; models drop error checks; no unwinding keeps `noalias` legal [SS §5]. |
| 9 | **Every diagnostic is one root cause with expected/found, quoted source, the enclosing symbol and compiler-verified fixes.** Default text output is one line per problem; `--json` is compact. | Compiler messages lift repair 34% → 62.5% [AC E11]; mixed-error messages are hard [AC E10]; a one-line diagnostic is 31 tokens vs 95 for long JSON [TS §3.10]. |
| 10 | **Edits by symbol, guarded.** `outline`/`show`/`edit` address `fn`/`test`/`type` by name with a content hash; an edit that does not parse is rejected and nothing is written. `potato fix` applies machine fixes. | 23.4% of unresolved SWE-agent runs are cascading failed edits [AT 1.1]; symbol-level edits +1.2–5.0 pp and 12–38% fewer tokens [AT 1.3]. |
| 11 | **`potato spec` is ≤ 2,500 tokens, mostly tested code examples, with a "not Python" table.** Every code block in it runs in CI. | A 2.1k-token syntax sheet took GPT-5 on Cangjie 4.8% → 50.4% [LN 1]; snippets +24 pp, rules alone 16.5% [LN 3]. |
| 12 | **Tiers: register bytecode VM + Cranelift JIT for typed code + hand-written asm backend as zero-dependency AOT and differential oracle.** No tracing JIT, no partial evaluator, no NaN-boxing in 2.0. | Tree walker is 8.3x slower than CPython on calls [PR §1]; register VMs take 26–32% less time than stack VMs [PR 2.1]; Cranelift code is ~14% behind LLVM at ~10x faster compile [SM §1]. |
| 13 | **Memory: reference counting with copy-on-write and in-place reuse, plus bump arenas for temporaries and the autodiff tape. No tracing GC on the VM, JIT or tensor paths.** | Value semantics cannot form cycles; Perceus RC is competitive with tracing GCs and gives guaranteed in-place updates [PR 2.3, SS §13]; deterministic profiles. |
| 14 | **Shape-typed tensors with symbolic dims, a strict broadcast rule, NumPy names, and functional `grad`/`value_and_grad` over records.** | Shape faults are the most common DL fault class and more frequent in LLM-written DL code [ML §3]; silent broadcasting gives no diagnostic to repair [ML §3.2]. |
| 15 | **Determinism and safe numerics by default.** RNG is seeded (0) unless the program seeds it. Tensor ops abort at the op that first creates NaN/Inf. Scalar math is strict IEEE without contraction; tensor kernels may use FMA, and tensor tests use a tolerance. | Deterministic output is an agent-interface rule [AT §2.7]; "loss is nan at step 900" becomes a pointed diagnostic [ML 4.5]; exact scalar asserts stay exact [SS §12]. |

### 1.2 Conflicts between the notes, and how they are resolved

| Conflict | Sources | Decision |
|---|---|---|
| `end` vs indentation | TS rec. 1 (both), LN (measure), DESIGN (end) | `end` **and** checked indentation (E122). Arm L in the bench only quantifies; it does not reopen the choice. |
| Indent 2 vs 4 spaces | TS rec. 2 (2) vs SPEC (4) | **4**. Width costs no tokens [TS §2.2]; 4 matches the Python prior, so `fmt` churns less on model output. |
| `say`/`ret` vs `print`/`return` | AC R4, LN rule 1, TS rec. 6 | `print(...)` (Python-exact, `sep=`, `end=`) and `return`. `say`, `ret`, `write` are removed (migrate rewrites them). |
| `"{x}"` interpolation vs f-strings | TS §2.2 (tokens) vs AC §2 (look-alike) | **f-strings only.** A plain `"{x}"` interpolating is a same-look/different-meaning trap; `f` costs 1 token. |
| `0..10` vs `range` | TS rec. 5 vs AC §2, LN rule 1 | **`range` only.** Familiarity beats 4 saved tokens [TS TL;DR 1]. |
| Shared lists ("keep", AC §2) vs value semantics (SS §1) | AC, SS | **Value semantics.** The aliasing reflex is made loud: mutating a `let` or a parameter is E107; W505 flags a mutated copy that is never read. |
| `Result`/`try` (BP) vs abort (SS §7) | BP, SS | **Abort.** Plus `T \| None` with checker narrowing (BP's option type, in Python spelling) and `fail(msg)`. |
| Option spelling `T?` (BP) vs Python | BP, AC R3 | **`T \| None`** (valid Python typing). `Optional[T]` and `T?` are accepted with a fix. |
| Borrow checker / affine types (BP) | BP vs SS §5 | **No.** Value semantics gives the no-alias facts with no lifetimes in the spec. |
| Mutable default error (BP) | BP | Not needed: defaults are evaluated per call and values do not alias. |
| `async`/`Task` (BP) | BP vs SS §8 | **No async in 2.0.** Parallelism lives inside tensor kernels. |
| Dynamic indexing returns `Result` (BP) | BP vs SS §4 | Checked index, abort with R205 naming index and length. |
| Contracts `requires`/`ensures` (BP) | BP vs spec budget | Not in 2.0. Tests and `assert` carry contracts. |
| Immix + generational GC (PR) vs no tracing GC (SS §13) | PR, SS | **RC + COW + arenas** on VM/JIT/tensors. The asm runtime keeps its conservative mark-sweep GC; collection timing is not observable, so parity holds. Immix work is dropped. |
| BLAS first (SM, PR) vs std-only `ptl_tensor` | SM, PR, crate | Own packed GEMM and SIMD kernels by default (zero deps). Optional cargo feature `blas` links a system BLAS as a fast path and as a reference in benchmarks. |
| Role of the asm backend: own codegen (DESIGN) vs oracle (SM, PR) | DESIGN, SM, PR | Cranelift is the primary native tier. The asm backend is the zero-dependency `--to exe` path, the differential oracle, and the long-term self-hosting codegen (typed emission from the shared IR is 2.1). |
| Diagnostic JSON: nested/long (AT) vs compact (TS) | AT, TS | **`ptl.diag/2`, compact:** `at` span strings, short keys, numeric codes kept (stable, `explain`-able). `--format detailed` adds context fields. |
| Default text output: human (AT) vs one-line (TS) | AT, TS | **One line per problem by default.** `--pretty` gives the Elm-style human view with the friendly Spud voice. |
| Tensor NaN: IEEE values (SS §12) vs abort at source (ML 4.5) | SS, ML | **Abort at the op that first makes NaN/Inf from finite inputs** (cheap per-tile flag). One run flag, `--allow-nonfinite`, turns it off. No per-function fast-math. |
| Broadcasting: strict equal rank (ML) vs NumPy trailing rule (SM) | ML, SM | **Strict rule with one exception** for bias-add (section 2.12). |
| Keyword arguments `axis:` (ML, DESIGN) vs `axis=` | ML vs AC R4 | **`name=value`** (Python/NumPy). `axis`/`keepdims` canonical; PyTorch `dim`/`keepdim` accepted with a fix. |
| Parameter annotations required (SM §2) vs optional (DESIGN) | SM, DESIGN, AC E1 | **Optional.** Whole-program inference types unannotated parameters from their call sites (closed world: no packages in 2.0). Annotations are needed only where inference reports `Any`. |
| One-line forms `fn f(x) = e`, `if c: s` (TS rec. 3) | TS vs TS §2.3, principle 1 | **Not adopted.** Only `lambda x: expr`. Every block closes with `end`. |
| `round` half away from zero vs half to even | SPEC vs LN rule 2 | **Half to even** (Python). |
| `ask()` trims vs `input()` | SPEC vs LN rule 2 | **`input()`**, Python-exact. |
| Yukon names + alias table (LN rule 3) vs Python names | LN, AC R9 | **Python names.** The alias table remains for the leftovers (E105 did-you-mean). |
| `no_grad` block (DESIGN) vs functional `grad` (ML 4.4) | DESIGN, ML | **Functional.** Only code inside a `grad(f)` call is recorded, so `no_grad` is removed. |
| `E-AD-MUT` for tape tensors (ML 4.4) | ML vs SS §1 | Not needed: under value semantics a write to a tensor that the tape holds copies first (P801 profile note reports the copy). |
| `float('inf')` idiom vs the finite rule | SS §12 vs task needs (Dijkstra t28) | `inf` is a legal written constant and propagates by IEEE. An op on finite operands that gives a non-finite result is R202. NaN is never a scalar value. |
| GPU in 2.0 (DESIGN open question 3) | DESIGN, ML 4.12 | **Post-2.0.** The fused-loop IR stays target-neutral. |
| Rust/JS/Python bakers | 1.0 parity rule | **Retired from 2.0** (kept on the 1.x line). Porting four preludes to dicts, sets, tensors and value semantics costs more than it gives agents. The playground uses the wasm build of the VM. |
| Constrained decoding | AC R12, LN | Ship `potato spec --gbnf` / `--lark`. Never require it. |

---

## 2. Changes to SPEC.md (keep / change / add / remove)

Legend: **KEEP** stays as in phase-1 `SPEC.md`; **CHANGE** keeps the feature with new spelling or
meaning; **ADD** is new; **REMOVE** is gone (with the replacement). Accepted foreign forms are listed
in 2.14. `potato migrate` rewrites every CHANGE/REMOVE item of 2.0-alpha code.

### 2.1 Lexical structure and blocks

- KEEP `#` comments; one statement per line; blocks open with a keyword line and close with `end`.
- CHANGE indentation is **checked**: a block body is indented exactly 4 spaces more than its header,
  and `end` aligns with its header. Mismatch → **E122** with a machine fix that re-indents the block
  (or inserts the missing `end` at the line where the indentation drops). Tabs → E122.
- ADD parenthesized expressions, list/dict/set literals and call arguments may span lines (Python's
  implicit line joining). No `\` continuation.
- ADD Python literal grammar: `1_000_000`, `0xff`, `0b1010`, `0o17`, `1e5` (a float), `2.5`, `.5`.
- CHANGE text literals: `"..."` and `'...'` are identical (fmt prints `"`); `"""..."""` multi-line;
  Python escapes (`\n \t \r \0 \\ \" \' \xNN \uNNNN`). Plain strings never interpolate.
- ADD f-strings `f"...{expr}...{x:>8.2f}..."` with Python format specs: fill/align `< > ^`, sign,
  width, `,` and `_` grouping, precision, types `d f e g % x o b s`, and `!r`. `{{`/`}}` are literal braces.
- KEEP keywords as single English words. Final keyword list: `fn let var if elif else for in while
  break continue return end test assert type and or not is lambda None True False del import pass`
  (`pass` only as an accepted no-op, see 2.14). Inside parentheses `end` is an identifier, so
  `print(x, end="")` works.

### 2.2 Names and bindings

- KEEP `let x = 5` (cannot be assigned: E107) and `var n = 0` (can be assigned).
- CHANGE `let` is **deeply** immutable: `xs[0] = 9`, `xs.append(4)`, `p.x = 1.0` on a `let` are E107
  (phase 1 allowed them). Fix: make it `var`.
- CHANGE parameters are immutable bindings. `fn f(var xs: list[int])` makes a local mutable copy.
  Mutating a plain parameter → E107 with hint "the caller does not see this change; return the new
  value". Parameter values are copies, so the caller never sees changes.
- CHANGE (E6) names are **block scoped**: a name ends with the `if`/`elif`/`else`/`for`/`while` body (or the `fn`/`test`) that made it, and a `for` target ends with its loop, so sibling blocks may reuse a name. A block still cannot make a name twice (E108) or hide a name of an enclosing block (no shadowing). KEEP loop variables cannot be assigned (E120).
- KEEP assigning a never-made name is E109. CHANGE its fix is machine-applicable: insert `let ` when
  the name is never assigned again, else `var `.
- ADD tuple destructuring: `let a, b = pair`, `var lo, hi = 0, n`, `a, b = b, a` (both `var`).
- KEEP functions read top-level names and may assign top-level `var`s. `global x` is accepted and
  deleted (W518).
- ADD `del d[k]`, `del xs[i]` (Python-exact; target must be a `var`).

### 2.3 Values and types

- CHANGE type names follow Python typing: `int`, `float`, `bool`, `str`, `None`, `list[T]`,
  `dict[K, V]`, `set[T]`, `tuple[A, B]`, `T | None`, `Any`, `fn(int, str) -> bool`, records (2.7),
  `tensor[f32, (B, N)]` (2.12). Phase-1 `text`, `truth`, `nothing`, `map` are removed.
- CHANGE literals `True`, `False`, `None` (Python). Lowercase `true/false/none/nothing` → W513 fix.
- CHANGE **value semantics**: assignment, argument passing and returning copy the value. Big values
  (str, list, dict, set, tensor buffers) share storage until a write; the write copies only if the
  storage is shared. No object identity; `is` exists only as `is None` / `is not None`.
- ADD gradual static typing with **whole-program inference**:
  - Locals: forward inference with branch joins. Empty literals (`[]`, `{}`) take their element type
    from later use; if no use fixes it → T307 with a fix inserting an annotation.
  - Unannotated parameters: the union of argument types over all call sites. One concrete type → the
    function is typed. Several → `Any` (W507 names the call sites and offers an annotation).
  - Return type: join of all `return`s; inconsistent joins → T304.
  - Only `T | None` unions exist. Other unions → T305.
  - `T | None` must be narrowed (`if x is None ... end`, `if x is not None`, early `return`) before a
    `T` operation → T301 with a fix that inserts the guard.
  - `Any` flows only through dynamic code. `Any → T` is checked **once** at the typed boundary.
- KEEP no truthiness: `if`, `while`, `and`, `or`, `not` need `bool`. CHANGE it is a static error
  (T308, fix `if len(xs) > 0`) whenever the type is known, R207 otherwise.
- KEEP `==` works on all values (structural; `1 == 1.0` is `True`). ADD `<` on numbers, strs, tuples,
  lists (lexicographic), as in Python; mixed kinds → T300/R206.
- ADD `isinstance(x, int)` (and the other builtin types) for `Any` narrowing. REMOVE `type_of`.

### 2.4 Numbers

- KEEP `int` is i64; overflow of `+ - * // % **` and `abs`/negation is an error (R202) in every build.
  Python's big integers are not provided; the R202 hint says so.
- CHANGE `/` always returns `float` (`7 / 2 == 3.5`). ADD `//` floor division (`-7 // 2 == -4`).
- CHANGE `%` is floor modulo, sign of the right side (`-7 % 3 == 2`), for int and float.
- CHANGE power is `**` (right-assoc, binds tighter than unary minus: `-2 ** 2 == -4`). `int ** int`
  with a negative exponent gives a float. REMOVE `^` as power.
- ADD bitwise `& | ^ ~ << >>` on `int` (Python semantics; `<<` overflow is R202).
- ADD `int op float → float` (Python promotion); no other implicit numeric conversion.
- CHANGE `round(x)` half to even → `int`; `round(x, n)` → `float`. `int(x)` truncates toward zero;
  `int("12")` parses (R217 on bad input), `math.floor`/`math.ceil` return `int`.
- CHANGE scalar float rule: IEEE binary64, round-to-nearest-even, no reassociation, no contraction.
  Division by zero (int or float) → R201. An op on finite operands with a non-finite result → R202.
  `inf` (also `math.inf`, `float("inf")`) is a legal constant and propagates by IEEE; a result that
  would be NaN → R202. NaN is never a scalar value.
- ADD augmented assignments `+= -= *= /= //= %= **= &= |= ^= <<= >>=`.
- KEEP comparisons do not use truthiness. CHANGE chained comparisons are allowed with Python meaning
  (`a < b < c`, `b` evaluated once). E117 is retired.
- CHANGE number printing: Python `repr` (shortest round-trip; `1e+20`, `1e-05`, `inf`).

### 2.5 Strings

- CHANGE type `str`: immutable UTF-8. `len(s)` counts Unicode scalars in O(1) (cached).
  `s[i]` is a one-scalar `str`; negative indices count from the end; `for ch in s` yields scalars.
  The implementation keeps a stride cache (amortized O(1) indexing) and builds `s = s + chunk`
  loops as a hidden rope that flattens on read (linear, never quadratic).
- KEEP strings cannot be changed by index (E107-style T309 "str is immutable", fix `s[:i] + c + s[i+1:]`).
- ADD slices `s[a:b]`, `s[a:b:step]`, `s[::-1]` (Python-exact).
- CHANGE `+` with a `str` on either side converts the other side with `str()` (documented coercion,
  one line in the spec). `"ab" * 3` KEEP.
- ADD the Python str methods (closed list in `potato spec builtins`): `upper lower strip lstrip rstrip
  split splitlines join replace startswith endswith find rfind index count isdigit isalpha isalnum
  isspace isupper islower title capitalize zfill center ljust rjust partition`, plus `ord`, `chr`,
  `str`, `repr`. `"{}".format(x)` → W519 fix to an f-string.
- REMOVE phase-1 functions `upper(t) lower(t) trim(t) split(t) join(xs, sep) replace(t, a, b)
  starts_with ends_with chars index_of slice contains` → method forms, `list(s)`, `s.find(v)`,
  slices, `v in s`. Their function forms are E105 with a machine fix.

### 2.6 Lists, tuples, dicts, sets

- KEEP lists `[1, "a", [2]]`, index from 0, `xs[-1]`, R205 on bad index (names index and length).
  CHANGE lists are values (2.3). Typed `list[int|float|bool|record]` is an unboxed contiguous array.
- ADD slices with step; `xs[a:b] = ys` on a `var`.
- ADD list methods `append extend insert pop remove index count sort(key=, reverse=) reverse clear
  copy` (in place, on a `var`). `sorted(xs, key=, reverse=)` returns a new list (stable sort).
- CHANGE `ys += 4` (append one item) is REMOVED: `xs += ys` extends with a list (Python). `xs += 4`
  → T300 with fix `xs.append(4)`.
- ADD comprehensions: `[f(x) for x in xs if c]`, `{k: v for ...}`, `{x for ...}`; a generator
  expression in a call (`sum(x * x for x in xs)`) means the same as the list comprehension.
- ADD tuples `(a, b)`, `(a,)`; immutable; destructuring in `let`, `for k, v in d.items()`, `for i, x in
  enumerate(xs)`, `for a, b in zip(xs, ys)`.
- ADD `dict[K, V]`: literal `{"a": 1}`, `{}` (empty dict), insertion-ordered, `d[k]` (missing → R214
  "no key"), `d[k] = v`, `k in d`, `for k in d`, methods `get(k, default) keys values items pop
  setdefault update clear copy`. Keys must be hashable (int, float, str, bool, None, tuple/record of
  hashables): lists as keys → T306.
- ADD `set[T]`: `{1, 2}`, `set()`, `add remove discard`, `| & - ^`, `in`, methods `union intersection
  difference`.
- REMOVE phase-1 `range` duplicate `a..b`; `copy(xs)`, `pop(xs)`, `pick(xs)`, `shuffle(xs)`,
  `remove(xs, v)` functions → methods, `random.choice`, `random.shuffle`. `copy` is not needed under
  value semantics (`xs.copy()` and `list(xs)` stay valid).
- KEEP `range(a, b)`, `range(a, b, step)`. ADD `range(n)`.

### 2.7 Records

- ADD `type Point(x: float, y: float)` — one line, fields in order, defaults allowed
  (`type Cfg(lr: float = 0.1, steps: int = 100)`). Untyped fields are `Any`.
- ADD construction exactly like a Python dataclass: `Point(1.0, 2.0)`, `Point(x=1.0, y=2.0)`.
- ADD access `p.x`; update `p.x = 2.0` on a `var`; structural `==`; hashable if fields are; repr
  `Point(x=1.0, y=2.0)`. Records have no methods (write functions). Unknown field → T302 with
  did-you-mean.
- ADD dim names in tensor-typed fields bind per record value (`type Mlp(w1: tensor[f32, (In, H)], ...)`).
- Layout: a typed record of machine fields is inline (no heap, no tag); typed code may scalar-replace it.
- `class` → E126 with a placeholder fix that shows the `type` + functions form; `@dataclass class P:`
  with annotated fields → maybe-fix to `type P(...)`.

### 2.8 Functions and lambdas

- KEEP `fn name(a, b)` ... `end`, top level only, callable before definition. CHANGE `ret` → `return`.
- ADD annotations `fn area(w: float, h: float) -> float`; defaults `b: float = 1.0` (evaluated per
  call); keyword arguments at call sites `f(x, lr=0.1)`; positional after keyword → E128; unknown
  keyword → E127.
- ADD functions are values: pass `loss` to `grad`, `key=` to `sorted`.
- ADD `lambda x: expr` and `lambda x, y: expr`. Closures capture **values at creation time** (spec
  states it once). No nested named `fn` (symbol edits need top-level names). No generators, no
  `yield`, no `async` (E126).
- KEEP `return` alone or falling off the end returns `None`.

### 2.9 Statements and control flow

- CHANGE `say a, b` → `print(a, b)` (Python-exact: `sep=" "`, `end="\n"`). REMOVE `write a` →
  `print(a, end="")`.
- KEEP `if/elif/else`, `while`, `for x in xs` (lists, strs, dicts, sets, tuples, ranges), `break`,
  `continue`, `end`. ADD conditional expression `a if c else b`.
- REMOVE `repeat n` → `for _ in range(n)`. REMOVE `for i in 0..10` → `for i in range(10)`.
- KEEP `test "name"` blocks (top level, run only by `potato test`). CHANGE `assert c` and ADD
  `assert c, "message"`; a failed `assert a == b` reports both sides. ADD `assert_close(a, b,
  rtol=1e-5, atol=1e-8)` (floats and tensors), `assert fails(expr)` / `assert fails(expr, "R214")`
  (only inside `test`). W502: a test with no assert.
- CHANGE `sleep(ms)` → `time.sleep(seconds)`; `time()` (ms) → `time.time()` (seconds, float),
  `time.perf_counter()`. KEEP `exit()`/`exit(code)`; KEEP `clear()` (clears the screen).
- ADD `import name` loads the sibling file `name.ptl` (qualified access `name.f`). Imports of builtin
  modules (`math random json time`) and of `numpy`/`torch` are deleted by fmt (W515).
- KEEP a line that is only a call runs it. ADD a bare call to a pure builtin whose result is unused
  (`sorted(xs)`, `s.upper()`, `xs + ys`) → **E124** with fix (`xs = sorted(xs)` / `xs.sort()`).

### 2.10 Errors

- KEEP faults abort the program with one diagnostic and exit code 1: R201 divide by zero, R202 number
  out of range (overflow, non-finite, NaN), R205 index, R206 wrong type (dynamic), R207 not a bool
  (dynamic), R208 too deep, R209 assert failed, R210 input ran out, R211 not in list, R212 empty.
- ADD R214 missing dict key, R215 `None` used as a value (dynamic), R216 `fail(msg)` (user abort),
  R217 bad conversion (`int("x")`), R218 file not found / I/O, R219 JSON parse error.
- ADD `fail(msg)` statement. `raise ValueError("m")` → W520 machine fix `fail("m")`.
- There is no `try`. `try:`/`except` → E126 with hint "check the condition first; parsing helpers
  return `None` on bad input".
- ADD parsing helpers that return `T | None`: `parse_int(s)`, `parse_float(s)`; `d.get(k)` returns
  `V | None`; `s.find(v)` returns -1 (Python); `xs.index(v)` aborts R211 (Python).

### 2.11 Builtins (complete rename map from phase 1)

Python builtins, no import: `print input len range enumerate zip sorted reversed sum min max abs
round divmod pow int float str bool list dict set tuple repr ord chr any all map filter isinstance
exit`. Modules without import: `math` (`sqrt exp log log2 log10 sin cos tan atan2 floor ceil gcd
isclose hypot pi inf`), `random` (`seed random randint uniform gauss choice shuffle sample`; one Philox
stream shared with tensors), `json` (`loads dumps`), `time` (`time perf_counter sleep`). Yukon extras:
`read_all() -> str`, `read_lines() -> list[str]`, `read_file(path)`, `write_file(path, s)`,
`parse_int`, `parse_float`, `fail`, `clear`, tensor builtins (2.12), easter eggs (2.15).

| Phase 1 | Yukon |
|---|---|
| `say a, b` / `write a` | `print(a, b)` / `print(a, end="")` |
| `ret x` | `return x` |
| `text(x)`, type `text` | `str(x)`, type `str` |
| `true false nothing`, type `truth` | `True False None`, type `bool` |
| `number(t)` | `int(t)` / `float(t)` (abort) or `parse_int`/`parse_float` (`None`) |
| `sqrt floor ceil` | `math.sqrt math.floor math.ceil` |
| `random(a, b)` / `random()` / `pick` / `shuffle` | `random.randint(a, b)` / `random.random()` / `random.choice` / `random.shuffle(xs)` |
| `time()` ms / `sleep(ms)` | `time.time()` s / `time.sleep(s)` |
| `a..b` | `range(a, b)` |
| `sort(xs)` / `reverse(x)` | `sorted(xs)` or `xs.sort()` / `reversed(x)`, `xs.reverse()`, `s[::-1]` |
| `upper(t)` `lower(t)` `trim(t)` `split(t, s)` `join(xs, s)` `replace` `starts_with` `ends_with` | `t.upper()` `t.lower()` `t.strip()` `t.split(s)` `s.join(xs)` `t.replace(a, b)` `t.startswith(p)` `t.endswith(p)` |
| `chars(t)` / `index_of(x, v)` / `slice(x, a, b)` / `contains(x, v)` | `list(t)` / `x.find(v)`, `xs.index(v)` / `x[a:b]` / `v in x` |
| `copy pop remove` | not needed / `xs.pop()` / `xs.remove(v)` |
| `type_of(x)` | `isinstance(x, T)` |
| `ask(p)` / `ask_num(p)` | `input(p)` (no trim) / `float(input(p))` |
| `mash(xs)` / `peel(t)` | removed (`"".join(xs)` / `t.strip(" .,!?")`) |

The builtin table lives in one file (`builtins.toml`: name, receiver or function form, signature,
purity, one-line doc). The checker, the spec page, `explain`, the MCP `ptl_scope` tool and the
did-you-mean table are generated from it.

### 2.12 Tensors (semantics; the ML set is in section 5)

- ADD type `tensor[dtype, (D1, D2, ...)]`; dtypes `f32` (default for floats) `f64 i32 i64 bool`.
  In a shape, a capitalized name is a symbolic dim bound per call, an integer is fixed, `_` is any
  size, `...` is any leading dims. Shape and dtype are optional; `tensor` alone is any tensor.
- ADD constructors with NumPy names: `tensor(list, dtype=f32)` (`np.array` accepted), `zeros ones
  full arange linspace randn rand randint eye`; `x.shape` (a tuple), `x.dtype`, `x.T`, `len(x)`.
- ADD ops: elementwise `+ - * / // % **` and comparisons; `@` matmul; `exp log sqrt tanh sigmoid relu
  gelu abs maximum minimum where clip`; reductions `sum mean max min argmax argmin prod std var` with
  `axis=` (int or dim name) and `keepdims=`; `reshape transpose concatenate stack squeeze expand_dims
  rearrange("B C H W -> B (C H W)")`; indexing and slicing `x[0:32, :]`, `x[:, None]`, boolean masks;
  `softmax log_softmax logsumexp cross_entropy(logits, labels) mse one_hot`.
  Function and method forms both work (`x.sum(axis=0)` = `sum(x, axis=0)`); fmt keeps the method form
  for NumPy methods and the function form for the rest.
- ADD **broadcast rule**. Operands of an elementwise op broadcast if (a) they have equal rank and each
  dim pair is equal or one side is 1, or (b) one operand is a scalar, or (c) **bias rule**: one
  operand has rank 1, its size equals the other operand's last dim and is not 1, and the other
  operand broadcasts no size-1 dim in this op. Everything else → **X402** with the two shapes and a fix
  (`y[:, None]`, `y[:, 0]`, or `x[None, :]`). So `(B, Out) + (Out)` works; `(N) + (N, 1)` and
  `(B, 1) - (B)` are errors, not silent `(N, N)` / `(B, B)` results.
- ADD shape checking at compile time when dims are known or symbolic (X400–X409, both shapes in the
  message, dim names kept); unknown dims (data from `load_npy`) are checked **once at function entry**.
- ADD tensors are values (COW buffers); slices are views that cannot outlive the operation or a
  `let` of their parent being written (X407).
- ADD tensor float semantics: IEEE for the dtype, kernels may use FMA and tree reductions; by default
  the first op that makes NaN/Inf from finite inputs aborts with X406 at that op's span.
- ADD mixed dtypes are an error (X403, fix `.astype(f32)`); no silent promotion except `int` scalar
  with a float tensor.

### 2.13 Printing

- CHANGE `print`/`str`/`repr` are Python-exact for every shared type: `['a', 1, 2.5, True, None]`,
  `{'a': 1}`, `(1, 2)`, `{1, 2}`, `set()`, floats as Python `repr`. Records print as dataclasses.
  Tensors print PyTorch-style: `tensor([[1.0, 2.0]], f32)`, summarized above 1,000 elements.
- Rationale: bench reference solutions are Python, and output comparison is the test.

### 2.14 Foreign forms (desire-path table; extended from Phase A data, see 7.2)

Accepted with a warning and a machine fix (fmt rewrites; `potato check` exit code stays 0):

| Code | Written | Canonical |
|---|---|---|
| W510 | trailing `:` on `if/elif/else/for/while/fn/test` lines | stripped |
| W511 | `def f(x):` | `fn f(x)` |
| W512 | `'text'` | `"text"` |
| W513 | `true false none nothing` | `True False None None` |
| W514 | `np.zeros`, `numpy.x`, `torch.x`, `F.relu`, `sys.exit` | `zeros`, `x`, `relu`, `exit` |
| W515 | `import math`, `import numpy as np`, `from x import y` (builtin modules) | deleted |
| W516 | `dim=`, `keepdim=`, `Optional[T]`, `T?`, `Callable[[A], B]`, `float32` | `axis=`, `keepdims=`, `T \| None`, `fn(A) -> B`, `f32` |
| W517 | `x == None` / `x != None` | `x is None` / `x is not None` |
| W518 | `global x`, `pass` | deleted |
| W519 | `"{} {}".format(a, b)` | `f"{a} {b}"` |
| W520 | `raise E("m")` | `fail("m")` |
| W521 | `else if c` | `elif c` |
| W522 | `&&`, `\|\|`, `!x` | `and`, `or`, `not x` |

Rejected with an error and a fix (meaning differs or is ambiguous):

| Code | Written | Fix |
|---|---|---|
| E109 | `x = 1` for a new name | insert `let `/`var ` (machine) |
| E112 | `{`/`}` blocks, `;` line ends, `===`, `++` | exact rewrite (machine) |
| E122 | Python-only indentation (no `end`) | insert `end` at the dedent (machine) |
| E126 | `class`, `try`, `with`, `yield`, `async`, `while ... else`, `if __name__ == "__main__":` | placeholder/maybe fix showing the Yukon form |
| T300 | `^` on floats (was power) | `**` (machine) |
| E124 | bare `sorted(xs)` / `s.upper()` | `xs = sorted(xs)` / `xs.sort()` (maybe) |

### 2.15 Easter eggs

- KEEP `draw potato` (statement), `potato()`, `potato_fact()`, `spud()`, and the friendly voice in
  `--pretty` output and in `potato explain`. They take one line in the spec. REMOVE `mash`, `peel`.

### 2.16 Exit codes and tool codes

- CHANGE exit codes (all commands): 0 success (warnings allowed) · 1 program/check/test failed (any
  error diagnostic, fault, failed test) · 2 usage error · 3 edit rejected · 4 time/memory/output limit ·
  70 internal tool bug · `exit(n)` gives n. (Phase-1 "2 = syntax problem" is retired.)

---

## 3. Agent interface

Principles [AT §2]: one call returns all independent problems; every diagnostic is actionable; no
line counting; every write is guarded; output is bounded (< ~2k tokens by default, overflow says how
to narrow); one schema everywhere (CLI `--json` = MCP `structuredContent` = REPL); deterministic
(byte-identical JSON for the same input, seeded RNG, no timestamps unless asked).

### 3.1 CLI

| Command | Purpose |
|---|---|
| `potato spec [--section core\|builtins\|ml\|errors\|tools] [--json] [--gbnf\|--lark] [--check]` | The language page; `--check` runs every code block. |
| `potato check [paths] [--json] [--format concise\|detailed] [--types] [--shapes] [--max-diagnostics N]` | Parse, resolve, infer, shape-check. `--types`/`--shapes` list inferred types of every `let`/`var`/param. |
| `potato type-at FILE:L:C [--json]` | Typed hole: expected type at a point and the names in scope with types. |
| `potato fmt [paths] [--check] [--json]` | Canonical form; idempotent. |
| `potato fix [paths] [--only CODE...] [--level machine\|maybe] [--dry-run] [--json]` | Apply fixes, re-check, loop until stable (≤ 5 passes). |
| `potato explain CODE [--json]` | What/why/wrong/right/related for a code. |
| `potato outline FILE [--json]` / `potato show SYMBOL [--json]` | Symbols with spans, signatures, hashes / one symbol's source. |
| `potato edit --json < request` | Guarded symbol/text edit (3.6). |
| `potato run FILE [--json] [--stream] [--timeout S] [--seed N] [--input TEXT] [--tier vm\|jit\|interp] [--allow-nonfinite]` | Run. Default tier: VM with JIT for typed functions. |
| `potato test [paths] [--filter TEXT] [--json] [--fail-fast]` | NDJSON test events. |
| `potato repl [--keep NAME] [--json]` | JSON-lines REPL (3.8). |
| `potato profile FILE [--json] [--top N]` | Ranked hot spots with P8xx notes. |
| `potato bake FILE --to exe\|asm [-o OUT]` | `exe`: Cranelift AOT; `asm`: hand-written asm backend (zero dependencies). |
| `potato race FILE` | Runs every tier, checks parity, times them (best of 7). |
| `potato migrate OLD.ptl [-o NEW.ptl]` | 1.x and 2.0-alpha → Yukon. |
| `potato new NAME` | Project with `main.ptl`, a test and `AGENTS.md`. |
| `potato mcp` | MCP server on stdio. |
| `potato lsp` | Language server on stdio (W-TOOL): diagnostics with fix code actions, hover, definition, symbols, formatting, completion. |
| `potato docs --llms\|--llms-full\|--md PAGE` | Docs for models. |
| `potato version --json` | `{"schema":"ptl.version/2","version":"2.0.0","codename":"Yukon","schemas":[...]}` |

Output modes: **default text = one line per diagnostic** (agent format); `--json` = one JSON document
on stdout (NDJSON for `test` and `run --stream`, last line is the summary); `--pretty` = the human view
(carets, colors, Spud voice). stderr never carries JSON. Paths are relative to the project root with
`/`. Lines and columns are 1-based; columns count Unicode scalars.

One-line format (≈ 31 tokens):

```
src/main.ptl:12:5-10 E107 `total` is a let, it cannot change; fix(machine) 11:5-8 => var
```

### 3.2 Span strings

`at` = `PATH:L:C-L2:C2` (end exclusive) or `PATH:L:C-C2` when on one line; `PATH:L:C-C` (zero
length) is an insertion point. One regex parses it:
`^(?<file>.+):(?<l>\d+):(?<c>\d+)-(?:(?<l2>\d+):)?(?<c2>\d+)$`. Inside a fix that targets the
same file, the path may be omitted (`11:5-8`).

### 3.3 JSON schemas

All top-level objects carry `"schema"`. Clients must ignore unknown fields and tolerate unknown codes.

**Diagnostic `ptl.diag/2`** (concise fields; `expected`/`found` appear only when they apply):

```json
{"code":"E107","sev":"error","at":"src/main.ptl:12:5-10","sym":"fn tally",
 "msg":"`total` is a let, it cannot change","hint":"make it a var",
 "expected":"a var binding","found":"let total","src":"    total += x",
 "fixes":[{"id":"E107.use-var","app":"machine","title":"change `let total` to `var total`",
           "edits":[{"at":"src/main.ptl:11:5-8","new":"var"}]}]}
```

`--format detailed` adds: `snippet` (caret view with the enclosing header), `related` (`[{at, msg}]`),
`docs` (`"potato explain E107"`), and for runtime faults `stack` (`[{sym, at}]`, innermost first) and
`locals` (innermost frame, each value ≤ 80 chars). Failed `assert a == b` always carries `left` and
`right` (≤ 200 chars each). Tensor diagnostics carry `shapes` (`{"left":"(B=64, 784)","right":"(10, 784)"}`).

**Fix** (inside `fixes[]`, best first): `{id, app, title, edits:[{at, new}]}`. `app` ∈ `machine`
(keeps intent, parses and checks; `potato fix` applies it), `maybe` (parses, meaning may differ),
`placeholder` (contains `⟨…⟩` holes; never applied automatically). Edits in one fix are atomic and may
span files. **Invariant (CI-tested):** a fix is published only if the compiler applied it to an
in-memory copy and the result parsed; a `machine` fix must also clear its own code without adding a
new error.

**Envelopes**

| Schema | Shape |
|---|---|
| `ptl.check/2` | `{schema, ok, files, counts:{error, warning, info}, diags:[diag], truncated:null\|{omitted, hint}}`; diags sorted by file, line, col, code. Empty success is `{"ok":true,...,"diags":[]}`. |
| `ptl.run/2` | `{schema, ok, exit, stdout, stdout_truncated, ms, tier, error:null\|diag}` (`--stream`: `{"type":"stdout","text":...}` events, result last). |
| `ptl.test/2` (NDJSON) | `{"type":"start","files","tests"}` · `{"type":"pass","test","file","ms"}` · `{"type":"fail","test","file","ms","failure":diag+{left,right,output}}` · `{"type":"summary","ok","passed","failed","skipped","ms","rerun":"potato test f.ptl --filter \"x\" --json"}` |
| `ptl.fix/2` | `{schema, applied:[{id, at, sym}], skipped:[{id, reason}], remaining:[diag], diff}` (`diff` is for review, not to apply). |
| `ptl.outline/2` | `{schema, file, items:[{sym, kind, at, sig, hash, doc}]}`; `hash` = first 6 hex of a hash of the symbol's canonical text. |
| `ptl.show/2` | `{schema, sym, at, hash, source}` |
| `ptl.edit/2` → `ptl.edit-result/2` | 3.6 |
| `ptl.explain/2` | `{schema, code, title, summary, why, wrong, right, fix_kinds, related}`; `wrong`/`right` ≤ 6 lines, CI-checked (`wrong` gives exactly this code, `right` passes). |
| `ptl.types/2` | `{schema, items:[{sym, name, at, type}]}` (`--types`/`--shapes`) |
| `ptl.scope/2` | `{schema, at, expected, names:[{name, type, kind}]}` (`type-at`) |
| `ptl.profile/2` | `{schema, ms, tier, hot:[{sym, at, self_pct, total_pct, calls}], hot_lines:[{at, src, pct}], alloc:{bytes, top:[{sym, bytes}]}, kernels:[{op, at, ms, gflops}], notes:[diag P8xx]}` |
| `ptl.usage/2` | `{schema, msg, hint}` (exit 2) |

### 3.4 Error codes

Codes never change meaning; retired codes stay reserved. One registry file (`codes.toml`) generates
`explain`, `codes.md` and the spec's error section.

| Range | Area | Notes |
|---|---|---|
| E100–E199 | syntax and names | Keep E100–E121 meanings (E117 retired). New: E122 indentation/`end` mismatch, E123 unknown name (non-call; did-you-mean), E124 unused pure result, E125 reserved, E126 unsupported Python feature, E127 unknown keyword argument, E128 positional after keyword, E129 duplicate field/param, E130 bad import. |
| R200–R299 | runtime faults | Keep R200–R213. New: R214 missing key, R215 `None` used, R216 `fail()`, R217 bad conversion, R218 I/O, R219 JSON. Same codes in every tier. |
| T300–T399 | types | T300 mismatch (expected/found), T301 `None` not narrowed, T302 unknown field, T303 builtin argument type, T304 inconsistent returns, T305 union not allowed, T306 unhashable key, T307 cannot infer empty literal, T308 not a bool, T309 str is immutable, T310 wrong arity for lambda/fn value. |
| X400–X499 | tensors | X400 shape mismatch, X401 matmul inner dims, X402 broadcast refused, X403 dtype mismatch, X404 bad axis, X405 grad of non-scalar, X406 non-finite created, X407 view outlives/parent written, X408 reshape size, X409 rearrange pattern. |
| W500–W599 | warnings | W500 unused name, W501 unreachable, W502 test without assert, W503 non-canonical format, W504 `var` never assigned (→ `let`), W505 mutated copy never read (aliasing reflex), W507 parameter inferred as `Any`, W510–W529 accepted foreign forms (2.14), W550 softmax output into `cross_entropy`, W551 `log(softmax(x))`, W552 unseeded randomness in a test. |
| A600–A699 | agent interface | A600 target not found (closest names), A601 text matches > 1 (count + symbols), A602 stale hash, A603 result does not parse (file unchanged), A604 result breaks check (`require: "check"`), A605 overlapping edits, A606 bad selector. |
| I700–I799 | limits/internal | I700 timeout, I701 output cap, I702 memory cap, I703 checker recursion cap, I799 internal bug (exit 70). |
| P800–P899 | performance notes (profiler, `check --perf`) | P800 hot function is dynamic (names the `Any` source; fix: annotation), P801 copy because storage is shared, P802 op breaks fusion, P803 list growth in hot loop, P804 boundary check in hot loop, P805 non-contiguous view copied. |

### 3.5 Fix application

`potato fix` applies edits bottom-up per file, refuses overlaps (A605), re-parses, formats only the
touched symbols, re-checks, and repeats until no machine fix remains (≤ 5 passes). Output `ptl.fix/2`.
LSP: fixes become `CodeAction`s with `isPreferred = (app == "machine")`. `potato check --sarif` exports
SARIF 2.1.0 for CI only.

### 3.6 Guarded edits (`potato edit`, MCP `ptl_edit`)

```json
{"schema":"ptl.edit/2","file":"src/main.ptl","require":"parse",
 "edits":[
  {"replace_symbol":"fn area","if_hash":"b3f1c2","with":"fn area(w: float, h: float) -> float\n    return w * h\nend"},
  {"insert_after":"fn area","text":"fn perimeter(w: float, h: float) -> float\n    return 2.0 * (w + h)\nend"},
  {"old_text":"print(\"big\")","new_text":"print(\"large\")","in":"fn report"},
  {"delete_symbol":"test \"old case\""}]}
```

Selectors: `fn NAME`, `test "NAME"`, `type NAME`, `let NAME`/`var NAME` (top level), optional
`path::` prefix. `old_text` must match exactly once in its scope (`in` symbol, else file) after
trailing-space normalization; `"all": true` replaces every match. The whole request is atomic; the
result must parse (A603); `"require":"check"` also demands no new errors (A604). Result:
`{"schema":"ptl.edit-result/2","ok":true,"changed":["fn area","fn perimeter"],"hashes":{...},"diags":[...]}`
(post-edit check included, so no second call). Plain `str_replace`/`apply_patch` keep working;
`potato check` after them gives the same guard.

### 3.7 MCP server (`potato mcp`)

Stdio, JSON-RPC 2.0, protocol version pinned (2025-06-18). Every tool declares `inputSchema` and
`outputSchema` and returns `structuredContent` (the CLI JSON) plus the same JSON as text. Tool errors:
`isError: true` with an A6xx diagnostic. Server `instructions`: "Read `ptl_spec` once. Then:
outline/show → edit → check → test → profile. Apply `machine` fixes with `ptl_fix`."

| Tool | Input | Output | Hints |
|---|---|---|---|
| `ptl_spec` | `{section?}` | `ptl.spec/2` `{version, markdown, sections:[{id, title, tokens}]}` | readOnly |
| `ptl_explain` | `{code}` | `ptl.explain/2` | readOnly |
| `ptl_check` | `{paths?, format?, max_diagnostics?, types?, shapes?}` | `ptl.check/2` | readOnly, idempotent |
| `ptl_scope` | `{at}` | `ptl.scope/2` | readOnly |
| `ptl_outline` | `{file}` | `ptl.outline/2` | readOnly |
| `ptl_show` | `{symbol, file?}` | `ptl.show/2` | readOnly |
| `ptl_edit` | `ptl.edit/2` | `ptl.edit-result/2` | not destructive (atomic, guarded) |
| `ptl_fix` | `{paths?, only?, level?, dry_run?}` | `ptl.fix/2` | — |
| `ptl_fmt` | `{paths?, check?}` | `{changed:[file]}` | idempotent |
| `ptl_run` | `{file? \| code?, input?, seed?, timeout_s?, tier?}` | `ptl.run/2` | may write files |
| `ptl_test` | `{paths?, filter?, fail_fast?}` | `{summary, failures:[...]}` (passes only counted) | — |
| `ptl_repl` | `{session, eval? \| cmd?}` | REPL reply | — |
| `ptl_profile` | `{file, top?}` | `ptl.profile/2` | — |

Resources: `ptl://spec`, `ptl://spec/{section}`, `ptl://codes`, `ptl://explain/{code}`,
`ptl://examples/{name}`. No `migrate` tool.

### 3.8 REPL protocol (`potato repl --json`)

One JSON line in, one out. `{"id":1,"eval":"let w = randn(3, 3)"}` →
`{"id":1,"ok":true,"value":null,"stdout":"","changed":["w"]}`; errors return a diagnostic and leave state
unchanged; commands `bindings`, `load` (file's top-level items), `export` (successful inputs as a
script), `reset`. `--keep NAME` replays `.potato/repl/NAME.ptlsession` on start. Values are previews
≤ 200 chars (tensors: shape, dtype, corners). Default 10 s timeout per eval.

### 3.9 Spec format (`potato spec`)

- Markdown, llms.txt style. Core page ≤ 2,500 tokens (o200k; also measured with Anthropic token
  counting). Order (most important first and last): (1) identity line "PotatoLang (ptl) Yukon: write
  Python 3, close every block with `end`, declare names with `let`/`var`; no classes, no try, no
  imports"; (2) one full program that reads stdin and prints; (3) one 1–3 line snippet per construct;
  (4) "not Python" table (value semantics, `end`, `let`/`var`, `fail` instead of `raise`, `T | None`
  narrowing, no truthiness, tensor broadcast rule, overflow error), phrased as "write X"; (5) builtins
  index by group (one line each, generated); (6) tools and the fix loop ("run `potato check --json`,
  apply `machine` fixes, then run"); (7) identity line and top 5 "not Python" rows again.
- Sections behind `--section`: `builtins` (all signatures), `ml` (≈ 600 tokens), `errors` (one line
  per code), `tools` (CLI/MCP).
- Every code block is a test (`potato spec --check`); no snippet solves a bench task.
- `potato spec --gbnf` / `--lark`: the grammar, generated from the parser's grammar table.
- Docs: `llms.txt` (< 500 tokens), `llms-full.txt` (< 12k tokens: spec + codes + interface + 10
  examples), a `.md` twin of every docs page, and `AGENTS.md` written by `potato new` (< 200 tokens:
  read the spec, check after every edit, prefer `ptl_edit`, test with `--json`).

---

## 4. Performance architecture

### 4.1 Pipeline

```
source ─ lexer/parser (lenient, recovers) ─ AST ─ resolver ─ whole-program inference ─ HIR (typed, spans)
   HIR ─┬─ bytecode compiler ─ register VM (all code; untyped code stays here)        [ptl_vm]
        ├─ typed IR (ptl_jit::ir) ─ Cranelift JIT (typed fns, lazy, tiered)            [ptl_jit]
        │                         └ cranelift-object AOT → `bake --to exe`
        ├─ asm emitter (dynamic tagged ABI) → `bake --to asm`  (oracle, zero deps)     [backends/asm]
        └─ tree-walking interpreter (reference semantics, `--tier interp`)            [potato_lang]
   all tiers ─ ptl_rt (values, RC/COW containers, str, dict, set, repr, builtins, RNG)
             ─ ptl_tensor (kernels, fused executor, thread pool, autodiff tape)
```

Crates: `potato_lang` (CLI, front end, tools, MCP, reference interpreter, asm backend), new `ptl_rt`,
new `ptl_vm`, existing `ptl_jit` (typed IR + Cranelift prototype with reference interpreter and
differential tests), existing `ptl_tensor` (std-only kernels, GEMM, SIMD, pool, autograd). Default
build includes Cranelift; `--no-default-features` builds the zero-dependency VM-only binary (used for
the wasm playground).

### 4.2 Tier 0: register bytecode VM

- Register bytecode, one contiguous register file per call (frames in one `Vec`), locals resolved to
  slots at compile time, functions called by index, constants pooled, spans in a side table (never in
  the hot path). `match` dispatch in stable Rust; handlers written as functions so tail-call dispatch
  can be switched on later.
- `Value` is 16 bytes (`tag: u64, payload: u64`, thin pointers), matching the asm ABI. No NaN-boxing.
- Quickening (`ADD` → `ADD_INT` with deopt on miss) and inline caches for globals, calls and record
  fields; superinstructions only from profile data.
- Startup: lazy compile per function; Hello World ≤ 2 ms.

### 4.3 Tier 1: Cranelift JIT for typed code

- A function compiles native when the verifier proves no `Any` reaches a typed op. Scalars unboxed
  (`i64`, `f64`, `i8` bool); `list[int|float|bool]` as raw arrays (ptr, len, cap); typed records inline
  (scalar-replaced when they do not escape); str/dict/set as `ptl_rt` handles called through a typed
  runtime ABI; tensors as descriptor pointers calling `ptl_tensor` kernels.
- Checks kept and cheap: overflow via `sadd_overflow`-style ops branching to a cold trap that does not
  take the operand values (the message is built in the trap from a side table); bounds checks hoisted
  for `for i in range(len(xs))` when `xs` is not written in the loop; float finite checks as one
  compare on the result.
- Tiering: typed functions compile on first call with `opt_level=none`; after 1,000 calls or 10,000
  loop back-edges recompile with `opt_level=speed` plus inlining (`Context::inline`) of small typed
  callees. Typed/untyped boundary: `Any → T` checked once at entry; no wrappers.
- On-disk code cache keyed by (IR hash, CPU features, compiler version); background compile threads later.
- `bake --to exe` uses the same IR through `cranelift-object`, linked with a `ptl_rt` static library.

### 4.4 Tier 2: hand-written asm backend

- Role in 2.0: zero-dependency `--to asm`, and the **differential oracle** for the dynamic semantics
  (16-byte tagged ABI per `asm/ABI.md`, hand-written runtime `rt_*.s`). Ported to Yukon semantics
  (Python numerics, dict/set/tuple, repr, f-string formatting) with parity on the conformance corpus.
- Keeps its conservative mark-sweep GC (collection timing is not observable; programs see the same
  output). The 2.1 goal is typed emission from the shared IR (self-hosting path), with Cranelift as
  its oracle.

### 4.5 Tensor kernels (`ptl_tensor`)

- Storage: 64-byte-aligned contiguous buffers, descriptor `{data, dtype, rank, shape, strides,
  offset}`, RC with COW; views for slice/transpose/broadcast (stride 0); reshape is a view only when
  contiguous (P805 otherwise).
- Kernels: runtime CPU dispatch (SSE2 baseline, AVX2+FMA; AVX-512 and NEON later) for elementwise,
  reductions (tree, deterministic order per thread count), softmax/log-softmax/cross-entropy fused;
  GEMM with packed panels, cache blocking and a register-tiled microkernel (6×16 f32 on AVX2) plus
  edge kernels; persistent thread pool with a measured work threshold; optional `blas` feature.
- Fusion: in typed code, chains of elementwise ops ending in an optional reduction become one **fused
  tile program** (≤ 32 ops) that `ptl_tensor` evaluates tile by tile in L1 with the SIMD primitives
  (numexpr/tinygrad style, no codegen). Matmul/conv are fusion boundaries with fused epilogues
  (bias + activation) inside the GEMM kernel.
- Kernels compile for symbolic sizes; specialize only on rank and dtype, so a new batch size never
  recompiles.

### 4.6 Memory

- RC everywhere in VM/JIT/tensors: non-atomic by default, atomic only for buffers handed to the thread
  pool. Unique values update in place (Perceus-style reuse); typed loops over unique values do no RC
  traffic.
- Bump arenas: the autodiff tape (reset when `grad` returns), per-iteration temporaries the compiler
  proves do not escape, compiler data.
- No cycles are possible (no references, closures capture values, records are trees), so no cycle
  collector is needed.

### 4.7 Targets (this VPS, best of 7, `potato race`; "beta" = after WPs P1–P5, "2.0" = release)

| Metric | Today | VM (beta) | Typed JIT (beta) | 2.0 release |
|---|---|---|---|---|
| `fib(32)` untyped | 4,696 ms | ≤ 280 ms | — | ≤ 200 ms |
| `fib(32)` typed | n/a | — | ≤ 14 ms | ≤ 10 ms (≤ 1.5x C) |
| `loop3m` untyped / typed | 1,889 ms / n/a | ≤ 150 ms | ≤ 8 ms | ≤ 100 ms / ≤ 5 ms |
| Untyped suite vs CPython 3.13 (geomean) | ~4x slower | ≥ 2x faster | — | ≥ 3x faster |
| Typed numeric suite vs `gcc -O2` (geomean) | n/a | — | ≤ 2x | ≤ 1.5x |
| Hello World wall | 1.7 ms | ≤ 2 ms | ≤ 3 ms | ≤ 3 ms |
| `potato check` 200-line file, process included | — | ≤ 15 ms | — | ≤ 15 ms |
| Parse + check throughput | — | ≥ 1 M lines/s | — | ≥ 1 M lines/s |
| JIT compile, small function (`opt none`) | — | — | ≤ 50 µs | JIT ≤ 5% of wall everywhere |
| asm tier `fib(32)` after the Yukon port | 60 ms | — | — | ≤ 66 ms (≤ +10%) |
| sgemm 512 f32, 1 thread / 8 threads vs OpenBLAS | n/a | ≥ 50% / — | — | ≥ 70% / ≥ 60% |
| fused `relu(a + b * c)` 16 M f32 | n/a | ≥ 70% of STREAM | — | ≥ 70% of STREAM |
| reductions `sum`/`argmax` 4096² | n/a | — | — | ≥ 60% of STREAM |
| tensor op dispatch overhead (small op) | n/a | ≤ 2 µs | ≤ 0.5 µs | ≤ 0.5 µs |
| MNIST MLP epoch vs PyTorch CPU, same threads | n/a | — | — | ≤ 1.5x |
| backward / forward time ratio (MLP) | n/a | — | — | ≤ 2.5x |
| `binary_trees(16)` vs CPython | — | ≤ 1x | — | ≤ 1/3 |
| typed loop RC ops on unique values | — | — | 0 | 0 |
| `s = s + chunk`, 10⁵ chunks | quadratic | linear | linear | linear |

---

## 5. ML feature set

Ranked by agent failures removed per unit of build cost [ML §4]. Items 1–9 are 2.0; 10–12 are later.

1. **Shape types with symbolic dims** (2.12). Mismatches known at compile time are X40x errors with both
   shapes and dim names; unknown dims are checked once at function entry. `check --shapes` prints every
   inferred shape (shape "print debugging" without running).
2. **Strict broadcasting with the bias rule** (2.12). Turns `(N) + (N, 1)` and `(B, 1) - (B)` into
   errors with mechanical fixes.
3. **Axis by name and `rearrange`**: `sum(x, axis=B)`, `softmax(logits, axis=Out)`,
   `rearrange(img, "B C H W -> B (C H W)")` with product checks.
4. **Functional autodiff over records and tuples**: `grad(f)` returns a function that differentiates
   with respect to the first argument; `value_and_grad(f)(p, x, y)` returns `(loss, grads)` where
   `grads` has the type of `p`. `grad(f, w)` is sugar for `grad(f)(w)`. Tape on an arena; VJPs for every
   primitive; finite-difference checks in CI; `assert_grad_close(f, x)` for user losses. Later: AD as a
   transform on optimized typed IR (Enzyme lesson); the tape stays for dynamic code.
5. **Safe numerics**: `cross_entropy(logits, labels)` takes logits and integer labels (fused, stable);
   W550 when the input comes from `softmax`; W551 for `log(softmax(x))`; built-in `log_softmax`,
   `logsumexp`; X406 at the op that first makes NaN/Inf; no silent dtype promotion (X403).
6. **Optimizers as functions**: `p = sgd(p, g, lr=0.1)`, `p, st = adam(p, g, st, lr=1e-3)`,
   `st = adam_state(p)`, `clip_grad_norm(g, 1.0)`. No module system, no parameter registry.
7. **Data in one line**: `load_npy save_npy load_csv(path, dtype=f32) load_json`, and
   `for xb, yb in batches(x, y, size=64, shuffle=True)`.
8. **Deterministic randomness**: one counter-based Philox stream for `random.*` and tensor RNG, seeded
   with `--seed` (default 0); `random.seed(n)` reseeds; parallel kernels stay deterministic.
9. **Model kit**: `linear relu gelu layer_norm dropout(x, p, train=) embedding attention(q, k, v,
   mask=)` (fused), `conv2d` (NHWC) and `max_pool2d`, each with a shape-typed signature.
10. Later (2.1): tensor comprehensions `for i in N, j in M: expr` (Dex style); AD on typed IR;
    size specialization from profiles.
11. Later: GPU backend from the target-neutral fused IR (`device=gpu` flag only).
12. Not adopted: `jit` decorators or kernel sublanguages, runtime named-tensor metadata, NumPy rank
    promotion, `vmap`/sharding APIs, user-visible SIMD or `comptime`.

Spec `ml` section example (CI-tested):

```ptl
type Mlp(w1: tensor[f32, (784, H)], b1: tensor[f32, (H)], w2: tensor[f32, (H, 10)], b2: tensor[f32, (10)])

fn forward(p: Mlp, x: tensor[f32, (B, 784)]) -> tensor[f32, (B, 10)]
    return relu(x @ p.w1 + p.b1) @ p.w2 + p.b2
end

fn loss(p: Mlp, x: tensor[f32, (B, 784)], y: tensor[i64, (B)]) -> float
    return cross_entropy(forward(p, x), y)
end

let x = load_npy("train_x.npy")
let y = load_npy("train_y.npy")
var p = Mlp(randn(784, 128) * 0.01, zeros(128), randn(128, 10) * 0.01, zeros(10))
var st = adam_state(p)
for epoch in range(3)
    var total = 0.0
    for xb, yb in batches(x, y, size=64, shuffle=True)
        let l, g = value_and_grad(loss)(p, xb, yb)
        p, st = adam(p, g, st, lr=1e-3)
        total += l
    end
    print(f"epoch {epoch} loss {total:.4f}")
end

test "grads match finite differences"
    let p0 = Mlp(randn(784, 8) * 0.01, zeros(8), randn(8, 10) * 0.01, zeros(10))
    let xs = randn(4, 784)
    let ys = tensor([1, 0, 3, 9])
    assert_grad_close(lambda q: loss(q, xs, ys), p0)
end
```

---

## 6. Implementation plan

Rules for every work package (WP): one agent; one crate or a disjoint set of files; tests land with
the code; `cargo test` and the conformance corpus stay green on `main`; a WP that changes semantics
updates the corpus first. "Deps" must be merged first. **‖ marks WPs that can run at the same time**
(listed per wave). Interfaces that cross WPs (the `Diag` struct, AST, HIR, `ptl_rt` value API,
`builtins.toml`, typed IR) are fixed in the first commit of their owning WP and reviewed before
dependents start.

### 6.1 Waves

| Wave | WPs (all ‖ inside a wave unless noted) |
|---|---|
| 1 | F1, F2, R1a, R1b, R5, P3, M1, E1, E2, E3 |
| 2 | F3 (needs F2's `Diag` API), R2, M2, E4 |
| 3 | F4 |
| 4 | F5, F7, R3, M3 |
| 5 | F6, F8, A1, A2, R4, P1, P9, M4 |
| 6 | F9, A3, A5, A6, P2, P4, M5 |
| 7 | P5, A4, M7 |
| 8 | P6, P7, P8, P10, M6, M8, E5 |

Critical path: F2 → F3 → F4 → F7 → F8 → P4 → P5 → M6 → E5.

### 6.2 Front end and semantics (F)

**F1 — Spec page v2.** Deps: none. In: this doc §2, §3.9, §5; phase-1 `SPEC.md`. Out: new `SPEC.md`
(core), `spec/builtins.md`, `spec/ml.md`, `spec/errors.md`, `spec/tools.md`, one `.ptl` file per code
block under `examples/spec/`. Accept: core ≤ 2,500 o200k tokens (script in `scripts/`); every block
extracted; each block passes `potato spec --check` once F4/R3 land (tracked as an expected-fail list
until then); "not Python" table covers every row of 1.2 that changes meaning.

**F2 — Diagnostics v2 core.** Deps: none. In: `potato_lang/src/error.rs`, §3.1–3.4. Out: `Diag`
struct (`ptl.diag/2`), span strings, `fixes[]` with `app`, one-line text renderer, `--pretty` renderer
(Spud voice), `--format detailed`, envelopes with sorting/truncation, exit codes 0/1/2/3/4/70,
`codes.toml` skeleton with all codes of §3.4. Accept: golden tests for each renderer; byte-identical
JSON on repeated runs; one-line output of the 10 reference diagnostics ≤ 40 o200k tokens each; schema
validation of every envelope against JSON Schemas in `schemas/`.

**F3 — Parser A: lexer and expressions.** Deps: F2 (`Diag` API). In: §2.1, 2.3–2.6, 2.8 expression
forms; `lexer.rs`, `parser.rs`, `ast.rs`. Out: lexer for the full literal grammar (f-strings with
format-spec AST, `'`/`"`/`"""`, numeric literals), expression parser (precedence table of §2.4,
`// ** @ & | ^ ~ << >>`, chained comparisons, `is None`, ternary, `lambda`, comprehensions, tuples,
dict/set literals, slices with step, keyword args, method calls, `x.T`). Accept: 400 golden
expression snippets (AST dump); precedence table property tests vs CPython's `ast` for the shared
subset (generated, 10k cases); fuzzing 100k random token streams with no panic; ≥ 1 M lines/s.

**F4 — Parser B: statements, blocks, types.** Deps: F3. In: §2.1, 2.2, 2.7–2.10. Out: statements
(`let/var` with destructuring, augmented ops, `del`, `import`, `fail`, `assert ..., msg`, `test`,
`draw potato`), `type Name(...)` records, annotations incl. `T | None`, `fn(...) -> T`,
`tensor[dt, (dims)]`; indentation-vs-`end` check E122 with machine fix; error recovery that reports
every independent error and suppresses cascades (one missing `end` → one diagnostic). Accept: mutation
test of TS §2.3 re-run on the new grammar: 0% silent changes over ≥ 500 one-line slips; corpus of
missing/extra `end` cases each gives exactly one E103/E104/E122 with a fix that re-parses clean.

**F5 — Desire paths and canonical printer.** Deps: F4. In: §2.14, `builtins.toml` (R2 owns content,
F5 owns the rewrite tables), `fmt.rs`. Out: foreign-form recognizer (W510–W522, E112, E126 with fixes),
module-prefix and keyword-alias rewrites, method/function canonical form choice, new `potato fmt`
(idempotent, 4 spaces, `"` quotes). Accept: every row of 2.14 has a wrong→right golden test;
`fmt(fmt(x)) == fmt(x)` on the whole corpus; 50 Python-reflex drafts from E4 (Phase A) become clean
after `fmt` + `fix` in ≥ 90% of the accepted-form cases.

**F6 — Migrate to Yukon.** Deps: F5. In: `migrate.rs`, §2 CHANGE/REMOVE items. Out: `potato migrate`
for 1.x and 2.0-alpha (`say`, `ret`, `..`, `^`, int `/` → `//`, `{}` interpolation → f-strings, `text`
→ `str`, lowercase literals, phase-1 builtin functions → methods). Accept: all 16 examples and their
golden outputs migrate and give the same stdout under R3 (except documented semantic changes, which
the migrated code must preserve by rewriting, e.g. `7 / 2` → `7 // 2`).

**F7 — Resolver and bindings.** Deps: F4. In: §2.2, 2.9. Out: scope resolution, `let`/`var`/param
immutability (deep), E105/E107–E111/E120/E123/E124/E127–E130, W500/W501/W504/W505/W518, did-you-mean
from `builtins.toml` + the alias table. Accept: each code has wrong/right tests; E107 fix toggles
`let`→`var` and re-checks clean; check of a 20k-line generated file ≤ 20 ms.

**F8 — Type inference and checker.** Deps: F7, R2 (builtin signatures). In: §2.3–2.8. Out: HIR with
types; whole-program parameter inference; `T | None` narrowing; records/dicts/sets/tuples/fn types;
T300–T310, W507; `check --types`; `potato type-at` (`ptl.scope/2`). Accept: 300 typed/untyped programs
with expected type dumps; the Python-diff set of R5 type-checks with ≥ 80% of its functions inferred
concrete (no annotations added); T301 fix inserts a guard that re-checks clean; zero type errors on
the valid programs of the R5 corpus.

**F9 — Shape checker.** Deps: F8, M3 (op signature table). In: §2.12, §5 items 1–3. Out: symbolic dim
solver (equalities and products), broadcast rule, X400–X409 with fixes, `rearrange` patterns, axis by
name, `check --shapes`, entry guards for unknown dims (emitted into HIR). Accept: ML mutation suite
(E3): transposed weight, `(B,1)` vs `(B)` loss, wrong reduction axis, `(N)+(N,1)` → each caught
statically with both shapes in the message; the MLP example has zero shape checks inside its loop body.

### 6.3 Runtime and reference semantics (R)

**R1a — `ptl_rt` values and containers.** Deps: none. In: §2.3, 2.5, 2.6, 2.7, §4.6. Out: new crate
`ptl_rt`: 16-byte `Value`, RC/COW `list`, insertion-ordered `dict`, `set`, `tuple`, records, `str`
(UTF-8, cached scalar length, stride cache, hidden rope with flatten-on-read), structural `==`, hash,
ordering. Accept: unit + property tests (COW: mutate a copy never changes the original, 10k random
op sequences vs a naive model); `s = s + c` 10⁵ times is linear (timing ratio test at 10⁴ vs 10⁵);
`size_of::<Value>() == 16`.

**R1b — `ptl_rt` numerics and formatting.** Deps: none (parallel with R1a; owns `num.rs`, `fmt.rs`).
In: §2.4, 2.13, f-string specs §2.1. Out: Python-exact int/float ops (floor `//`/`%`, `**`, bitwise,
promotion, overflow and finite rules with `inf`), banker's `round`, shortest-round-trip float `repr`,
the format-spec engine, `repr`/`str` for all values. Accept: differential tests vs CPython 3.13 on
1 M generated (op, operands) cases and 100k format-spec cases (byte-identical output or the documented
R202/R201 fault where Python would give a big int or inf).

**R2 — Builtins library.** Deps: R1a, R1b. In: §2.11, `builtins.toml`. Out: every builtin and method in
§2.5, 2.6, 2.11 on `ptl_rt` (Philox RNG, `json`, `time`, I/O, easter eggs); `builtins.toml` complete
with signatures and purity; generator for the spec builtins page. Accept: differential tests vs
CPython for every Python-named builtin (≥ 20 cases each, including edge cases from the trap list);
RNG streams identical across runs and thread counts.

**R3 — Reference interpreter on Yukon.** Deps: F4, R2 (and F7 for resolved names). In: `interp.rs`,
AST/HIR. Out: tree-walker evaluating Yukon on `ptl_rt`; faults as `ptl.diag/2` with `stack` and
`locals`; `--tier interp`. Accept: conformance corpus (R5) 100%; every trap probe (E3) either caught or
output-identical to CPython where Yukon matches Python.

**R4 — Test runner and run JSON.** Deps: R3. In: `testing.rs`, §3.3. Out: `ptl.test/2` NDJSON
(`left`/`right`, captured output ≤ 4 KiB, `rerun`), `fails()`, `assert_close`, W502, W552;
`ptl.run/2` with limits (`--timeout`, output cap, memory cap → I700–I702), `--seed`. Accept: golden
NDJSON for 30 test files; `rerun` command reproduces exactly the failing tests; time limit kills an
infinite loop within 100 ms of the limit.

**R5 — Conformance corpus.** Deps: none (start from F1 drafts; verified as R3 lands). Out:
`tests/yukon/` with ≥ 400 cases (`.ptl` + expected stdout + expected diag JSON): spec blocks, the 16
migrated examples, trap probes, error codes (wrong/right), and a **Python-diff set** of ≥ 150 programs
valid in both Python and Yukon after mechanical `end` insertion, whose stdout must equal CPython's.
Accept: runner script reports per-tier pass rates; CPython outputs regenerated by script.

### 6.4 Agent interface (A)

**A1 — Codes, explain, fix invariant.** Deps: F2, F5. Out: `codes.toml` filled (title, summary, why,
wrong, right, fix kinds), `potato explain`, generated `codes.md` and spec errors section, CI harness
that applies every published fix in the corpus and asserts the invariant of §3.3. Accept: every code
has a CI-checked wrong/right pair; invariant holds on 100% of fixes in the corpus and on all E4 drafts.

**A2 — Outline, show, edit.** Deps: F4, F5 (printer). Out: `outline`, `show`, `edit` with selectors,
hashes, atomic writes, A600–A606, post-edit diagnostics. Accept: golden tests for each op and each A6xx
code; a failed edit never changes the file (checked with file hashes); edit + check round trip ≤ 30 ms
on a 2k-line file.

**A3 — `potato fix`.** Deps: A1. Out: fix loop (levels, `--only`, `--dry-run`, ≤ 5 passes, overlap
refusal, unified diff). Accept: on the E4 Phase A drafts, `fix` removes ≥ 90% of W/E codes that have
machine fixes, never introduces a new error, and is idempotent.

**A4 — MCP server.** Deps: A2, A3, R4, F8. Out: `potato mcp` (hand-written JSON-RPC over stdio, no new
dependencies), the 13 tools of §3.7 with input/output schemas, resources, instructions. Accept: MCP
conformance test script (initialize, list tools, call each tool, error path); Claude Code and Codex can
connect and solve 3 smoke tasks through the tools only.

**A5 — REPL protocol.** Deps: R3 (moves onto the VM after P1). Out: §3.8. Accept: golden JSON-lines
session tests; `export` output re-runs to the same bindings; failed eval leaves state unchanged.

**A6 — Docs bundle.** Deps: F1, F4, A1. Out: `potato docs`, `llms.txt`, `llms-full.txt`, `.md` twins,
`AGENTS.md` template via `potato new`, `potato spec --gbnf/--lark`. Accept: token budgets of §3.9 met;
every code block in docs runs in CI; GBNF grammar accepts the whole corpus (checked with a GBNF parser
in the test script).

### 6.5 Performance (P)

**P1 — `ptl_vm` core.** Deps: F7, R2. In: HIR, `ptl_rt`, §4.2. Out: bytecode compiler, register VM,
`match` dispatch, spans side table, faults with stacks, `--tier vm`. Accept: corpus 100% identical to
R3 (stdout, exit code, diag JSON); `fib(32)` ≤ 400 ms, `loop3m` ≤ 200 ms; Hello World ≤ 2 ms.

**P2 — Quickening and inline caches.** Deps: P1. Out: specialized opcodes with deopt, ICs for globals,
calls, fields; profile-guided superinstruction hooks. Accept: `fib(32)` untyped ≤ 280 ms; untyped
suite geomean ≥ 2x faster than CPython 3.13; corpus parity unchanged.

**P3 — Typed IR v2.** Deps: none (IR semantics come from §2.4; parallel with the front end). In:
`ptl_jit/src/ir.rs`, `verify.rs`, `refinterp.rs`, `jit.rs`. Out: IR semantics switched to Yukon (floor
`//`/`%`, `**`, bitwise, `inf` rule), records, unboxed `list[T]`, `ptl_rt` handle calls, `T | None`
lowering, tensor descriptors; reference interpreter and differential tests updated. Accept: the
crate's differential test (JIT vs refinterp) passes on 100k random typed programs; numerics match R1b
on the shared op set (same generated cases).

**P4 — HIR → typed IR lowering.** Deps: F8, P3. Out: lowering of fully typed functions; boundary
stubs (`Any → T` once at entry). Accept: ≥ 90% of functions in the typed perf suite lower; lowering
of a 20k-line file ≤ 20 ms.

**P5 — Tiered JIT in `potato run`.** Deps: P1, P4. Out: lazy compile, `opt none` → `speed` tier-up,
VM fallback, `--tier jit`, `potato race` across interp/VM/JIT/asm. Accept: differential fuzzing
(generator in `scripts/`, 1 M programs) with zero divergence; typed `fib(32)` ≤ 14 ms; typed `loop3m`
≤ 8 ms; Hello World ≤ 3 ms with JIT on.

**P6 — JIT optimizations.** Deps: P5. Out: inlining policy, bounds-check hoisting, late overflow traps,
scalar replacement of records/tuples/ranges. Accept: typed numeric suite geomean ≤ 1.5x `gcc -O2`;
`points` benchmark has 0 heap allocations in the hot loop; corpus parity unchanged.
**P6c follow-up (2026-10-10; the ≤ 1.5x gate is still open).** Leaf functions skip the stack probe and depth
update (the depth test stays exact), loops hoist list lengths and copy-on-write checks and drop negative-index
normalisation for provably non-negative indexes, constant `+ - // %` operands avoid second divisions and 64-bit
constants, inlining runs two rounds, counted loops are rotated, the cold tier uses single-pass register
allocation and the builtin signature registry parses lazily. bench/native vs `gcc -O2`: steady-state geomean
2.89x → 2.26x, whole-process `potato run` (warm cache) 3.47x → 2.95x, P6 probe geomean 4.14x → 3.30x; compile
time 44.0 → 37.1 ms over the six tasks. A sticky overflow flag was measured and rejected (+8–11% instructions).
Parity (678-program corpus also with forced early tier-up, 150,000 JIT-fuzz programs, 9,000 new loop/list
programs) shows zero divergences. Details, rejected ideas and open work:
[`potato_lang/tests/yukon_p6/measurements-3.txt`](../potato_lang/tests/yukon_p6/measurements-3.txt).

**P6d candidate (2026-10-13; production validation pending, ≤1.5x gate still open).**
Successful-path integer intervals follow guards, saved comparison operands and record fields;
loop widening and mutation invalidation preserve checked overflow. Known list lengths prove
more indexes across statements and loops. Known-sign add/sub checks use comparisons, and
positive constant multiplies of non-negative values avoid RAX/RDX clobbers. Floating-list
kernels get a separate warm-entry artifact without OSR dispatch; live tier transfers retain
their OSR artifact. Same-binary, rotated minimum-of-seven user-cycle measurements vs `gcc -O2`:
native geomean 2.35x → 2.06x, P6 probes 3.84x → 3.39x. Nbody instructions fall 724M → 410M,
fib 7058M → 6564M, points 4002M → 3002M. Broader scalar-loop entry variants and unrestricted
constant-multiply guards were measured and rejected. Candidate boundary/cache tests pass;
the shared-slot production test/parity/fuzz job is queued. Method, samples and open work:
[`potato_lang/tests/yukon_p6/measurements-4.txt`](../potato_lang/tests/yukon_p6/measurements-4.txt).

**P7 — Code cache and background compile.** **Done (implementation and correctness verification,
2026-10-10); performance acceptance remains open.** Deps: P5. Out: on-disk cache, compile threads.
Accept: JIT time ≤ 5% of wall on every perf benchmark; second run of `compile_big` spends ≤ 1 ms in JIT.
Results: 678-program interp/VM/JIT corpus parity, 10,000 JIT fuzz programs and 659 executable VM fuzz
cases with zero divergences, repeated after cache-load optimization. Compact exact IR keys, shared
immutable IR, and an aligned private mmap with batch relocation remove repeated body verification,
IR clones and Cranelift module construction on validated hits. Warm `compile_big` JIT falls from
36.320 ms median to 1.571 ms (1.196 ms best); every measured warm fixture now spends less than 1%
of wall time in JIT. The ≤ 1 ms gate and the ≤ 5% gate including cold compilation remain unmet.
Profile/perf evidence, before/after timings and repeated parity/fuzz checks are in
[`potato_lang/tests/yukon_p7/measurements-2.txt`](../potato_lang/tests/yukon_p7/measurements-2.txt);
the original measurements remain in
[`measurements.txt`](../potato_lang/tests/yukon_p7/measurements.txt).

**P8 — AOT `bake --to exe`.** **P8b implemented and correctness verified
(2026-10-10); performance acceptance remains open.** Deps: P5, P6. Yukon typed IR
to C via GCC -O3, shared static runtime, bake-time native layout/import metadata and
lazy bytecode fault replay. Borrowed parameters/views, COW-preserving moves, reusable
scalar-list regions, sticky faults, guarded ranges and affine reductions preserve
checked semantics. 678/678 interpreter/VM/JIT/native corpus parity, 14 native tests,
VM-only build and original benchmark C/Rust/Python/VM outputs verified. Owner target:
ptl <=1.0x C and <=Rust on every task. Original sizes meet 2/8 both gates
(geomean 1.073x C); long sizes meet 1/8 (geomean 0.579x C).
Every measured long C run is >=300 ms. Full SIMD acceptance is not achieved; remaining
costs include strict reductions, sticky/bounds/depth checks, list mutation/allocation,
and process startup. Full data and limitations are in
[`measurements.txt`](../potato_lang/tests/yukon_p8/measurements.txt),
with reproduction in `potato_lang/tests/yukon_p8/verify-p8b.sh` and backend details in
[`C-AOT.md`](../potato_lang/src/backends/C-AOT.md).

**P9 — asm backend on Yukon.** Deps: R3, R5. In: `backends/asm.rs`, `asm/rt_*.s`, `ABI.md`. Out:
dynamic semantics ported (Python numerics, dict/set/tuple, repr, f-strings, new codes); can split by
runtime file (ops/float, text/format, containers) into three agents after the ABI change lands.
Accept: corpus parity with R3 (only the documented 1-ULP `**` difference); `fib(32)` ≤ 66 ms; GC max
pause ≤ 5 ms at 256 MB live.

**P10 — Profiler.** **Done (2026-10-10).** Deps: P5. Out: `potato profile` (cooperative
sampling on VM and JIT, kernel timings, allocation attribution), P800–P805 notes with fixes,
`--json` and `--speedscope`. Accept: on 10 seeded slow programs, the top note names the planted
cause and its emitted fix removes ≥ 50% of the runtime. Results: 10/10 pass; seven-trial median
uninstrumented runtime reductions 52.96–99.39%, with identical stdout. Notes identify untyped
values, failed inference, boxed lists and retained bounds checks that block native speed.
Measurements, limitations and reproduction commands are in
[`potato_lang/tests/yukon_p10/measurements.txt`](../potato_lang/tests/yukon_p10/measurements.txt).

### 6.6 Tensors and ML (M)

**M1 — `ptl_tensor` kernel audit and API freeze.** Deps: none. In: `ptl_tensor/src/*`, §4.5. Out:
frozen Rust API (descriptor, views, dtypes, ops list of §2.12), SIMD dispatch, packed GEMM
microkernel, thread pool threshold, optional `blas` feature, `ptl_tensor/benches`. Accept: every op vs
a scalar reference within tolerance (property tests over random shapes incl. size 0/1 and strides);
sgemm 512 1-thread ≥ 50% of OpenBLAS; elementwise ≥ 70% of STREAM.

**M2 — Fused tile executor.** Deps: M1. Out: tile programs (≤ 32 ops), evaluator, GEMM epilogues
(bias + activation). Accept: `relu(a + b * c)` 16 M f32 is ≥ 2x faster than three unfused ops and
≥ 70% of STREAM; results bit-identical to the unfused scalar-order reference for elementwise chains.

**M3 — Tensors in the language.** Deps: R2, M1. Out: tensor values in `ptl_rt` (RC/COW buffers, views),
builtins with NumPy names and method forms, printing, `load_npy/save_npy/load_csv/load_json`, op
signature table for F9; works in R3 and P1. Accept: 150 tensor golden programs; NumPy-diff tests for
the shared op subset (values within tolerance, same shapes); X402 broadcast rule tests.

**M4 — Autodiff.** Deps: M3. Out: `grad`, `value_and_grad` over tensors, records and tuples; arena
tape; VJPs for every primitive incl. broadcast reduction; `assert_grad_close`. Accept:
finite-difference check for every primitive (f64, rtol 1e-6); repeated-use and gradient-accumulation
tests; tape memory freed after each `grad` call (RSS flat over 10k steps).

**M5 — Training kit.** Deps: M4. Out: `sgd adam adam_state clip_grad_norm batches`, `cross_entropy`
(logits, fused), `log_softmax`, `logsumexp`, X406 NaN-at-source, W550/W551, `--allow-nonfinite`.
Accept: MNIST MLP example trains to ≥ 97% test accuracy in 3 epochs; planted NaN (log of 0) reports
X406 at the exact op span.

**M6 — JIT tensor path.** **Done (2026-10-10; PyTorch CPU performance target met).** Deps: P5, M2, F9. Out: typed functions call kernels directly, fusion groups
from the IR, shape guards once at entry, in-place reuse of unique buffers. Accept: MNIST MLP epoch
≤ 1.5x PyTorch CPU (same threads); tensor op dispatch ≤ 0.5 µs; P801 reports any copy in the step.

Original full-suite verification, dispatch medians (0.150–0.176 µs), P801 results and the
initial MNIST miss (1.55x best / 1.60x median) remain recorded in
[`measurements.txt`](../potato_lang/tests/yukon_m6/measurements.txt).
The performance continuation in [`measurements-2.txt`](../potato_lang/tests/yukon_m6/measurements-2.txt)
meets the stricter ≤ 1.0x target: with two threads, MNIST takes 1.357 s best / 1.752 s median,
versus PyTorch CPU 2.235 s / 2.907 s (0.607x / 0.603x). P10 identified expensive host copies;
native-buffer SIMD Adam preserves scalar rounding and snapshots, VM finiteness checks scan
without dense tensor exports, and small-batch GEMM avoids excessive tile splitting. Profiled
allocation requests fall from 4.38 GB to 0.916 GB. All five ML training/evaluation comparisons
also pass against PyTorch CPU (0.068–0.135x best / 0.059–0.119x median); their exact timer scopes,
including PTL's additional assertions/output/sampling, and unchanged CLI timings are in the report.
All 14 PTL MNIST runs retain mean loss 0.296224 and accuracy 0.9512; all 105 unchanged ML CLI runs
retain byte-for-byte stdout parity. Tensor/runtime/VM suites, 33 selected integration tests
(including M6's nine), and ten ML example tests pass: 202 distinct cases, plus ten scalar-fallback
reruns. Existing tolerances are unchanged. The MNIST performance exception is resolved.

**M7 — Conv, pooling, attention, layer norm.** Deps: M5. Out: `conv2d` (NHWC, im2col + GEMM first),
`max_pool2d`, fused `attention`, `layer_norm`, `embedding`, `dropout` with VJPs. Accept: gradient
checks; CNN MNIST ≥ 98.5% in 3 epochs; conv2d 3×3 64→64 on 56×56 ≥ 40% of PyTorch CPU.

**M8 — ML examples.** Deps: M5 (M7 for the CNN). Out: `examples/ml/` (linear regression, MLP, CNN,
char bigram language model, k-means), each with tests. Accept: all run in CI under 60 s total on the
VPS with fixed seeds and asserted accuracy/loss bounds.

### 6.7 Evaluation (E)

**E1 — Perf suite.** Deps: none (Python/C references now; ptl versions after R3/F8). Out:
`bench/perf/` with the 20 benchmarks of 7.1 (untyped ptl, typed ptl, Python, C), harness (stdout
parity, best of 7, compile time separate, RSS, allocation counts), CI gate (regression > 10% fails).
Accept: harness runs end-to-end on today's `potato` and records baselines.

**E2 — Agent harness v2.** Deps: none. In: `bench/agents/*`. Out: per-attempt JSONL log
`{model, arm, task, sample, attempt, pass, tests_passed, codes[], foreign_forms[], unknown_names[],
fix_offered, fix_applied, tokens_in, tokens_out, wall_s, run_s, code_hash}` with all diagnostics and
first-attempt code stored; arm configs; paired bootstrap report. Accept: re-running run 1's settings
reproduces B1's table format plus the new columns.

**E3 — Task sets.** Deps: none. Out: dev/test split of the 50 tasks (20 dev, 30 held out), 15 trap
probes (`cat:trap`, LN §6.3 list updated for Yukon: value-semantics copy, `/`, negative `%`, `.5`
rounding, bare `sorted`, `input` spaces, empty `if xs`, last index, str index assignment, overflow,
`None` flow, `1e-05` printing), 15 ML tasks incl. 8 planted-bug mutations (ML §6), all with Python
references and hidden edge tests. Accept: `verify_refs.py` passes on every Python reference.

**E4 — Phase A elicitation.** Deps: E2. Out: first drafts from 5 models on the 20 dev tasks with only
a 5-line description; desire-path table (form, count, share, origin). Accept: table delivered; every
form ≥ 3% of drafts is classified accept/reject by rule 1 of LN §4 and fed to F5. Re-run after F5 and
after F1.

**E5 — Phase B and release report.** Deps: F1, F5, A3, A4, R4 (and P5/M6 for perf numbers). Out: the
ablations and gates of 7.2–7.3, `docs/research/bench-yukon.md`. Accept: report with paired confidence
intervals per model and a pass/fail line for each release gate.

**E6 — First-try pass rate (decision note).** E5 first-draft failures (Sonnet 5.5 and gpt-6.1-sol, S1+S4, 93 of 360 drafts): 68 (73%) were E108 and nothing else; all 68 reuse a name in a *sibling or ended* block (`let r` in two loops, `var row` per matrix, `for name` after a `let name` in an earlier loop, `var i` after `for i`); none was a repeat in one block or a hidden outer name. 22 were 30 s timeouts on two tasks (t26, t36) of the pre-P5 E5 binary, where a list store in a loop copied the whole list (quadratic; 32k-element sieve 42 s vs 0.01 s now); no real infinite loop and no model/CLI timeout. Three were model slips (E107 `let xs = []` then `append`, T307 on an unused `var out = []`, R201 from reading stdin twice).
*Decision, by the 7.2 rules.* E108 reuse across sibling blocks is a foreign form in >= 3% of drafts (18.9% of all drafts, 73% of failures) with one meaning (a new name that lives in its block, as in every block-scoped language and as the model's Python-style loops intend), so it is **accepted**: statement blocks are name scopes (2.2), with distinct bindings and slots, so the tiers need no change. Repeating a name in one block, or hiding an outer name, stays E108: it did not occur in any failure (1 of 775 stored drafts), it is the typo trap the rule exists for, and the two meanings (assign vs shadow) differ. E108 now says "this block or an enclosing one" and offers a `maybe` fix (`var x = ..` again becomes `x = ..`); an E123 for a name made in an ended block names that block. One spec sentence was added; the core stays <= 2,500 tokens. The single-instance slips (E107, T307, R201) are below 3%, already have pointed diagnostics, and are unchanged. Timeouts needed no new code: the current tree runs both tasks in 1 to 4 s on the VM and JIT; the guard stays 30 s.

### 6.8 Interop (I)

**I1 — Python interop.** Status: **done on the VM tier** (2026-10-10). Deps: none. Files: `ptl_rt/src/py.rs`
(all of it), small hooks in `ptl_rt/src/value.rs`, `builtins/mod.rs`, `ptl_vm` (`ops::attr`, `Callee::Value`), the
`import py` statement in `yukon/statements.rs` (desugars to `let np = py_import("numpy")`; `fmt` prints the import form),
`py_import`/`py_eval` in `builtins.toml`, codes P900–P903, `tests/yukon_i1.rs`, `examples/python/interop.ptl`, SPEC.md; I1b (2026-10-10) added `record.rs` Drop/Clone hooks,
`Tensor::is_sole_owner`, and `ptl_vm` `ops` + the handle call site.
- libpython is found and `dlopen`ed at the first Python use (no build-time link; `PTL_PYTHON_LIB`, `VIRTUAL_ENV`/`pyvenv.cfg`,
  soname list, common dirs, uv installs). A missing library is **P900** with a hint; the rest of ptl never needs Python.
- Values: `None bool int float str list tuple dict set range` convert by value (ints beyond i64 and NaN are P903). Anything
  else stays a `PyObject` record (`type`, `id`); attribute, call, method (keywords too), `x[i]`, `x[a:b]`, `len`, `for` use
  Python behavior. Handles are refcounted: the table keeps one Python reference per object and counts the live `PyObject`
  records naming it; the last record to drop `Py_DECREF`s it under the GIL (a loop of 1e6 objects stays flat, tested).
- Operators: `+ - * / // % ** @ & | ^ << >>`, unary `- + ~`, `== != < <= > >=` and `in`/`not in` on a handle (either side)
  dispatch to Python's number, rich-compare and sequence protocols; the other operand converts as for a call.
- Callbacks: a ptl function or lambda passed to Python (argument, keyword, nested in a call) becomes a `PyCFunction` whose
  `self` is a capsule owning the function value. The VM publishes itself around each Python call (`py::with_caller`), so the
  callback re-enters the same VM (nesting ptl -> Python -> ptl works). A ptl fault inside the callback is raised in Python as
  `RuntimeError` and, if it reaches ptl, comes back as the original fault (not P902). Positional arguments only; calling it
  after the ptl call that passed it returned is a P902.
- Tensors: ptl to numpy is **zero-copy** (array interface over the tensor storage; a capsule keeps a tensor clone alive as long
  as the array lives, so value semantics hold). The array is **writable when the tensor is uniquely owned** (sole `Rc`, sole
  storage, no stride-0 axis, e.g. a temporary); a shared tensor gives a read-only view (writes raise, `.copy()` to write)
  rather than a silent copy. numpy to ptl is **one copy** through the buffer protocol
  (f32/f64/i32/i64/bool, any strides; other dtypes are P903 with an `astype` hint). A 0-d array or numpy scalar becomes a scalar.
- Errors: **P901** import failure (or numpy missing when a tensor is passed), **P902** Python exception (text = `Type: message`,
  hint = traceback), **P903** value cannot cross. `--json` shows `sev:"error"`. There is no `try`; a Python exception aborts.
- Tiers: the VM runs Python calls. The JIT and native code reach them as dynamic calls on the VM (a program with `py_import`
  runs `tests/yukon_i1.rs::the_cli_runs_python_programs_on_every_default_tier` on the default tier stack).
- Gaps: attribute access, iteration and operators run without a published VM, so a callback reached from them (a property or
  `__add__` that calls a ptl function) is a P902; the VM does not move temporaries into call arguments, so in practice only
  Rust-side callers hit the writable path; numpy to tensor is not zero-copy (ptl storage is owned); the asm baker and JS/Rust/Python bakers do not support `import py`;
  one interpreter per process; tests skip without libpython/numpy.

---

### 6.9 Batteries (B)

**B1 — Batteries.** Status: **done on the interpreter, VM and JIT tiers** (2026-10-10). Deps: none. Names and meaning
follow Python so that the first guess is right (`re.sub`, `os.path.join`, `requests.get`, `csv.DictReader` as
`csv.read_dicts`). Results are plain `str`, `list`, `dict` (no classes): `re.*` returns `str | None` or lists;
`requests.*` and `subprocess.run` return dicts (`status_code ok text headers url`, `returncode stdout stderr`);
datetimes are ISO `str` in UTC. Already existed and was not duplicated: `read_file write_file read_all read_lines
input exit`, `json.loads dumps`, `time.time perf_counter sleep`, `random.*`, `math.*`. Added (57 entries in
`builtins.toml`, owner `B1`): `json.load dump`, `csv.loads dumps read write read_dicts write_dicts`, `append_file`,
`os.listdir getcwd makedirs remove rename getenv environ`, `os.path.exists isfile isdir getsize join basename dirname
splitext`, `glob.glob`, `sys.argv` (`potato run f.ptl -- a b`), `re.match search fullmatch groups groupdict findall sub
split escape`, `requests.get head delete post put patch`, `subprocess.run`, `time.strftime`, `datetime.now utcnow today
fromtimestamp timestamp fromisoformat strftime strptime weekday add diff`, `plot.sparkline bar line`.
Files: `ptl_rt/src/builtins/{batteries,batteries_time,plot}.rs` (all of it), small hooks in `builtins/mod.rs`
(dispatch, `constant`), `ptl_rt/Cargo.toml` (`regex`; `ureq`, not on wasm), resolver (`is_module` list, dotted
`os.path.*` names), `jit/lower.rs`, `interp/yukon.rs`, `backends/asm/yukon.rs` (module lists only),
`vm/yukon_cli.rs` + `testing/cli.rs` (`--` program arguments). Tests: `potato_lang/tests/yukon_b1.rs` (each program on
all three tiers; HTTP against a local server thread). Rules: every failure (I/O, network, bad regex, bad date, timeout) is
R218; a non-2xx reply or a nonzero exit does not abort. Limits: the `regex` crate has no lookaround or backreferences;
`os.listdir`/`glob.glob` results are sorted; `datetime` has no time zones (UTC only); the PNG has no text and is stored
uncompressed; `import csv` (etc.) always means the builtin module, so a local `csv.ptl` is shadowed; the native asm
backend does not call any module function yet (not even `json.*`), so these builtins reach it only through the same
generic runtime-call path when that backend grows module calls; `--` program arguments are not read by `--tier interp`.

**B2 — Batteries, round 2.** Status: **done on interpreter, VM and JIT** (2026-10-13). Adds 19
entries owned by `B2`: `hashlib.md5 sha1 sha256 sha512` return
hex digests from one UTF-8 string; `base64.b64encode b64decode urlsafe_b64encode urlsafe_b64decode` take
and return UTF-8 strings (decode rejects invalid and non-UTF-8 data); `uuid.uuid4` returns canonical
version-4 UUID text; `logging.basicConfig` and `debug info warning error` write level-tagged messages
to stderr; `shutil.copy rmtree which`, `tempfile.mkdtemp`, and `os.walk` add common file helpers.
`os.walk` returns a materialized depth-first list of `[root, dirs, files]` rows with sorted names.
Runtime failures use R218. Added hooks for the resolver, JIT lowering, and asm module spelling;
interpreter dispatch goes through the shared runtime registry. Tests are in
`potato_lang/tests/yukon_b2.rs` and run each program on interpreter, VM and JIT. Compression is
skipped because ptl has no bytes value; sqlite3 is skipped because rusqlite is not cached locally and
the bundled native build cannot be assessed as a reasonable shared-slot build; argparse is skipped
because B1's `sys.argv` already provides the argument vector. The optional pathlib-lite helpers were
not added because these path operations are already covered by `os.path`.

## 7. Benchmark and evaluation plan

### 7.1 Performance suite (`bench/perf/`, CI)

| Benchmark | Stresses | Size |
|---|---|---|
| `fib` | calls, int add/compare | 32 |
| `loop3m` | loop, int `%` | 3 M steps |
| `sum_floats` | float loop, finite checks | 10 M |
| `sieve` | `list[bool]`, bounds checks | 10 M |
| `nbody` | float math, records | 1 M steps |
| `spectral_norm` | nested loops, float `/` | n = 1000 |
| `mandelbrot` | float, branches | 1000² |
| `binary_trees` | allocation, RC | depth 16 / 18 |
| `points` | record create/use (scalar replacement) | 10 M |
| `richards`, `deltablue` | untyped records, calls, ICs | classic |
| `text_build` | `s = s + chunk`, f-strings | 10⁵ / 10⁶ |
| `word_count` | dict, `split`, hashing | 10 MB |
| `json_roundtrip` | `json.loads/dumps` | 5 MB |
| `boundary` | typed fn called from untyped loop | 10 M calls |
| `matmul` | `@` f32 | 32, 128, 512, 1024 |
| `elementwise` | fused `relu(a + b * c)` | 16 M f32 |
| `reduce` | `sum`/`max`/`argmax` with `axis=` | 4096² |
| `mlp_step` | MNIST MLP fwd + grad + Adam | batch 64 |
| `startup` | Hello World wall | — |
| `compile_big` | parse + check + JIT, generated file | 20k lines |

Rules: pin CPU features and thread counts; check stdout parity before timing; best of 7 and median,
compile/JIT time separate, peak RSS, allocation counts; publish raw numbers; the VPS is shared, so gate
on > 10% regressions and also record instruction counts (`perf stat`) when allowed. Each
semantics-cost row of SS "What to measure" (checks proven redundant vs kept, unique vs shared buffers,
`list[int]` vs untyped, scalar FMA exactness) is a CI benchmark.

### 7.2 Agent evaluation (`bench/agents/`)

- **Baseline (B1):** Sonnet 5.5, phase-1 ptl: 72% first try vs 100% Python; final 100% vs 100%;
  1.47x total tokens; 2.2x first-try completion tokens.
- **Models:** Claude subagents (Opus 5.5 at low effort, Sonnet 5.5, Haiku 5.5), Codex with GPT-6 Luna
  high (Luna xhigh for agentic runs), at least two opencode models incl. one small/quantized model.
  3 samples per task × arm × model; tool default temperatures.
- **Modes:** one-shot (spec + task, no tools); check loop (≤ 3 `check --json`/`test --json` rounds);
  full agent (CLI or MCP tools, ≤ 5 runs).
- **Arms (Phase B, held-out tasks only):** S1 spec v2 · S4 S1 + "not Python" table · S5 core length
  0.8k / 1.5k / 2.5k · F0/F1/F2 diagnostics without hint+fix / hint only / hint + fix + `potato fix` ·
  ED text edits (`str_replace`) vs `ptl_edit` · DG `concise` vs `detailed` · L `end` + checked indent
  vs indent-only front-end flag (quantification only) · P Python reference, same model and tools.
- **Metrics:** first-try pass, pass within k rounds, rounds to pass, gap to Python per model, tokens to
  pass (in + out, failed tries included), error mix by stage (syntax / name / type / runtime / wrong
  output), fix acceptance and fix-to-pass rate, silent-trap rate, ML-mutation catch rate (static /
  runtime-with-fix / silent).
- **Statistics:** paired by task; paired bootstrap 95% intervals (or mixed-effects logistic with task
  and model as random effects); with ~30 held-out tasks × 3 samples, differences under ~10 points are
  reported as not significant. Spec text and `potato` version are hashed into every log line.
- **Pre-registered decision rules:** accept a foreign form if ≥ 3% of Phase A drafts and one meaning;
  ship the shortest spec arm within 2 points of the best; keep the "not Python" table only if S4 ≥ S1
  for most models; keep `concise` default unless `detailed` wins pass-within-3 by ≥ 5 points; make
  `ptl_edit` the documented default only if ED shows fewer failed edits at equal pass rate.

### 7.3 Release gates for 2.0.0 "Yukon"

| Area | Gate |
|---|---|
| Agent, one-shot | first-try pass ≥ 90% on held-out tasks for Sonnet 5.5 and GPT-6 Luna high, and within 8 points of Python for every model |
| Agent, check loop | final pass ≥ Python − 2 points for every model |
| Tokens | tokens to pass ≤ 1.25x Python; first-try completion tokens ≤ 1.2x Python (from 2.2x) |
| Traps | silent-trap rate 0% (every trap caught statically, caught at runtime with a fix, or Python-identical) |
| ML mutations | ≥ 90% caught statically or at runtime with a pointed fix; 0 silent wrong trainings |
| Correctness | corpus 100% on interp, VM, JIT and asm; 1 M fuzzed programs with no tier divergence; fix invariant 100% |
| Speed | every "2.0 release" row of 4.7 met, or the miss is listed in the release notes with the measured number |
| Spec | core ≤ 2,500 tokens; every block CI-tested |

## 9. WP notes

### W-PKG — Packages

Minimal secure package manager in `potato_lang/src/pkg.rs` (tests: `tests/pkg.rs`, local git and path deps only).
- `potato.toml`: `[package]` name, version, edition; `[dependencies]` as `name = { git = "url", rev = "sha" }` or `{ path = "dir" }`.
- `potato.lock`: per package name, version, source, resolved commit, `sha256` of the tree (sorted paths plus contents, `.git` excluded, symlinks refused), direct deps.
- `potato add <git-url|path>[@rev]` pins the full commit, then installs. `potato install [--locked]` fetches into `~/.cache/potato/pkgs/<sha256>` (override `POTATO_PKG_CACHE`), verifies every hash, and refuses on mismatch (source change or cache tamper). `potato tree`. All three take `--json`.
- `import name` falls back to the lockfile when no sibling `name.ptl` exists; the cached tree is re-hashed on each resolve. Entry file: `name.ptl`, else `lib.ptl`, else `main.ptl`.
- Supply chain: nothing is executed at install (no build scripts; git runs with hooks off, no prompts, `.git` stripped). Git dependencies may not declare path dependencies.
- Editions (W-EDIT): `edition = "2026"` in `potato.toml`, or `# edition: 2026` in a file's leading comments (the header wins); the resolver records it per file and refuses unknown editions (E130). Stability promise: every edition this compiler lists as supported keeps building with unchanged meaning, a breaking change ships only in a new edition, an edition is deprecated for at least two years before removal, and packages of different editions link together because each file is compiled under its own. `potato migrate --edition [N]` is the hook that will rewrite code to a newer edition (a no-op while 2026 is the only one).
- Not yet: registry, semver ranges, signing, SBOM, vendoring, `potato audit`.

### W-TOOL — LSP

`potato lsp` (`potato_lang/src/lsp.rs`, tests: `tests/yukon_lsp.rs`; VS Code client: `editors/vscode/`). Hand-written JSON-RPC 2.0 with `Content-Length` framing on stdio, no new dependencies, same style as `potato mcp`. It adds no analysis of its own; every answer comes from the code the CLI uses.
- Sync: full text on `didOpen`/`didChange`. Open buffers overlay the disk when imports load, so a change in one file is seen by its importers.
- Diagnostics: `check_typed_with_loader` output as `publishDiagnostics` on open and change. The diagnostic `code` is the existing E/W/P code, `message` is `msg` plus `hint`.
- Code actions: each non-placeholder `Fix` on a diagnostic touching the cursor range becomes a `quickfix` whose `WorkspaceEdit` is the fix's own edits (the first machine fix is `isPreferred`); `source.fixAll` runs the guarded `agent::fix::prepare` loop and returns one whole-document edit.
- Hover: inferred type of the binding (`let n: int`, `fn f: (int) -> int`) plus the one-line `doc` from `builtins.toml` for builtins and methods; user `fn`/`type` hover adds the outline doc. Falls back to the expression type.
- Definition: references to the binding's name span; `import m` and `m.member` jump into the module file.
- Symbols: `agent::outline_source` (`fn` 12, `test` 6, `type` 23). Formatting: `fmt::format_yukon` as one whole-document edit, none on a parse error.
- Completion: the `type_at` scope view (locals with types, builtins with signature and doc, keywords). After `.`: module members, record fields, or methods filtered by the receiver type; the buffer is re-analyzed with the half-typed member removed so incomplete code still resolves.
- Positions are LSP (0-based, UTF-16) at the edge and Yukon (1-based, scalar columns) inside. A handler panic becomes `-32603`; the server stays up. `shutdown` then `exit` exits 0, `exit` alone exits 1.
- Not yet: incremental sync, workspace-wide references/rename, semantic tokens, signature help, DAP.

### W-THREAD — Threads

Isolate-style threads in `ptl_rt/src/thread.rs` (VM runner: `potato_lang/src/vm/threads.rs`; tests: `tests/yukon_threads.rs`). Data-race-free by construction, with no cost on single-threaded code: nothing runs unless a program calls `spawn`, `par_map`, `chan` or a handle method.
- Surface: `spawn f(args)` (parser sugar for `spawn(f, args)`) returns a handle; `h.join()` returns the result. `chan()` returns `(send, recv)`: `tx.send(v)`, `tx.close()`, `rx.recv()` (blocks; `None` once closed and empty), `rx.try_recv()`. `par_map(f, xs)` keeps input order; `par_for i in xs ... end` is `par_map` over a body hoisted to a top-level function of `i` (its return is ignored; `break` is an error).
- Boundary: a value becomes a `Packet` (`Send`). A uniquely owned list (RC == 1) is moved apart; everything else is deep-copied; text is copied once into an `Arc<str>`; a tensor shares its (already atomic) storage read-only, and a write copies first. So the non-atomic `Rc` counts never leave their thread. Python handles cannot cross (R221).
- Threads run on a process-wide worker pool (idle workers are reused; a new one starts when all are busy or blocked). Each worker builds the program from source once and keeps its own `ptl_vm::Vm` warm in a thread-local, keyed by program; a spawn or `par_map` item only restores the globals. Bytecode is not shared between workers: it holds `Rc`s and compiles lazily through closures over the `Rc` syntax tree, so a frozen `Send` form was not practical. `PTL_THREADS_COLD=1` disables the reuse (old rebuild-per-start behaviour) for measurements; see `tests/yukon_threads/measurements.txt` (warm spawn about 2 ms to 0.03 ms on a small program; 150 ms to under 1 ms for 300 functions). Under the JIT tier, workers install the same typed native executor as the parent. Each runner owns a thread-safe cache of finalized cold/speed artifacts, with one `OnceLock` compilation/loading decision per reachable group and tier; workers call shared code concurrently without holding that cache lock. Each worker owns its tier countdowns, function table, host context, globals, native arguments/list blocks and diagnostic replay. OSR installs the shared speed artifact into that worker’s own function table; code owners remain alive through every native frame/continuation. String literals become pure native imports backed by each worker’s own cached `Rc<Value>` handles; their text is part of the immutable IR/cache identity. Executable code and relocation tables contain no thread-owned value pointers, and literal calls need no shared lock or allocation. A persistent speed-cache hit enters directly without a cold compile or OSR. `PTL_THREADS_JIT=0` keeps workers on bytecode for comparisons, independently of the parent JIT; `PTL_THREADS_COLD=1` still disables worker-VM reuse but preserves compile-once code sharing. See `tests/yukon_threads/measurements-2.txt` and its `measure-jit.py` harness for warmed numeric map, typed reduction, serial JIT and spawn measurements. Module globals are copied at spawn time; every `par_map` item starts from that same copy, so results never depend on scheduling. The interpreter tier answers R221.
- Output of a thread is buffered and written by the parent at `join` (for `par_map`, in input order), so it never interleaves and works with `--json` and the execution worker. `input()` in a thread sees end of input.
- Faults: a fault in a thread ends only that thread and re-raises at `join` (or at the `par_map` call, for the lowest failing index) as R220, with the thread's own diagnostic as JSON in the hint. A second `join` is R221.
- `PTL_THREADS=n` (default: CPU count) caps the threads that run at once; a thread that waits in `join`, `recv` or a nested `par_map` gives its slot back, so waiting cannot deadlock the cap. `par_map` results are identical for every `n`.
- Deadlock: each program has a thread group. When every live thread waits in `recv`, `join` or `par_map` and none of the awaited events can happen (queue empty and open, thread unfinished), the waiters get R221 `deadlock: ...` (checked every 20 ms while blocked, exact, no timeouts). A thread blocked on something outside this set (for example a long computation elsewhere) is never mistaken for a deadlock.
- Not yet: select over channels, shared mutable state, thread-local random seeds (a thread starts at seed 0), `async`.


### W-FFI — C ABI interop

Implemented (ffi, 2026-10-13): all 9 `yukon_ffi` integration tests pass on the default build;
all 6 diagnostic registry tests pass. C and Rust consumers call the generated static library.

Design (ffi, 2026-10-13): declarations are top-level, explicitly name the library and symbol,
and keep the usual `end`. There is one spelling for a foreign declaration and one for an export:

```ptl
extern "m" fn c_sqrt(x: float) -> float = "sqrt"
end
print(c_sqrt(9.0))

export fn ptl_add(a: int, b: int) -> int
    return a + b
end
```

- ABI types: `int`/`i64` = `int64_t`, `float`/`f64` = `double`, `bool` = C `_Bool`,
  `i8 i16 i32 u8 u16 u32 u64 usize`, `ptr` = `void*`, `str` = `const char*`, and `None` =
  `void` (return only). Widths describe the boundary; ptl still evaluates integers as i64.
  Out-of-range inputs and unsigned returns greater than i64::MAX are errors, never truncations.
  C float results must be finite; NaN/Inf is P912.
  All parameters and returns must be annotated; no defaults, varargs, aggregates or overloads.
- Library `"c"`/`"m"` selects libc/libm; a bare name selects `libNAME.so` at runtime and `-lNAME`
  at link time. An explicit path loads/links that file. Symbols use their unmangled C names;
  C++ must expose `extern "C"` wrappers. Libraries stay loaded for the process lifetime.
- Input strings are temporary, NUL-terminated UTF-8 copies, borrowed only during the call.
  Interior NUL is rejected. Returned `str` pointers must be non-null, valid NUL-terminated UTF-8;
  ptl copies them immediately and never frees C-owned memory. Declare nullable/owned C pointers
  as `ptr`, test against zero, and use the library's own release function. C must not retain
  temporary input strings. Exports borrow C strings and copy them into ptl; returned exported
  strings are allocated copies released by `ptl_ffi_string_free` from the generated header.
- `ptr` is an opaque address carried in a ptl int (zero is NULL). `ffi_buffer(size)` allocates
  a zeroed byte buffer; `ffi_write(ptr, offset, list[int])`, `ffi_read(ptr, size)` and
  `ffi_free(ptr)` manage ptl-owned buffers. Bounds and bytes are checked for these helpers.
  C receives the address unchanged and may mutate the buffer; allocation lasts until explicit
  `ffi_free`, which accepts only a live ptl-owned buffer. Raw foreign pointer lifetimes belong
  to the C library. No implicit aliasing of ptl lists/tensors across this boundary.
- Parser desugaring produces an ordinary typed function with a private foreign-call builtin,
  so the existing resolver, interpreter and bytecode call paths apply. Runtime calls use
  dlopen/dlsym and a small x86-64 SysV register/stack trampoline, with no libffi dependency.
  JIT lowering marshals arguments and emits a call to the resolved native function address;
  AOT emits a C prototype plus a direct symbol call and links the declared libraries.
  Both native paths record foreign results for diagnostic replay so effects happen once.
- `potato bake source.ptl --to lib -o libname.a` produces a static library and `libname.h`.
  Every `export fn` must be fully typed and compile natively; unsupported exports fail rather
  than silently becoming VM wrappers. The header supports C/C++ and Rust's C ABI. Export faults
  abort the calling process with a diagnostic; successful calls return plain C values.
  Top-level statements do not run on library load. Exported functions cannot depend on mutable
  module state. The archive bundles the runtime; system libraries listed in its header must
  be linked by the consumer. Each calling thread keeps a library runtime across export calls
  (including RNG state and monotonic clocks). Link foreign dependencies before the archive
  using the no-as-needed flags in its header, so weak runtime symbols cannot shadow them.
- Limits: Linux x86-64 SysV initially, at most 32 foreign arguments; no variadic calls,
  structs/unions by value, f32/long double, C++ name mangling, callbacks (including qsort),
  shared-library export target, or sandboxing of arbitrary native code. A wrong C signature,
  invalid pointer, C crash or retained temporary pointer is outside ptl's checked semantics.
  Diagnostics P910–P913 distinguish declaration errors, library/symbol loading, boundary values
  and export eligibility. Tests cover libc/libm, a gcc-built library, every tier, and a C caller.

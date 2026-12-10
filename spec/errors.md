# PotatoLang (ptl) Yukon: error codes

<!-- Generated from potato_lang/codes.toml by scripts/codes.py. Do not edit. -->

One line per code. `potato explain CODE` gives why, wrong/right examples and fix kinds.

## E — syntax and names

- E100 Any other syntax problem.
- E101 A token that cannot go here.
- E102 Text that never ends, or a bad escape in text.
- E103 A block (if, while, for, fn, test) never gets its `end`.
- E104 An `end`, `elif` or `else` with no matching block.
- E105 A call to a function that does not exist (did-you-mean).
- E106 A call with the wrong number of arguments.
- E107 Changing a `let` or a parameter (deep: also items, fields and in-place methods).
- E108 Making the same name twice in one block, or hiding a name of an enclosing block.
- E109 Assigning a name that was never made with `let`/`var`.
- E110 `break` or `continue` outside a loop.
- E111 `return` outside a function.
- E112 Phase-1 or another language's syntax with one meaning (`{}` blocks, `;`, `===`, `++`).
- E113 A line that is not a statement (a bare value or an unknown word).
- E114 A keyword used as a name.
- E115 A number that cannot be read (too big, or a name that starts with a digit).
- E116 A single `=` where a comparison was meant.
- E117 Retired in Yukon: chained comparisons have Python meaning.
- E118 A function defined twice, or not at the top level.
- E119 A `test` block that is not at the top level, or has no name.
- E120 Assigning a loop variable.
- E121 A statement-only call (`exit`, `clear`, `time.sleep`) inside an expression.
- E122 A block body is not 4 spaces deeper than its header, `end` does not align, or a tab is used.
- E123 A name (not a call) that does not exist (did-you-mean).
- E124 A bare call to a pure builtin whose result is thrown away (`sorted(xs)`).
- E125 Reserved.
- E126 `class`, `try`, `with`, `yield`, `async`, `while ... else`, `if __name__ == ...`.
- E127 A keyword argument the function does not have.
- E128 A positional argument after a keyword argument.
- E129 A field or parameter name used twice.
- E130 An `import` of a file that does not exist or is not allowed, or an unsupported `edition`.
## R — runtime faults

- R200 Any other problem while running.
- R201 Division or modulo by zero (int or float).
- R202 Int overflow, a non-finite result from finite operands, or NaN.
- R203 A name with no value at run time.
- R204 A local read before its `let`/`var` ran.
- R205 An index outside the list or str, or not an int (names index and length).
- R206 Wrong type for an operation or builtin (dynamic code).
- R207 A condition that is not `True`/`False` (dynamic code).
- R208 Recursion deeper than the call limit, or a value nested deeper than 256 containers in a walk that recurses (`<`, `hash`, thread and tool packets).
- R209 An `assert` was false (carries `left`/`right` for `==`).
- R210 `input()` with no more input.
- R211 `xs.index(v)` or `xs.remove(v)` with `v` not in the list.
- R212 An empty list or str where items are needed (`min([])`, `xs.pop()`).
- R213 Math with no real answer (sqrt of a negative, range step 0).
- R214 `d[k]` with `k` not in the dict.
- R215 `None` used as a value (dynamic code).
- R216 The program called `fail(msg)`.
- R217 A conversion that cannot work (`int("x")`).
- R218 File not found or another I/O problem.
- R219 `json.loads` got text that is not JSON.
- R220 A spawned thread or a `par_map` call stopped with a fault; it is re-raised at `join` (or at the `par_map` call) with the thread's own JSON diagnostic in the hint.
- R221 A thread or channel was used wrongly: joined twice, sent on a closed channel, a value that cannot cross threads, or threads on a tier without them.
- R222 A sandboxed program used a side effect its capability policy does not grant (host files, environment, subprocess, network, Python/FFI, threads).
- R223 A sandboxed program used up its fuel budget (loop iterations and calls, in the VM and in native code).
- R224 A sandboxed program's live heap (strings, containers, tensors, virtual files) passed its memory budget.
- R225 A sandboxed program ran longer than its wall-time budget, slept past its virtual sleep budget, or was cancelled by its host.
- R226 A sandboxed program printed more than its output budget.
## T — types

- T300 A value of one type where another is expected (expected/found).
- T301 A `T | None` used as `T` before an `is None` check.
- T302 A record field that does not exist (did-you-mean).
- T303 A builtin called with an argument of the wrong type.
- T304 The `return`s of a function give types that do not join.
- T305 A union other than `T | None`.
- T306 A dict key or set item that is not hashable (a list).
- T307 An empty `[]`/`{}` whose element type nothing fixes.
- T308 A non-bool condition where the type is known (no truthiness).
- T309 Assigning into a str by index.
- T310 A lambda or fn value with the wrong number of parameters.
## X — tensors

- X400 Tensor shapes that must be equal are not (both shapes shown).
- X401 `a @ b` where the inner dims differ.
- X402 Shapes outside the strict broadcast rule.
- X403 Mixed dtypes in one op.
- X404 An axis outside the tensor's rank, or an unknown dim name.
- X405 `grad(f)` where `f` does not return a scalar.
- X406 A tensor op made NaN/Inf from finite inputs.
- X407 A view used after its parent was written, or outliving the op.
- X408 `reshape` to a shape with a different element count.
- X409 A bad `rearrange` pattern.
## W — warnings

- W500 A name that is made but never read.
- W501 Code after `return`, `break`, `continue`, `fail` or `exit`.
- W502 A `test` block with no `assert`.
- W503 The file is not in `potato fmt` form.
- W504 A `var` that is never assigned again (use `let`).
- W505 A copy is changed but never read (aliasing reflex).
- W507 An unannotated parameter gets several types from its call sites.
- W510 A trailing `:` on a block header.
- W511 `def f(x):` instead of `fn f(x)`.
- W512 `'text'` instead of `"text"`.
- W513 `true`, `false`, `none`, `nothing` instead of `True`, `False`, `None`.
- W514 `np.`, `numpy.`, `torch.`, `F.`, `sys.` prefixes.
- W515 `import math`, `import numpy as np`, `from x import y` of builtin modules.
- W516 `dim=`, `keepdim=`, `Optional[T]`, `T?`, `Callable[[A], B]`, `float32`.
- W517 `x == None` instead of `x is None`.
- W518 `global x` and `pass` are not needed.
- W519 `"{}".format(x)` instead of an f-string.
- W520 `raise E("m")` instead of `fail("m")`.
- W521 `else if c` instead of `elif c`.
- W522 `&&`, `||`, `!x` instead of `and`, `or`, `not x`.
- W550 `cross_entropy` takes logits; the softmax is applied twice.
- W551 Use `log_softmax(x)` (stable).
- W552 A test uses randomness without `random.seed`.
## A — agent interface

- A600 The edit target does not exist (closest names listed).
- A601 `old_text` matches more than once (count and symbols listed).
- A602 `if_hash` does not match the symbol's current hash.
- A603 The edited file does not parse; nothing was written.
- A604 The edit adds errors under `require: "check"`; nothing was written.
- A605 Two edits in one request overlap.
- A606 A selector that cannot be read.
## I — limits and internal

- I700 The program ran longer than the time limit.
- I701 The program printed more than the output limit.
- I702 The program used more than the memory limit.
- I703 The checker hit its recursion limit.
- I799 A bug in potato itself (exit code 70). Please report it.
## P — performance notes

- P800 A hot function runs boxed because a type is `Any` (names the source).
- P801 A write copied a big value whose storage was shared.
- P802 An op stops loop fusion of tensor kernels.
- P803 A list grows one item at a time in a hot loop.
- P804 A dynamic-to-typed boundary check repeats in a hot loop.
- P805 A non-contiguous view was copied for a kernel.
- P900 libpython could not be loaded at run time (nothing links it at build time).
- P901 An import of a Python module that Python cannot import.
- P902 A Python call raised; the text is the Python exception, the hint its traceback.
- P903 A value cannot cross the ptl/Python boundary (record, function, NaN, int over 64 bits, numpy dtype without a tensor type).
- P910 A C ABI declaration has an invalid or missing signature.
- P911 The C library or named symbol could not be loaded.
- P912 A C boundary value has the wrong width, string encoding, or buffer lifetime.
- P913 An exported function cannot be baked to the requested C ABI library.

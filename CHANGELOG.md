# Changelog

## 2.0.0 "Yukon" (2026-10)

The one built for agents. PotatoLang 2.0 is a breaking release: the language got smaller and
stricter so that an AI agent (or a human in a hurry) writes the right program on the first try,
in the fewest tokens, with exactly one way to write each thing. The jokes stayed.

### Work packages (WPs) done

- **Complete Python 3.13 in the sandbox.** A new crate, `ptl_py` (no `unsafe` code), is a full
  dynamic Python engine: inheritance, descriptors, metaclasses, special methods, generators,
  `async`, `match`, closures, big integers, exception groups, tracebacks and more than 110 standard
  library modules, all under the same policy, budgets, receipts, workspaces, snapshots and forks.
  Objects are shared by reference, as in Python. The typed engine still runs a program when an
  analysis proves that both give the same result, so typed loops keep their JIT speed. Earlier
  versions ran every Python program with value semantics (`b = a` made a copy); that is gone.
  A denied capability (`R222`) and a spent budget (`R223` to `R226`) still cannot be caught.
  `potato check --dialect py`, `check_code` and the editor take their syntax rules from the full
  engine, so correct Python no longer gives false errors. The engine is compared with CPython
  3.13.5 on recorded case programs, and with random programs.
  A traceback of an exception group shows the tree of its members.

- **Machine code for the full Python engine.** Hot loops, functions and generators of the full engine
  are now compiled with Cranelift while the program runs: calls, methods, attributes, `super()`,
  properties, `with`, containers and numbers. The code is made for the types a program really uses
  and goes back to the interpreter when they change. Output, errors, tracebacks and fuel are the same
  with and without it. The compiler works on background threads, so short programs start as fast as
  before. `--no-jit` (`jit: false` in a policy) turns it off, and builds without the `jit` feature do
  not contain it. The new crate `ptl_pyjit` holds the `unsafe` code this needs; `ptl_py` itself still
  has none. Many built-in functions and text methods are faster too, `dict.popitem()` takes constant
  time, and `__context__` of exceptions that pass through built-in functions is now correct.
  A program pays for the compiler only after it has done enough work itself, so short programs do not
  get slower.

- **`potato verify`: tests with made inputs for plain Python.** Functions named `prop_*` run with
  inputs made from their annotations, and a failure is made as small as possible and can run again
  from its `replay:` line. A small finite set of inputs runs completely. `@requires` and `@ensures`
  are contracts, classes of `Model` are checked in every state, `async` tests run with other orders
  of the ready tasks, and `--mutants` lists the changes to the code that no test finds. A file is loaded once
  and every test gets its own copy of that sandbox, so tests share nothing, a file with hundreds of tests
  stays fast, and an endless loop or a denied capability stops one test and is reported with its inputs. The Python module is `ptl_verify`; it also works in `potato sandbox` and in the browser.
- **Proofs.** After the random cases, `potato verify` looks for a proof that a property holds for every input, also
  for whole numbers of any size: `proved for every input`. It follows each path of the code with unknown numbers and
  solves what is left. A loop that starts with `assert` uses these as its invariant. The search can also end with an input that
  fails. `--prove` searches longer and says why there is no proof: floats, text and long lists are outside of it.
- **Models say what happens in the end, and compare with the real code.** `eventually`, `waits` and `fair` in a
  `Model` find runs that never come to a good state. With `real`, `do` and `view`, every move of the model also runs in the
  real code.
- **Tests that an edit cannot change do not run again.** They show `(saved)`. The key of a result covers the
  code that the test can reach, the flags and the program itself. `--no-cache` runs everything.
- **`potato effects`: what each function can touch, without a run.** Files, network, environment, processes, clock,
  random numbers and more, also through other functions, objects and decorators. `--allow` and `@needs(...)` make it a check.
- **`potato guide` and an agent skill.** `skills/ptl/SKILL.md` with cards for tests, traps and limits is in
  the repository and in the binary. The web site has a start page with live demos; the playground
  is now `playground.html`, and old links to shared programs still work.
- **`ast` is closer to CPython.** `-1` is a `UnaryOp`, an f-string without values stays a `JoinedStr`, and
  `ast.unparse` and `ast.dump` give the same text as CPython 3.13 for the library files that we compared.
- **Type parameters keep their bounds.** `def f[T: str]`, constraints, defaults, `*Ts` and `**P` work, and the
  values are made on first use. An f-string can have strings with its own quotes inside.
- **Dates are faster.** `datetime` plus or minus `timedelta`, and `timedelta(...)`, are one step in the engine.
- **Type annotations work as in CPython in more places.** `typing.get_type_hints` evaluates annotations that
  are text, also inside other types, with the names of the class or function they come from. The classes of
  `collections.abc` take types (`Sequence[int]`, `Callable[[int], str]`), annotations in a function or class
  can name what is defined there, and `from __future__ import annotations` keeps the full text.

- **Closer to CPython in rare cases.** Sets iterate in CPython's order also after keys were removed.
  Exceptions get the right `__context__` when they are raised again, thrown into a generator or raised
  in a handler of a coroutine. `!=`, reflected operators of subclasses, `__getattribute__` of
  metaclasses, `locals()` and `eval` in comprehensions, `sum`, `any`, `all`, `min`, `max` and
  `str.join` over generator expressions, `%` formats, `complex` formats, slices of huge ranges, `csv`
  and `sorted` with keys that change the list now give the same results and the same error texts.
  `except*` raises the errors of its handlers together, a deleted global name stays deleted, and a slice
  with an `int` subclass as a bound no longer ends the process.
  The name of `except ... as name` goes also when the handler raises, `close()` of a generator closes what
  it delegates to and gives back its value, operators ask built-in and own methods in CPython's order,
  dicts that change under an iterator behave the same, and wrong `match`, `:=` and `global` statements
  are syntax errors. New: `sys.exception()`, `tb_next`, `tb_frame`, `anext` with a default, `|` of
  `ChainMap` and `UserDict`, and objects from `__prepare__`.
- **Tighter limits.** The price of `s += text` depends only on the lengths, so fuel is the same on every
  run; work on very long texts stays under the clock; memory and depth limits also hold inside machine
  code; and copies of a session no longer share compiled code.

- **`check` agrees with the full engine.** `potato check --dialect py` accepts methods that only the
  full engine knows (`str.encode`, `str.rpartition`, `int.bit_length` and others), and it no longer
  runs forever on `:=` in the element of a comprehension.

- **One result value for every host.** The receipt, `run_value`, the C ABI, Python, Node.js and
  workspaces give the same value for the same program. NumPy arrays arrive as nested lists and
  NumPy scalars as numbers; a result with `inf` or `NaN` is text, so a receipt is always valid
  JSON. Integers beyond 2^53 are exact: a `bigint` in Node.js, `int` in Python. In the Python
  package a `SandboxError` can be raised again and pickled, receipts have `stderr`, and a host tool
  that calls its own sandbox gets `A606`.

- **Stronger sessions.** Views of NumPy arrays keep their shared data in snapshots and forks, a
  failed turn changes nothing in either engine, finalizers run once and in the turn that drops the
  object, and a generator stays usable after a depth error.

- **A faster full engine.** Matrix products use the SIMD kernels of the tensor library (same
  bits), rows from JSON and CSV share their keys, and calls, attribute access, loops over pairs (`zip`, `enumerate`,
  `items()`), copies of dicts and small allocations cost much less than in the first version of the
  engine, and `typing`, `contextlib`, `statistics` and `decimal` import about three times faster.

- **Honest latency numbers.** A thread keeps its last compiled programs, so the same source text
  runs again without a parse. The sandbox benchmark now gives each `eval` a new source text and
  reports the repeated one in its own row.
  Programs that need the full engine are slower than on the typed engine of the versions before:
  the measurements have rows for classes and text, where warm CPython is faster.
  The security matrix tests real Python behaviour: `mkdtemp()` works in the virtual files, so
  the row asks for a directory on the host; `py_import` and `plot` rows use PotatoLang syntax.

- **Python classes, more of the standard library, a sandbox playground.** The Python dialect
  lowers classes with `__init__`, methods, `@staticmethod` and class attributes to a record plus
  functions (`__init_C`, `C__method`); objects stay values (`b = a` copies), and a method that
  changes `self` writes the new object back at the call (`c.inc()`, `xs[0].inc()`,
  `self.child.inc()`). Inheritance, metaclasses, `@property`, `@classmethod`, `__getattr__` and
  other special methods are `E126` at the Python line. New pure modules: `heapq` (in-place list
  methods `heappush`/`heappop`/`heapify`/..., O(log n), plus `nlargest`/`nsmallest`/`merge`),
  `bisect`, `operator` (`itemgetter`, `attrgetter`, arithmetic) and `datetime.date` /
  `timedelta` (dates are ISO `str`; date arithmetic, attributes and methods are rewritten from
  the checker's types). The browser playground has a Python Sandbox mode next to classic
  PotatoLang: `potato_sandbox` runs the strict sandbox in WebAssembly (no JIT; a wasm-safe clock)
  and shows the `ptl.receipt/1` receipt for every run. The shape checker no longer rejects `@`
  with an `Any` operand (it may hold a tensor).

- **Faster runs, same guarantees.** `SandboxRunner` (`Sandbox::runner`) and the C `PtlRunner`
  (`ptl_sandbox_runner_new`, `ptl_sandbox_runner_run_compiled`, `..._run_compiled_value`) reuse the
  sandbox state, host and VM storage and reset them in place before every run; `run_value` skips
  the receipt. Python: `Sandbox.eval_compiled` runs on a cached runner, and the new
  `eval_compiled_value` returns just the result (`SandboxError` is now an exception too). The JIT
  divides non-negative values by constants with a multiply-high (no sign fix-ups), knows the
  ranges of `%`, `//` and `&`, so proven-safe arithmetic skips overflow checks, and keeps
  `t = (t + x) % c` accumulators off the slow remainder. `int`, `float`, `len` and `str` of one
  argument skip the builtin name dispatch; small GEMMs (up to 96^3) stay on the calling thread.
  The Yukon front end no longer verifies fixes for the sandbox (and verification no longer
  re-verifies its own re-parses), so malformed sources nested 400 blocks deep fail in milliseconds
  instead of minutes; code-mode `check_code` verifies fixes only when a program has at most 32
  of them; the legacy parsers stop at 100 nested blocks and 256 nested expressions (`E100`).

- **Python, Node.js and C packages.** `ptl_sandbox_c` is a C ABI (`libptl_sandbox_c`, header
  `ptl_sandbox.h`): JSON requests in, `ptl.receipt/1` receipts out, compiled programs, host tools
  through a reply callback, live heap metering. `bindings/python` (`potatolang_sandbox`, ctypes) and
  `bindings/node` (`@potatolang/sandbox`, one `potato code-mode` worker) have zero dependencies.
  `potato code-mode` keeps the last 64 compiled programs, so repeated `run_code` calls skip
  compilation (`"cache": "hit"` in the receipt); `examples/code_mode_tools.json` is a manifest example.

- **Pivot Phase 2 (Python dialect).** `Dialect::Python` (`SandboxPolicy::strict_python()`, `Sandbox::strict_python()`,
  `check_source_with_dialect`): standard Python 3 syntax (indentation blocks, bare assignment, truthiness, `def`,
  stdlib and NumPy imports, `tools.name(...)`, `try`/`except`) lowered onto the Yukon checker, VM, JIT and sandbox,
  with Python line numbers in every diagnostic. `try` never catches sandbox faults R222-R226. Yukon is unchanged.

- **F (front end).** New parser with Python-style expressions, `end` blocks and types, resolver for `let`/`var`,
  type inference and checker, shape checker for tensors, `potato fmt` canonical printer, `potato migrate`, the
  rewritten one-page SPEC.md.
- **E6 (first-try rate).** Names are block scoped: sibling `if`/`for`/`while` blocks may reuse a name (73% of E5 first-draft failures were this E108); repeating a name in one block or hiding an outer one is still E108, now with an assign fix; E123 names the ended block.
- **R (runtime).** Builtins library from `builtins.toml`, reference interpreter, `potato test` with NDJSON events,
  conformance corpus run on every tier.
- **A (agent interface).** Stable error codes and `potato explain`, `outline`/`show`/`edit` guarded edits,
  `potato fix` loop, `potato mcp` (opt-in), JSON-lines REPL, docs bundle (`potato docs`, `llms.txt`).
- **P1, P2 (VM).** Register bytecode VM with quickened opcodes and inline caches.
- **P3, P4 (typed IR and JIT).** Typed IR and Cranelift lowering of typed code.
- **P5 (tiered JIT).** `potato run` compiles reached functions lazily and tiers up hot ones.
- **P6 (JIT optimizations).** List-mutation regression fixed, active-loop tier-up, inlining, fewer bounds and overflow checks.
- **P7 (code cache).** On-disk native-code cache and one background compile thread.
- **P8 (native AOT).** `potato bake --to exe` emits optimizing C and links it with gcc (P8b: borrowed parameters,
  deferred fault checks).
- **P9 (asm backend).** The hand-written x86-64 backend speaks Yukon.
- **P10 (profiler).** `potato profile` ranks hot spots with P8xx notes and a suggested fix.
- **M1 to M8 (tensors and ML).** Tensor kernels, fused tiles, tensors in the language, autodiff (`grad`),
  training kit (`adam`, `batches`, `cross_entropy`), conv/pooling/attention, five ML examples, and M6 the JIT tensor path.
- **E1 to E4 (evaluation).** Perf suite, agent harness, task sets, desire-path elicitation. E5 (the release report) is not done.
- **I1 (Python interop).** `import py "numpy" as np` on the VM tier.
- **B1 (batteries).** `json`, `csv`, files, `re`, `datetime`, `requests`, `subprocess`, `plot` helpers built in.
- **W-PKG, W-EDIT (packages and editions).** `potato add`/`install`/`tree`, sha256-pinned `potato.lock`, `edition = "2026"`.
- **W-TOOL (LSP).** `potato lsp` and a VS Code client.
- **W-THREAD (threads).** `spawn`, `join`, `chan`, `par_map`, `par_for` with isolated values.

### Goals not met yet

Numbers are in the measurements files under `potato_lang/tests/yukon_*/` and in the README.

- Plain-code speed is 7x to 27x CPython on the finished workloads (yukon_p5), not yet 20x on all programs (yukon_p6).
- Native code is at or below both C and Rust on 1 of 8 long tasks (yukon_p8, P8b).
- The agent first-try pass rate has no published number: the E5 release report is still open.
- ML training meets the PyTorch CPU goal on MNIST and five examples (yukon_m6/measurements-2.txt).

- **New syntax, one way only.** Every block closes with `end`. `fn name(a, b)` ... `end` and
  `ret`. `if` / `elif` / `else`. `for i in a..b` (the end is left out), `for x in xs`,
  `while`, `repeat N`, `break`, `continue`. Only `#` comments, only double-quoted text.
  Gone: `print to terminal`, `new var`, `set x to`, `add x to`, `yell`/`whisper`,
  `otherwise`, `give back`, `func`/`endfunc`, `call f with`, `x of y`, `random from`,
  `count i from`, `for each`, `loop do`/`quit_loop`, `in con`, `ask ... into`, `is`,
  `&&`/`||`/`!`, `yes`/`no`, braces blocks, `'raw'` text and `//`/`btw` comments.
- **`let` and `var`.** `let` names never change (changing one is error E107, found before the
  program runs). `var` names can. Names are made once per scope, and changing a name that was
  never made is an error, so a typo can't make a new variable.
- **Tests in the file.** `test "name"` ... `end` blocks with `assert`, run by `potato test`.
- **`potato fmt`** writes the one canonical form (`--check` for CI). It replaces `potato tidy`.
- **`potato migrate old.ptl -o new.ptl`** rewrites 1.0 programs in 2.0 syntax.
- **JSON diagnostics with stable codes.** `run`, `check` and `test` take `--json`. Every problem
  is `{code, severity, file, span, message, hint, fix}`, with `E1xx` codes for syntax and
  checks and `R2xx` codes while running. When the fix is sure, `fix` holds the exact
  replacement. The friendly error voice is still there for humans.
- **`potato spec`** prints the whole language on one page (also SPEC.md).
- `range(a, b)` now leaves out the end, like Python and `a..b`. `range(a, b, step)` takes a step.
- `len` and `chars` only (`length` and `chips` are gone).
- `ask(prompt)` and `ask_num(prompt)` are built-ins that give back the answer.
  `sleep(ms)`, `exit()` / `exit(code)`, `clear()` and `remove(xs, v)` are statements.
  `xs += v` appends to a list.
- Comparisons don't chain, `=` is never a comparison, and conditions need real truths. All
  three are clear errors with hints.
- All four bakers (Rust, JavaScript, Python and the hand-written x86-64 assembly) speak 2.0
  and still print exactly what the interpreter prints. `potato race` still has a winner.
- **A bytecode VM.** `potato run`, `potato test` and the REPL now compile the program to
  register bytecode and run that: 10-60x faster than the tree walker on calls, loops and
  text building (`bench/speed/run.py`). Output, errors (message, hint, code, line and column)
  and seeded random numbers are exactly the same; the tree walker is still there as the
  reference with `potato run --tree`, and the tests compare the two on every test program.
  `potato run --bytecode` shows the bytecode.
- Spud, `draw potato`, the potato facts and the spud shelf stayed. Of course they did.
- The VS Code extension, the playground, the cheat sheet and the docs are all 2.0.

## 1.0.0 "Russet" (2026-10)

Ok, now it ACTUALLY actually works.

- PotatoLang has an interpreter. `potato run main.ptl` just runs it. No rustc, no `output.rs`
  sitting in your folder, no "Compiling Rust code..." for a hello world.
- The old transpiler is still here. It is called `potato bake` now, and it also bakes
  JavaScript and Python, because transpiling is kind of the whole point of this project.
  Baked programs print exactly what the interpreter prints. The tests check it.
- New words: say, yell, whisper, write, set, add ... to, subtract, remove, otherwise,
  give back, stop, skip, repeat N times, count i from 1 to 10, for each, loop forever,
  ask ... into, nap, clear screen, draw potato, exit. Comments exist. Lists exist. Text has
  {interpolation}. Functions take arguments now (they did not before. sorry.)
- `mod` is a legal variable name again. It never should have broken. It was Rust's fault.
- `quit_loop` inside an `if` inside a `loop do` no longer eats the rest of your program.
- Errors tell you the line, point at the problem, and guess what you meant.
- A REPL, `potato check`, `potato tidy`, `potato examples` and `potato fact`.
- A playground that runs in the browser (the same interpreter, compiled to WebAssembly).
- 16 example programs. One is hangman. One draws a growing potato. All are tested.
- VS Code highlighting in editors/, CI, a real README, and a .gitignore, so target/ finally
  leaves the repo. The three old .exe files moved to legacy/.
- Everything from v0.2 still runs. main.ptl prints 15 5 50 2 0 like it always did.
- And then we kept going: `potato bake --to asm` compiles to raw x86-64 assembly. `--to exe`
  assembles and links it into a native Linux program: no libc, no runtime library, about
  16 KB for Hello World, and about 68 times faster than the interpreter on number crunching.
  The runtime is hand-written assembly with a garbage collector, bignum float printing,
  Unicode case tables and all of PotatoLang's built-ins. It is tested against the
  interpreter on hundreds of programs, plus a million-case float fuzz test and a
  random-program fuzzer.
- `potato race file.ptl`: every backend runs the same program, and you watch them race.
- The playground has an x86-64 tab, so you can see your program as assembly in the browser.
- There is a launch video, and it was made entirely with code (launch-video/).

## 0.2.0 "beta v2, still lots of problems" (2025-03)

- Functions, loops, while, if, sleep and input, transpiled to Rust.

## 0.1.0 (2024-05)

- "Ok, now v1 actually works!" print, variables and math, transpiled to Rust.

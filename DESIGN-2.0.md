# PotatoLang 2.0 — design draft (for review)

Goal: the best language for agents, fast as hell, good for ML. Old programs may break.
Easter eggs stay (Spud, `draw potato`, potato facts, the friendly error voice).

## 0. Principles

1. One way to write each thing. `potato fmt` prints the canonical form; agents only ever see it.
2. Every diagnostic is machine-readable: code, span, message, hint, and a suggested patch.
3. Types are optional, but typed code compiles to tight native code (no tag checks).
4. Tensors are a core value, with autodiff, compiled to SIMD + threads.
5. The whole language fits in one page (`potato spec`, target < 2,500 tokens).

## 1. Syntax (canonical form)

Blocks close with `end` (decided: more robust than indentation when agents edit single lines);
one statement per line. Aliases are removed. This is implemented in phase 1 (see SPEC.md).

```
# comments with #
let name = "Spud"              # new variable (immutable: assigning to it is error E107)
var count = 0                  # mutable variable
count += 1
say "hi {name}, count {count}"

fn area(w, h)
    ret w * h
end

if count > 3
    say "big"
elif count == 0
    say "zero"
else
    say "small"
end

for i in 0..10                 # range, end excluded
    say i
end
for item in sack
    say item
end
while count > 0
    count -= 1
end
repeat 3
    say "mash"
end

test "area works"
    assert area(2.0, 3.0) == 6.0
end
```

Removed: `new var`, `set x to`, `print to terminal`, `give back`, `otherwise`, `count i from`,
`loop do`/`quit_loop`, `endfunc`, `in con`, `yell`/`whisper`, `is`, `&&`/`||`/`!`, `yes`/`no`,
`x of y`, `random from`, `call f with`, single-quoted text, `//` and `btw` comments, and braces
as blocks. `potato migrate old.ptl` rewrites 1.0 code.

## 2. Types (gradual)

`int` (i64), `float` (f64), `bool`, `text`, `list[T]`, `map[K, V]`, `tensor[f32, (N, M)]`,
records (`type Point = {x: float, y: float}`), `nothing`, and `any` (the default when no type
is written). Inference inside functions. Fully typed functions are compiled without tags;
untyped code keeps today's dynamic runtime. Integer overflow is still an error (checked, cheap).

## 3. Tensors and autodiff

```
let x = randn(64, 784)
var w = randn(784, 10) * 0.01
let y = onehot(labels, 10)

fn loss(w: tensor) -> float
    ret cross_entropy(softmax(x @ w), y)
end

repeat 100
    w -= 0.1 * grad(loss, w)
end
say "loss {loss(w)}"
```

- dtypes f32 (default), f64, i32, bool; shapes in the type are optional.
- Ops: elementwise math with broadcasting, `@`, reductions (`sum mean max argmax` with `axis:`),
  slicing `t[0:32, :]`, `reshape`, `transpose`, `concat`, `relu sigmoid tanh softmax exp log`.
- `grad(f, params...)` is reverse-mode autodiff on a tape; `no_grad` blocks.
- I/O: `load_csv`, `load_npy`, `save_npy`, `load_json` (ML data in one line).
- Backend: native kernels in the asm runtime (AVX2/FMA when the CPU has it, SSE2 fallback),
  blocked matmul, a thread pool. GPU is a later phase.

## 4. Speed plan

| Layer | Today (1.0) | 2.0 target |
|---|---|---|
| Interpreter | tree-walker | bytecode VM (for REPL and `potato run`) |
| Native, untyped | 68x interpreter | same, plus inline caches |
| Native, typed | n/a | unboxed values in registers, close to C on numeric loops |
| Tensors | n/a | within ~2x of NumPy+BLAS on matmul at first, then match it |

`potato run` compiles to native code in memory by default (no `as`/`ld` needed: emit machine
code directly), falling back to the VM. Benchmarks are part of CI.

## 5. Agent toolchain

- `potato spec` — the whole language on one page.
- `potato check --json`, `potato run --json`, `potato test --json`, `potato profile --json`.
- Diagnostic shape: `{code, severity, file, span, message, hint, fix: {span, replacement}}`.
- `potato mcp` — an MCP server with tools `spec`, `check`, `run`, `test`, `profile`, `fmt`.
- REPL with kept state (`potato repl --keep`), good for ML experiments.

## 6. Benchmark (decides the design, not opinions)

~50 tasks (text, data, algorithms, small ML). Models write each task in Python and in PotatoLang
2.0 given only `potato spec`. Measure: first-try pass rate, attempts to pass, tokens, runtime.
Run through Claude subagents, Codex and opencode (opencode go models) for model diversity.

## 7. Phases

1. Spec + parser + formatter + `migrate` + JSON diagnostics + `spec`/`check --json`.
2. Bytecode VM; port the built-ins; tests; agent benchmark v1.
3. Types: checker, inference, typed native codegen.
4. Tensors + autodiff + SIMD kernels + ML examples (MNIST-style demo).
5. `potato mcp`, profiler, docs, benchmark v2, launch video 2.0.

## Decisions and open questions

1. Blocks: `end` (decided).
2. Name: PotatoLang 2.0.0 "Yukon" (decided).
3. GPU in scope for 2.0, or later? (open)
4. Phase 1 status: done (lexer/parser, let/var checker, `fmt`, `migrate`, `test`, `spec`, JSON
   diagnostics with stable codes for `check`/`run`/`test`, all four bakers updated). Type
   annotations (`w: float`, `-> float`) are not in the grammar yet: they arrive with phase 3.
5. Phase 2 status: the register bytecode VM (`src/vm/`) is the default for `run`, `test` and the
   REPL; the tree walker stays as the reference (`potato run --tree`). Names resolve to
   registers/slots at compile time, int/float fast paths and fused compare-and-branch
   superinstructions are inline, values are 16 bytes. Differential tests (every test program,
   `tests/vm.rs`) and `scripts/fuzz-vm.py` compare the two engines byte for byte. Speed:
   `bench/speed/run.py`.

## Later: self-hosting

Native code uses Cranelift first (in-memory JIT; see docs/research/speed-and-ml.md).
Long-term goal: a ptl compiler written in ptl, with its own code generator tuned for ptl's
values, tensors and GC. Cranelift stays as the fallback and as a differential test oracle.

## North star (from the user, 2026-10-09)
Not "supports X": given the choice, people and agents must PICK ptl2 over Python because it is
significantly faster and better. Hard goals:
- All code fast by default: type inference feeds the JIT, so unannotated code gets JIT speed.
  Target >= 10x CPython on plain code, typed loops within ~1.5x of C.
- ML with zero setup: built-in tensors/autodiff at or above PyTorch-CPU speed for small/medium models.
- Python interop: `import py "numpy"` style access to Python modules, so the ecosystem is not lost.
- Batteries: json, csv, files, http, regex, plotting helpers built in.
- Agents: higher first-try pass rate than Python on the bench/agents suite; public scoreboard per change.

## Product decisions (from the user, 2026-10-09)
- First users: developers who use coding agents.
- The developer chooses ptl. Tools never switch an agent to ptl automatically: `potato mcp`
  and the agent docs are opt-in, configured by the developer.
- Tagline: "The language your agent gets right the first time, and it runs 20x faster than Python."
  Every claim in it must be backed by the public scoreboard (bench/agents, bench/perf).

## Native target (from the user, 2026-10-10)
Typed ptl must match or beat C and Rust on the bench/native suite, so that a large company comparing
ptl, C and Rust picks ptl. Means: AOT through an optimizing backend (P8, C + gcc -O3 today, LLVM or
own backend later), aliasing-free value semantics, whole-program specialization, proven bounds-check
removal. Every claim is backed by the bench/native table.

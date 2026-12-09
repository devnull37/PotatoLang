# ptl2 Yukon: performance roadmap ("fast as hell")

Scope: how to make ptl2 as fast as possible, given the plan in `DESIGN-2.0.md` and
`docs/research/speed-and-ml.md`: a gradually typed language, a Rust interpreter today, a planned
Cranelift JIT (`ptl_jit/`, Cranelift 0.136), and the hand-written x86-64 asm backend with a
conservative mark-sweep GC. This file surveys the techniques behind the fastest runtimes, scores
each one for ptl2 (gain vs effort), and ends with a ranked roadmap, target numbers and a
microbenchmark suite. All gains marked "est." are estimates for ptl2, not measurements; they
must be checked by the benchmarks in section 6 before anyone quotes them.

## 0. TL;DR

1. **The interpreter is the emergency.** Today's tree walker is about 8x *slower* than CPython 3.13
   on `fib(32)` and 2.4x slower on a simple loop (section 1). Locals live in a
   `HashMap<String, Value>` per frame, and `Value` is 24 bytes. A register bytecode VM with
   slot-resolved locals and 16-byte values is the single largest win per week of work (est. 10–15x).
2. **Typed code goes straight to Cranelift with unboxed `i64`/`f64`**, direct calls and cheap
   overflow checks. This is where "close to C" comes from (est. 1.2–2x of `gcc -O2` on scalar
   loops). It is Julia's recipe (specialize on concrete types, devirtualize, unbox), not V8's.
3. **Quickening + inline caches** (CPython 3.11 PEP 659, V8 ICs) make the VM fast on untyped code
   without a JIT (est. 1.2–1.6x on top of the VM).
4. **Do not build a tracing JIT or a partial evaluator.** LuaJIT/PyPy/Truffle solve "no types";
   ptl2 has types. Their best idea (allocation removal) is easy to copy in a typed SSA IR.
5. **Memory:** keep conservative stack scanning but move the heap to bump allocation in
   Immix-style blocks with a sticky-mark-bit young generation. Research shows conservative roots
   cost only 2–3% with Immix. Tensors use reference counting (deterministic frees, in-place reuse).
6. **SIMD comes from explicit kernels, not from autovectorization.** Cranelift has no loop
   vectorizer. Tensor ops call hand-tuned AVX2/FMA kernels or BLAS; Mojo shows "SIMD as a type".
7. **Startup and compile time are features.** Hello World is 1.7 ms now; keep it under 3 ms with
   the JIT on (lazy per-function compile, tiering, on-disk code cache).

## 1. Where we start (measured)

Machine: this VPS (QEMU x86-64, 8 vCPU, AVX2/FMA/BMI2, shared and loaded: load average ~7.5 during
the run, so treat numbers as ±20%). Best of 5 wall-clock runs, process start included.

| Program | tree walker (`potato`) | `--to exe` (asm) | CPython 3.13.5 | Node | C `gcc -O2` |
|---|---|---|---|---|---|
| `fib(27)` recursive | 401 ms | 8.2 ms | 65 ms | 53 ms | 1.9 ms |
| `fib(32)` recursive | 4,696 ms | 60 ms | 566 ms | 77 ms (~40 ms is startup) | 7.0 ms |
| 3M-step `while` loop, `s = s + i*2 % 7` | 1,889 ms | 27.5 ms | 801 ms | — | — |
| Hello World (startup) | 1.7 ms | 0.7 ms | 15 ms | 41 ms | — |

Findings:

- The tree walker is **8.3x slower than CPython** on calls and **2.4x slower** on loops. The causes
  are visible in `potato_lang/src/interp.rs`: a `HashMap<String, Value>` per call frame (hash +
  string compare per variable access, an allocation per call), name lookup of functions by
  string, and `Value` clones of lists on some paths.
- `Value` is **24 bytes** (`Rc<str>` is a fat pointer). Switching text to a thin pointer
  (`Rc<String>` or a custom header) makes it **16 bytes**, same as the asm ABI `(tag, payload)`.
- The asm backend is **78x** faster than the tree walker on `fib(32)` but still **8.6x** slower than
  C: every value is tagged, every op checks tags, and calls go through the 16-byte dynamic ABI.
  That gap is what typed unboxed code closes.
- Startup is already excellent (1.7 ms vs Python 15 ms, Node 41 ms). Protect it.

## 2. Technique survey, scored for ptl2

Scores: **Gain** = est. speedup on the workloads it affects. **Effort** = rough engineer-weeks
for one experienced person on this codebase. **Verdict** = do now / do later / skip.

### 2.1 Interpreter design

| Technique | Evidence | Gain for ptl2 | Effort | Verdict |
|---|---|---|---|---|
| Bytecode VM with slot-resolved locals (replace AST walk + `HashMap` env) | Standard practice (Lua, CPython, Wren). Wren's interpreter beats Lua 5.2 and Python 3 on its own suite [wren-perf]. | est. 8–15x over today | 3–5 wk | **Now (P0)** |
| Register VM (not stack VM) | Shi/Gregg/Beatty/Ertl: register VM executes 46–47% fewer VM instructions, 26–32% less time [showdown]. wasmi's register rewrite: 80–100% faster execution, ~30% slower compile [wasmi-032]. | est. 1.3–1.5x over a stack VM | +1 wk vs stack VM | **Now** (already planned) |
| 16-byte values (thin text pointer) | Measured: today 24 B. | est. 1.1–1.2x (less copying, better cache) | 2–3 days | **Now** |
| Quickening / specializing adaptive opcodes (`ADD` → `ADD_INT`, deopt back on miss) | CPython 3.11 PEP 659: ~1.25x average on pyperformance [pep659]. | est. 1.2–1.5x on untyped VM code | 1–2 wk | **Now (P1)** |
| Inline caches for globals, calls, record fields, method lookups | V8 ICs: monomorphic site = one shape compare + direct load [v8-ic]. Deegen credits ICs for beating LuaJIT's interpreter [deegen]. | est. 1.2–2x on call/field-heavy code | 1–2 wk | **Now (P1)** |
| Superinstructions (fuse hot pairs, e.g. `LOAD_SLOT+ADD_INT`, `CMP+JUMP_IF`) | Ertl/Gregg: up to 3.17x on threaded interpreters with replication; realistic Java averages 30–35% [ertl-pldi03, tcd-java]. | est. 1.1–1.3x | 1 wk, after profiling | **Later (P2)** |
| Dispatch: `match` loop in stable Rust | Wasmtime's Pulley ships a `match` loop because tail calls are not stable [rust-dispatch]. | baseline | — | **Now** |
| Dispatch: tail-call handlers (nightly `become`, or C/asm) | CPython 3.14 tail-call interpreter: 1–5% after a Clang 19 bug was found (first claims 10–15%) [nelhage]. Keeter: nightly-Rust tail-call VM beats his hand-written ARM64 asm [keeter]. `become` still nightly; stabilization aimed at 2027 [trifecta]. | est. 1.05–1.3x | 1–2 wk once handlers are functions | **Later**: design handlers so they can switch |
| Interpreter in hand-written assembly (LuaJIT `vm_x64.dasc`) | LuaJIT's interpreter is the classic fast one; Deegen's generated interpreter is 31% faster than it [deegen]. | est. 1.3–2x over a good Rust VM | 8–16 wk, two copies of semantics | **Skip** (the JIT tier wins more per week) |
| NaN-boxing (8-byte values) | LuaJIT design; Pall notes it gained little under switch dispatch and caused store-forwarding stalls in LuaJIT 1.x [pall-nan]. Pointer compression in V8 cut heap ~40% [v8-ptrcomp]. | est. 1.1–1.3x on dynamic code | 4–8 wk; touches VM, asm runtime, GC, every baker | **Skip for 2.0**; revisit only with profile data |
| Closure compilation (AST → tree of Rust closures) | Cheap upgrade path for tree walkers; one Rust test put a closure loop at 1.8x slower than a `match` loop [rust-dispatch]. | est. 3–5x over today | 2 wk | **Skip**: go straight to the VM |

### 2.2 Compiler tiers

| Technique | Evidence | Gain for ptl2 | Effort | Verdict |
|---|---|---|---|---|
| Typed functions → Cranelift, unboxed `i64`/`f64`/`bool`, direct calls (Julia-style specialization per concrete signature) | Julia: specialize per concrete argument types, devirtualize, unbox [julia-stab, julia-2012]. Cranelift output was ~2% slower than V8 TurboFan and ~14% slower than LLVM on Cranelift's cited workload [cranelift]. | est. 50–300x over today's interpreter; 1.2–2x of `gcc -O2` | 6–10 wk | **Now (P0)** |
| Checked integer overflow in typed code | Cranelift 0.136 has `sadd_overflow`-style ops in its x64 lowering (checked in the registry source). An overflow branch is almost always predicted not-taken. | cost est. 0–10% | in the above | **Now** |
| Bounds-check hoisting / range analysis for `for i in 0..len(xs)` | Standard JVM/V8 optimization. | est. 1.1–1.5x on list loops | 1–2 wk | **P2** |
| Inlining of small typed functions | Cranelift 0.136 ships "inlining as a library" (`Context::inline`); the user decides the policy (see `cranelift-codegen/src/inline.rs`). | est. 1.2–3x on call-heavy typed code | 1–2 wk | **P1** |
| Allocation removal / scalar replacement for records, tuples, ranges, closures in typed IR | PyPy "virtual objects" remove allocations and type checks in traces [pypy-ea, bolz-pepm11]. Graal partial escape analysis: up to 58.5% less allocation, up to 33% faster [stadler-pea]. LuaJIT allocation sinking [luajit-sink]. | est. 1.2–3x on record/vector-math code | 2–4 wk | **P2** |
| Baseline JIT for untyped code (V8 Sparkplug, copy-and-patch) | Sparkplug: +45% over Ignition on JetStream [v8-maglev]. Copy-and-patch: 2 orders of magnitude faster compile than LLVM -O0 [cnp]; but its code was 2.38x slower than an LLVM -O0 equivalent in TPDE's test [tpde]. CPython's copy-and-patch JIT only reaches +5–12% in 3.15 [cpython-jit]. | est. 1.5–3x over the VM on untyped hot code | 4–6 wk | **Later**: first try Cranelift `opt_level=none` on VM bytecode |
| Speculative mid tier for untyped code: lazy basic block versioning (YJIT) | BBV removes 71% of type tests (94% interprocedural), up to 50–56% faster [bbv-ecoop15, bbv-interproc]; YJIT: 15–19% on large real apps, fast warm-up [yjit]. | est. 1.3–2x on untyped hot code | 6–10 wk | **Later (P3)** |
| Full optimizing tier (V8 Maglev/TurboFan) | Maglev: +8.2% JetStream, +6% Speedometer on top of Sparkplug+TurboFan [v8-holiday23]. | small for ptl2 once typed code is native | very high | **Skip** |
| Tracing JIT (LuaJIT, PyPy) | LuaJIT ~1.6x of C on SciMark (2009) [luajit-scimark]; PyPy >22x faster than CPython's JIT on int loops [cpython-jit]. | high for untyped loops | very high; trace aborts, deopt, side exits | **Skip**: types give the same facts for free |
| Partial evaluation of an AST interpreter (Truffle/Graal) | Strong peak results, but needs a Graal-class compiler underneath [truffle]. | — | — | **Skip** |
| Gradual-typing boundary checks | Typed Racket: >100x slowdowns in mixed programs [takikawa]. Fixes: JIT (>90% of overhead removed [pycket]) or nominal, shallow checks ([nom]). Static Python + Cinder: up to 7x over CPython, 18x on typed Richards [cinder]. | avoids a performance cliff | design rule, ~1 wk | **Now**: check `any → T` once at the boundary; no wrappers or contracts |

### 2.3 Memory and GC

| Technique | Evidence | Gain for ptl2 | Effort | Verdict |
|---|---|---|---|---|
| Bump-pointer allocation in thread-local blocks (TLAB) | mimalloc's sharded free lists beat tcmalloc 7% and jemalloc 14% on redis [mimalloc]; bump allocation is cheaper still. | est. 1.2–2x on alloc-heavy code | 1–2 wk (asm runtime) | **P1** |
| Immix mark-region heap (blocks + lines, opportunistic defrag) | 7–25% better total performance than canonical collectors; matches tuned generational GC as a mature space [immix]. Conservative Immix within 2–3% of exact [cons-immix]. | est. 1.1–1.5x vs mark-sweep, lower fragmentation | 3–5 wk | **P2** |
| Generational (sticky mark bits, young space) | Generational is the default in fast VMs; conservative RC-Immix slightly faster than a tuned exact generational GC [cons-immix]. Needs a write barrier on heap stores. | est. 1.5–3x on short-lived garbage (binary-trees) | 3–5 wk after Immix | **P2/P3** |
| Precise stack maps | Cranelift 0.136 has user stack maps (checked in the registry source). | enables moving GC; little speed alone | 2–3 wk | **Later**; keep conservative roots for 2.0 |
| Reference counting with reuse (Perceus) for tensors and lists | Koka: competitive with tracing GCs, guaranteed in-place update for unique values [perceus]. | big for tensor memory (in-place `w -= lr*g`) | 1–2 wk for tensors | **Now for tensors** |
| Arena/region allocation for compiler data and autodiff tape | Free the whole tape at the end of `grad`. | removes GC pressure from training loops | 1 wk | **P1** |
| Pointer compression (32-bit references) | V8: ~40% smaller heap, faster GC [v8-ptrcomp]. Limits heap to 4 GB. | memory, not speed | high | **Skip** (ML needs > 4 GB) |

### 2.4 SIMD, tensors, ML

| Technique | Evidence | Gain for ptl2 | Effort | Verdict |
|---|---|---|---|---|
| Autovectorization of scalar loops | LLVM has a loop vectorizer with legality + cost model [llvm-lv]; Cranelift does not have one (no loop vectorizer appears in its docs or recent e-graph work [aegraphs]). | n/a with Cranelift | — | **Skip**; vectorize at the tensor-op level |
| Explicit SIMD kernels with runtime CPU dispatch (SSE2 / AVX2+FMA / AVX-512 later) | Mojo makes `SIMD[f32, 8]` a type and builds kernels with compile-time parameters [mojo-llvm25]. | est. 4–16x over scalar on elementwise/reductions | 2–4 wk | **P1** |
| GEMM: BLAS first, then a packed, cache-blocked microkernel | Goto/van de Geijn design (see speed-and-ml.md). Rust `faer`/`gemm` claims OpenBLAS-class speed [faer-joss]; `matmul` crate reached 49 vs NumPy's 79 GFLOP/s at 512 [matmul-crate]. | est. 10–100x over naive loops | 1 wk (BLAS/`gemm` crate), 4–8 wk own kernel | **P1 (BLAS/gemm crate)**, own kernel later |
| Elementwise fusion (one pass for `relu(x @ w + b)`'s add+relu) | Standard in XLA/TVM/Mojo-style stacks. | est. 1.5–3x on memory-bound chains | 2–3 wk | **P2** |
| `vector[f32, 8]`/`simd` user type in typed code → Cranelift vector ops | Cranelift supports 128-bit SIMD types well (Wasm SIMD); 256-bit support should be verified per version. | est. 2–8x on hand-written numeric code | 2 wk | **P3** |

### 2.5 Startup and compile speed

| Technique | Evidence | Gain for ptl2 | Effort | Verdict |
|---|---|---|---|---|
| Lazy compile per function (compile on first call) | wasmi lazy translation: 2–3x faster startup, up to 27x fully lazy [wasmi-032]. | keeps startup ≤ 3 ms | 1 wk | **Now** |
| Tier-up by counters (interpret first, JIT hot functions; typed functions JIT on first call) | V8 ladder Ignition → Sparkplug → Maglev → TurboFan [v8-maglev]. | avoids JIT cost on cold code | 1 wk | **Now** |
| Cranelift `opt_level=none` for warm code, `speed` for hot code | Cranelift: about an order of magnitude faster than LLVM to compile [lwn-cranelift]. TPDE is 4.27x faster than Cranelift-default to compile [tpde]. | compile time 2–4x lower for cold code | 2 days | **Now** |
| Parallel background compilation (one Cranelift `Context` per thread) | Cranelift compiles per function. | hides compile latency | 1–2 wk | **P2** |
| On-disk code cache keyed by source hash + CPU features + compiler version | Standard (V8 code cache, Python `.pyc`). | near-zero JIT time on re-runs | 1–2 wk | **P2** |
| Own fast backend (copy-and-patch or TPDE-style one-pass) | Zig's own x86 backend made debug builds sub-second [hashimoto-zig]; TPDE 8–24x faster than LLVM -O0 [tpde]. | compile speed only | 8+ wk | **Skip for 2.0** (fits the self-hosting goal later) |

## 3. What to copy from each runtime (one line each)

- **LuaJIT:** small fast values, fast paths in tight code, allocation sinking. Do not copy the
  tracer or the asm interpreter for 2.0.
- **V8:** the tier ladder, inline caches + shapes for untyped records/maps, tier-up counters.
- **CPython 3.11–3.15:** quickening (cheap, proven) and the lesson that dispatch tricks give only
  single-digit gains once the VM is good [nelhage, cpython-jit].
- **PyPy / Graal:** escape analysis and scalar replacement — do it on typed SSA, not on traces.
- **Julia:** specialize per concrete signature, make "type-stable" the fast path, report
  instability to the user (`potato profile --json` should flag `any` in hot code).
- **Mojo:** SIMD width and dtype as compile-time parameters of kernels; predictable compiler, no
  magic [mojo-llvm25].
- **Zig / TPDE / copy-and-patch:** compile speed comes from one-pass designs; Cranelift is the
  practical middle point now.
- **Wren / wasm3 / Deegen:** a well-built interpreter alone can beat CPython by about 2–3x (Wren's 2013 suite); wasm3 is about
  12x slower than native [wasm3], so the interpreter can never be the "fast as hell" story alone.
- **YJIT:** basic block versioning gives speculation without a deopt-heavy optimizer; good for the
  untyped tier later.
- **Typed Racket / Static Python:** never wrap values at typed/untyped boundaries; check once.

## 4. Ranked roadmap

Ranked by (gain × share of programs affected) ÷ effort. Each step has an exit test from section 6.

| Rank | Step | Gain (est.) | Effort | Exit target |
|---|---|---|---|---|
| 1 | **VM core:** register bytecode, slot-resolved locals, call frames in one `Vec`, functions by index, 16-byte `Value`, `match` dispatch | 10–15x over tree walker | 3–5 wk | `fib(32)` ≤ 400 ms; `loop3m` ≤ 200 ms |
| 2 | **Typed → Cranelift:** unboxed scalars, direct calls, `sadd_overflow` checks, typed `list[int]`/`list[float]` as raw arrays, lazy compile on first call | 50–300x on typed code | 6–10 wk | typed `fib(32)` ≤ 14 ms (≤ 2x C); typed loops ≤ 1.5x C |
| 3 | **Quickening + inline caches** in the VM (int/float/text arithmetic, globals, calls, fields) | 1.2–1.6x on untyped | 2–3 wk | `fib(32)` untyped ≤ 280 ms (≥ 2x CPython 3.13) |
| 4 | **Tensor MVP:** BLAS or `gemm` crate for `@`, AVX2/FMA elementwise + reductions with runtime dispatch, RC buffers with in-place reuse, arena tape | 10–1000x vs scalar ptl | 4–6 wk | sgemm 512 ≥ 50% of NumPy+OpenBLAS (1 thread); elementwise ≥ 70% of memory bandwidth |
| 5 | **Cranelift inlining + bounds-check hoisting** for typed code | 1.2–3x on typed call/list code | 2–3 wk | `nbody` typed ≤ 1.5x C; `spectral_norm` ≤ 1.5x C |
| 6 | **Allocator:** bump/TLAB allocation in the asm runtime and the JIT runtime | 1.2–2x alloc-heavy | 1–2 wk | `binary_trees(16)` ≤ 1/3 of CPython |
| 7 | **Scalar replacement** of non-escaping records/tuples/closures in typed IR | 1.2–3x record math | 2–4 wk | `points` benchmark: 0 heap allocations in the hot loop |
| 8 | **Superinstructions** from profile data; optional tail-call dispatch on nightly behind a feature flag | 1.1–1.3x on VM | 1–2 wk | VM geomean +10% on the suite |
| 9 | **Immix + sticky-mark-bit young generation** (keep conservative roots) | 1.5–3x on GC-heavy | 6–10 wk | GC time ≤ 10% of `binary_trees(18)`; max pause ≤ 5 ms at 256 MB |
| 10 | **Elementwise fusion + own GEMM microkernel + thread pool** | 1.5–3x on ML steps | 6–10 wk | MNIST MLP epoch ≤ 1.5x PyTorch CPU (same threads) |
| 11 | **Code cache + background compile** | startup on re-runs | 2–3 wk | JIT time ≤ 5% of wall on every benchmark |
| 12 | **Untyped hot tier:** Cranelift on quickened bytecode, then BBV-style versioning | 1.5–3x untyped | 8–12 wk | untyped `richards`/`deltablue` ≥ 3x CPython |
| — | Skip for 2.0: tracing JIT, partial evaluation, asm interpreter, NaN-boxing, pointer compression, own backend | | | |

Notes on the plan:

- **Steps 1 and 2 can run in parallel** (VM in `potato_lang`, JIT in `ptl_jit`). Share one typed
  IR so the JIT, the VM compiler and the asm baker read the same thing.
- **The asm backend:** keep it as the AOT `--to exe` path and differential oracle. Lowest-effort
  route to typed AOT speed: emit typed functions through `cranelift-object` and link them with the
  existing asm runtime, so the hand-written runtime (and GC) stays. Its own codegen stays the
  long-term self-hosting target.
- **Semantics that cost speed, by design:** checked integer overflow (cheap), finite-float checks
  (a compare per float op unless proven), error parity with spans (keep a side table, not code in
  the hot path). Measure each one in the suite; do not drop them silently.
- **Unboxed typed lists:** `list[float]` must be a raw `f64` array with a length, not a list of
  16-byte values. This one layout decision decides whether numeric ptl2 is near C.

## 5. Target numbers (this VPS, best of 7, as `potato race` reports)

| Metric | Today | After rank 1–3 (VM) | After rank 2, 5 (typed native) | "Fast as hell" (2.0 final) |
|---|---|---|---|---|
| `fib(32)` untyped | 4,696 ms | ≤ 280 ms | — | ≤ 150 ms (untyped tier) |
| `fib(32)` typed (`n: int -> int`) | n/a | — | ≤ 14 ms | ≤ 10 ms (≤ 1.5x C) |
| `loop3m` untyped | 1,889 ms | ≤ 150 ms | — | ≤ 60 ms |
| `loop3m` typed | n/a | — | ≤ 8 ms | ≤ 5 ms |
| Hello World wall time | 1.7 ms | ≤ 2 ms | ≤ 3 ms (JIT on) | ≤ 3 ms |
| Compile: parse + check | — | ≥ 1 M lines/s | — | ≥ 1 M lines/s |
| JIT compile | — | — | ≤ 50 µs per small function | ≤ 5% of wall time |
| sgemm 512×512 f32, 1 thread | n/a | — | — | ≥ 70% of OpenBLAS |
| Elementwise `relu(a + b)` 16 M f32 | n/a | — | — | ≥ 70% of STREAM bandwidth |
| `binary_trees(16)` | — | ≤ 1x CPython | — | ≤ 1/3 CPython |
| vs CPython 3.13 (suite geomean, untyped) | ~4x slower | ≥ 2x faster | — | ≥ 3x faster |
| vs C (typed numeric suite geomean) | n/a | — | ≤ 2x | ≤ 1.5x |

## 6. Microbenchmark suite (`bench/perf/`, runs in CI)

Each benchmark exists as untyped ptl2, typed ptl2, Python, and C (and JS/Lua where useful). The
harness checks identical stdout, then times. Report median + min of 7, compile/JIT time
separately, allocations, peak RSS.

| Name | What it stresses | Size |
|---|---|---|
| `fib` | calls, int add, compare | `fib(32)` |
| `loop3m` | loop, int arithmetic, `%` | 3 M steps |
| `sum_floats` | float loop, finite checks | 10 M steps |
| `sieve` | `list[bool]`, bounds checks | 10 M |
| `nbody` | float math, records | 1 M steps |
| `spectral_norm` | nested loops, float division | n = 1000 |
| `mandelbrot` | float, branches, SIMD potential | 1000×1000 |
| `binary_trees` | allocation, GC | depth 16 / 18 |
| `points` | record create + use (scalar replacement) | 10 M |
| `richards`, `deltablue` | untyped records, calls, ICs | classic sizes |
| `text_build` | text concat, interpolation | 1 M pieces |
| `word_count` | map, text split, hashing | 10 MB file |
| `json_roundtrip` | parse + print | 5 MB |
| `boundary` | typed fn called from untyped loop (`any → int` check) | 10 M calls |
| `matmul` | `@` f32 | 32, 128, 512, 1024 |
| `elementwise` | `relu(a + b * c)` | 16 M f32 |
| `reduce` | `sum`, `max`, `argmax` with `axis:` | 4096×4096 |
| `mlp_step` | one MNIST MLP train step (fwd + `grad` + SGD) | batch 64 |
| `startup` | Hello World wall time | — |
| `compile_big` | parse + check + JIT a 20k-line generated file | — |

Rules: pin CPU features and thread count; run `potato race`-style parity before timing; publish
raw numbers; the VPS is shared, so CI uses best-of-7 and flags a regression only above 10%.

## 7. Risks

- **Two semantics engines.** VM, JIT, asm baker and three preludes must all match. Keep one typed IR
  and one test corpus; fuzz the JIT against the VM (as `scripts/fuzz-asm.py` does today).
- **Cranelift API churn.** Pin the version; wrap it behind one module in `ptl_jit`.
- **Gradual typing cliffs.** A single `any` in a hot loop can drop 100x. `potato profile --json` must
  name the line and give a fix (add a type), so agents can repair it.
- **Benchmark noise on the shared VPS.** Use instruction counts (`perf stat`, if allowed) next to
  wall time for regression gates.

## 8. Sources

- [showdown] Shi, Gregg, Beatty, Ertl, *Virtual Machine Showdown: Stack Versus Registers*, VEE 2005 — https://usenix.org/legacy/events/vee05/full_papers/p153-yunhe.pdf ; TACO 2008 version — https://mural.maynoothuniversity.ie/10185
- [wasmi-032] wasmi v0.32 release notes (register IR, lazy compilation) — https://github.com/wasmi-labs/wasmi/releases/tag/v0.32.0
- [wren-perf] Wren performance page — https://wren.io/performance.html
- [pep659] PEP 659, Specializing Adaptive Interpreter — https://peps.python.org/659
- [v8-ic] Hidden classes and inline caches overview — https://mrale.ph/blog/2013/08/14/hidden-classes-vs-jsperf.html
- [deegen] Xu & Kjolstad, *Deegen* / LuaJIT Remake (interpreter 31% faster than LuaJIT's, 179% faster than PUC Lua) — https://arxiv.org/abs/2411.11469 ; author post — https://lua-users.org/lists/lua-l/2022-11/msg00074.html
- [ertl-pldi03] Ertl & Gregg, *Optimizing indirect branch prediction accuracy in VM interpreters*, PLDI 2003; Casey, Ertl, Gregg, TOPLAS 2007 — https://mural.maynoothuniversity.ie/10188
- [tcd-java] Casey, Gregg, Ertl, Java interpreter optimizations TR — https://publications.scss.tcd.ie/tech-reports/reports.06/TCD-CS-2006-51.pdf
- [ertl-jilp] Ertl & Gregg, *The Structure and Performance of Efficient Interpreters*, JILP 2003 — https://jilp.org/vol5/v5paper12.pdf
- [rust-dispatch] Pulley `match` loop — https://docs.wasmtime.dev/api/src/pulley_interpreter/interp/match_loop.rs.html ; dispatch research — https://github.com/neopallium/interpreter-dispatch-research ; labeled-switch pre-RFC — https://internals.rust-lang.org/t/pre-rfc-add-labeled-switches-to-rust/22516
- [keeter] Matt Keeter, *A tail-call interpreter in (nightly) Rust*, 2026 — https://www.mattkeeter.com/blog/2026-04-05-tailcall/
- [trifecta] *Rust should have stable tail calls* (project goal) — https://trifectatech.org/blog/tail-calls-project-goal/ ; `become` docs — https://doc.rust-lang.org/nightly/core/keyword.become.html
- [nelhage] Nelson Elhage, CPython tail-call interpreter and the LLVM 19 regression — https://blog.nelhage.com/post/cpython-tail-call/
- [pall-nan] Mike Pall on NaN-tagging and LuaJIT 2 design — https://lua-users.org/lists/lua-l/2009-11/msg00089.html ; https://lua-users.org/lists/lua-l/2008-02/msg00093.html
- [v8-ptrcomp] *Pointer Compression in V8* — https://v8.dev/blog/pointer-compression
- [v8-maglev] *Maglev – V8's Fastest Optimizing JIT* (Sparkplug +45% over Ignition) — https://v8.dev/blog/maglev
- [v8-holiday23] V8 holiday season 2023 recap — https://v8.dev/blog/holiday-season-2023
- [julia-stab] Pelenitsyn et al., *Type Stability in Julia* — https://arxiv.org/pdf/2109.01950
- [julia-2012] Bezanson et al., *Julia: A Fast Dynamic Language for Technical Computing* — https://arxiv.org/pdf/1209.5145
- [cranelift] Cranelift project — https://cranelift.dev/ ; Cranelift docs — https://github.com/bytecodealliance/wasmtime/blob/main/cranelift/docs/index.md
- [lwn-cranelift] LWN on Cranelift vs LLVM compile speed — https://lwn.net/Articles/964735 ; Rust 2026 goal to improve cg_clif — https://rust-lang.github.io/goals/2026/improve-cg_clif-performance.html
- [aegraphs] Chris Fallin, aegraphs in Cranelift (Dagstuhl 2026) — https://cfallin.org/assets/cfallin-aegraphs-dagstuhl-20260108.pdf
- [pypy-ea] PyPy blog, *Escape analysis in PyPy's JIT* — https://pypy.org/posts/2010/09/escape-analysis-in-pypys-jit-1780048403046080197.html ; *Musings on tracing in PyPy* — https://pypy.org/posts/2025/01/musings-tracing.html
- [bolz-pepm11] Bolz et al., *Allocation Removal by Partial Evaluation in a Tracing JIT*, PEPM 2011 — https://unpaywall.org/10.1145%2F2384577.2384586
- [stadler-pea] Stadler, Würthinger, Mössenböck, *Partial Escape Analysis and Scalar Replacement for Java*, CGO 2014 — https://oberon.ssw.jku.at/Research/Papers/Stadler14/Stadler2014-CGO-PEA.pdf
- [luajit-sink] LuaJIT allocation sinking (wiki mirror) — https://ujit.readthedocs.io/en/latest/public/tut-allocation-sinking.html
- [truffle] Truffle/Graal publications — https://github.com/oracle/graal/blob/release/graal-vm/0.28/docs/Publications.md ; Marr & Ducasse, tracing vs partial evaluation — https://www.slideshare.net/slideshow/tracing-versus-partial-evaluation-which-metacompilation-approach-is-better-for-selfoptimizing-interpreters/54619099
- [cnp] Xu & Kjolstad, *Copy-and-Patch Compilation*, OOPSLA 2021 — https://arxiv.org/pdf/2011.13127
- [tpde] Schwarz et al., *TPDE: A Fast Adaptable Compiler Back-End Framework*, 2025 — https://arxiv.org/abs/2505.22610
- [cpython-jit] *Python 3.15's JIT is now back on track* — https://blog.python.org/2026/03/jit-on-track/ ; CPython vs PyPy JIT — https://augierpi.gricad-pages.univ-grenoble-alpes.fr/python-performance-and-the-new-cpython-jit.html
- [bbv-ecoop15] Chevalier-Boisvert & Feeley, *Simple and Effective Type Check Removal through Lazy Basic Block Versioning*, ECOOP 2015 — https://arxiv.org/abs/1411.0352
- [bbv-interproc] *Interprocedural Type Specialization of JavaScript Programs Without Type Analysis* — https://arxiv.org/pdf/1511.02956
- [yjit] *YJIT: A Basic Block Versioning JIT Compiler for CRuby*, VMIL 2021 — https://2021.splashcon.org/details/vmil-2021-papers/1/YJIT-A-Basic-Block-Versioning-JIT-Compiler-for-CRuby
- [luajit-scimark] Mike Pall, SciMark LuaJIT 2.0 beta vs GCC — https://lua-users.org/lists/lua-l/2009-11/msg00023.html ; *The Green Side of the Lua* (2026) — https://arxiv.org/pdf/2601.16670
- [takikawa] Takikawa et al., *Is Sound Gradual Typing Dead?*, POPL 2016 — https://blog.acolyer.org/2016/02/05/is-sound-gradual-typing-dead/
- [pycket] Bauman et al., *Sound gradual typing: only mostly dead*, OOPSLA 2017 — https://scholarworks.iu.edu/dspace/items/131d8f23-1943-45ae-86c3-28a6a526f0e0
- [nom] Muehlboeck & Tate, *Sound Gradual Typing is Nominally Alive and Well*, OOPSLA 2017 — https://users.cecs.anu.edu.au/~fabian.muehlboeck/papers/nomalive-oopsla17.pdf
- [cinder] CinderX / Static Python — https://pypi.org/pypi/cinderx/ ; https://www.i-programmer.info/news/216-python/14575-instagram-cinder-python-accelerator-open-sourced-.html
- [mimalloc] Leijen et al., *Mimalloc: Free List Sharding in Action* — https://www.microsoft.com/en-us/research/publication/mimalloc-free-list-sharding-in-action
- [immix] Blackburn & McKinley, *Immix: A Mark-Region Garbage Collector*, PLDI 2008 — https://unpaywall.org/10.1145%2F1375581.1375586
- [cons-immix] Shahriyar, Blackburn, McKinley, *Fast Conservative Garbage Collection*, OOPSLA 2014 — https://www.microsoft.com/en-us/research/publication/fast-conservative-garbage-collection/
- [perceus] Reinking, Xie, de Moura, Leijen, *Perceus: Garbage Free Reference Counting with Reuse*, PLDI 2021 — https://www.microsoft.com/en-us/research/publication/perceus-garbage-free-reference-counting-with-reuse-2/
- [llvm-lv] LLVM loop vectorizer — https://llvm.googlesource.com/llvm/+/refs/heads/master/lib/Transforms/Vectorize/LoopVectorize.cpp
- [mojo-llvm25] Lattner & Zhu, Mojo compile-time metaprogramming, LLVM Dev Mtg 2025 — https://llvm.org/devmtg/2025-10/slides/technical_talks/lattner_zhu.pdf
- [faer-joss] faer paper (JOSS) — https://www.theoj.org/joss-papers/joss.06099/10.21105.joss.06099.pdf
- [matmul-crate] `matmul` crate benchmarks vs NumPy/OpenBLAS — https://docs.rs/crate/matmul/latest
- [hashimoto-zig] Mitchell Hashimoto, *Zig builds are getting faster* — https://mitchellh.com/writing/zig-builds-getting-faster ; Zig self-hosted x86 backend default — https://ziggit.dev/t/self-hosted-x86-backend-is-now-default-in-debug-mode/10447
- [wasm3] wasm3 README (interpreter topology, ~12x slower than native) — https://github.com/wasm3/wasm3
- Local evidence: `potato_lang/src/interp.rs` (HashMap locals), `potato_lang/src/value.rs` (24-byte `Value`, measured with `size_of`), `potato_lang/src/backends/asm/ABI.md` (conservative mark-sweep), Cranelift 0.136.2 sources in the cargo registry (`inline.rs`, user stack maps, overflow ops), benchmark run of 2026-10-09 in section 1.

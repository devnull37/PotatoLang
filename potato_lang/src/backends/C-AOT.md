`potato bake program.ptl --to exe [-o program] [--run]` lowers checked Yukon through
P4's existing typed IR, emits `program.c`, and runs `nice -n 10 gcc -std=gnu11 -O3
-march=native -ffp-contract=off -fno-fast-math -fno-math-errno`. `--to c` and `--stdout` expose the C.
Build the compiler and runtime with `cargo build --release --lib --bin potato`.
The linker finds a matching `libpotatolang.a` beside potato or Cargo's hashed archive
in `deps/`; `PTL_AOT_RUNTIME` overrides that path.
This static archive contains ptl_rt, ptl_vm and ptl_tensor plus the AOT boundary adapter.
A standalone ptl_rt static archive is also built by its crate and can accompany it.
The executable embeds its ptl source, so ordinary scripts do not need potato or their
original source file at run time. Runtime imports still need their external module files.
The generated executable is tuned for the baking machine's CPU, per `-march=native`.

C functions contain inferred scalar locals, inline record/tuple values, optional values,
unboxed contiguous lists, loops and direct calls. GCC chooses whole-unit inlining.
Monomorphic representations use P5/P6's closed-world specialization and semantic checks.
Unsupported entries and callers stay in bytecode. The dispatcher probes availability
before preparing native arguments, so rejected layouts and mutating runtime imports
(such as random.shuffle) avoid native conversion. The module VM dispatches calls into
C, and closed top-level bodies use the shared module-lifting path. Eligible closed
module bodies start directly in C with bake-time layout/import descriptions. Checked
HIR, bytecode and source maps are rebuilt from embedded source only for fault replay.
Tensor import plans, shape guards and unsupported module bodies retain eager VM startup.
`PTL_AOT_EAGER=1` forces that startup for measurement. C compilation happens at bake time.

Integer +, -, * and negation use GCC overflow builtins, accumulating sticky local
overflow flags until loop/function exits and before imports or allocation. Guarded
interval proofs remove redundant work for small nonnegative inputs; other inputs take
the checked branches. Division, remainder, power, conversion and shifts preserve the
VM's checked i64 behavior. Scalar float contraction and fast-math are disabled. Closed
finite-input graphs accumulate explicit NaN/Inf flags in frame locals without
per-operation fault branches, publishing them before native calls and at returns.
Functions without checked float operations omit unused publications to preserve GCC
recursion optimization; graphs with nonfinite literals or unknown imports retain immediate checks.
Hardware IEEE exception flags were rejected because ordinary GCC optimization can
remove dead computations or schedule them across the exception test. C flag dependencies
preserve faults from discarded values. Unknown while loops poll every 1024 iterations;
proven short monotone loops check at exit. These changes do not by themselves vectorize
the benchmark hot kernels. `PTL_AOT_IMMEDIATE=1` selects immediate checks at bake time.
Guards preserve
unbound variables after empty loops or conditional definitions, missing returns, and
the VM's logical recursion limit; GCC can remove guards proven redundant. Exact mixed
int/float comparisons and rare numeric edge cases share the Rust numeric implementations.
Tensor imports use the same ptl_tensor kernels as P5. Differentiation with tracked tensors
uses bytecode, including tracked tensors nested inside containers.

Arrays use scoped `restrict` data pointers. RC headers retain their ordinary pointer type:
immutable argument copies can share those headers, and incrementing their RC through two
`restrict` parameters would be undefined C behavior. Mutating data first becomes unique
through the shared COW helpers. Read-only native parameters and short-lived lowering
views borrow storage while their owner remains live; writable callees own their arguments.
Last-use owned locals move into their destination and become null. Constant scalar
list repeats have a function-scoped reusable buffer; aliases and escaping owners retain
ordinary RC/COW semantics. This region eliminates repeated tree allocation without
changing the array-backed tree representation. Compiler locals release storage at last use.
Read-only data pointers may alias when the pointed-to elements are never written.
Bounds checks disappear for recognized range(0,len(xs),1) reads when the index and list
remain unchanged; arbitrary indices, negative indices and writes retain a check.
Unit-step ranges use normal induction because exclusive i64 endpoints cannot overflow.
Pure affine reductions use a guarded closed form, then execute their final iteration to
preserve all locals. Other loop-carried values must remain invariant. Native call depth
travels as a scalar argument, keeping the VM recursion limit while allowing GCC to optimize
recursive code without repeatedly mutating shared context.
Layouts incompatible with P3's flattened element ABI fall back instead of reinterpreting
nested C struct padding. Recursive records, dynamic signatures, closures and some container
operations retain the existing P4/P6 fallback restrictions.

C faults longjmp back to the C entry adapter. The adapter replays just the failing
invocation in bytecode for its exact diagnostic, using recorded host effects to avoid
repeating output, RNG, input and file actions. The executable's `--json` mode supports
stdout/exit/full detailed diagnostic comparison with `potato run --tier vm --json
--format detailed`; timing/tier envelope metadata naturally differs.

The 14-test P8 suite and `scripts/p5-parity.py --bake` exercise that public path, including
dead/overwritten faults, effect replay, COW, empty-loop bounds and affine carried values. Native benchmarks
and their C/Rust/Python peers live in `bench/native/`. Performance claims belong in
`potato_lang/tests/yukon_p8/measurements.txt`, with every missed gate named explicitly.

Reproduce P8b with `nice -n 10 bash potato_lang/tests/yukon_p8/verify-p8b.sh`.

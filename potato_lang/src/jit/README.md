# P4: typed HIR to native IR

`lower_checked(&TypedProgram)` lowers checked Yukon functions to the P3 typed IR.
`lower_hir(&Hir)` is the seam for callers that already guarantee valid F8/F9 HIR.
The default `jit` feature exposes this module. `--no-default-features` keeps the
VM/wasm build independent of Cranelift.

The result contains a verified module, native entries, explicit fallback reasons,
runtime import bindings, and owned string constants. Function IDs are declared
before bodies, so forward calls and recursion work. A rejected callee rejects its
callers transitively; unrelated native functions retain valid remapped IDs.

Scalar arithmetic, control flow, resolved calls, argument defaults and keywords,
records, fixed tuples, typed lists, optional narrowing, and full-rank tensor
indexing lower directly. The lowering preserves source evaluation order,
short-circuiting, one evaluation of comparison-chain operands, list value
semantics, iteration snapshots, and source lines. Other operations with concrete
single-slot signatures become named runtime imports. `hosts` maps each import
ID to its runtime operation for P5/M6 adapter registration. Runtime imports need
registration before JIT compilation.

`EntryStub::prepare` accepts the fully bound argument list in parameter order;
the P5 call binder resolves dynamic keyword/default arguments before this seam.
It validates and converts `ptl_rt::Value` arguments once at entry. Direct typed
native calls bypass this dynamic boundary. Record schemas, container elements,
optional tags, scalar types, numeric promotion, and tensor contracts are checked.
F9 shape descriptors are projected onto parameter indices during lowering,
including record/tuple paths and product constraints. Each invocation uses fresh
symbolic bindings, and no descriptor is attached to a loop or operation. Named
axes already arrive as integer expressions from F9. Leading-ellipsis tensor
signatures need a fixed-rank specialization and currently fall back.

Keep the returned `NativeArgs` alive while borrowing `values()` for a JIT call.
Keep `Lowered.constants` alive for the compiled code's lifetime. Call
`constants.configure(&mut jit, &module)` to register the uniform runtime-handle
RC ABI before compilation. Runtime host adapters must use the same
`Rc<ptl_rt::Value>` pointer ABI. `boundary::take_result` consumes a returned native
value and releases its owned references; its unsafe contract is documented at
that function. Tensor descriptors retain the original buffer, including view
offsets and signed strides.

The `yukon_p4` tests exercise native/reference execution, entry errors and result
ownership, F9 guard equivalence, generated Yukon programs against the R3
interpreter, and an 18-function typed/inferred kernel fixture. Run:

```sh
export CARGO_TARGET_DIR=/root/.cache/ptl-targets/p4
export TMPDIR=/root/.cache/ptl-targets/p4/scratch
mkdir -p "$TMPDIR"
nice -n 10 cargo test --release -j 2 --manifest-path potato_lang/Cargo.toml --test yukon_p4 -- --test-threads=2
nice -n 10 cargo run --release -j 2 --manifest-path potato_lang/Cargo.toml --example p4_measure
```

The measurement example separates frontend, lowering plus verification, JIT
compilation, and warm execution; reports best-of-seven and median times; checks
CPython outputs; and enforces the 20 ms lowering gate on two 20,000-line files
(one large function and 4,000 small functions). The complete E1 manifest still
contains benchmarks awaiting Yukon implementations, so the local kernel coverage
does not replace final measurement against that complete suite.

P5 owns CLI tiering, fallback execution, and host adapters. Recursive inline
record layouts, comprehensions/lambdas, variable-length tuples, slicing, and
unsupported runtime signatures produce explicit fallback reasons.

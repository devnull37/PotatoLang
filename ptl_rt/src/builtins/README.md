R2 provides the shared scalar and container builtin library. It adds no Cargo dependencies.

Tiers create `Runtime::new(host, seed)` (seed 0 by default), then use `call` or `call_with` for
functions, `method` or `method_with` for methods, and `call_mut` (or `shuffle(&mut receiver)`) for
`random.shuffle`. `call` returns `CallResult::Value` or `CallResult::Exit`; an exit does not kill
an embedding process. `Fault` retains the R2xx code; tiers attach spans and stack information.
The resolver must enforce deep `let` and parameter immutability before supplying a mutable receiver.
Every write uses the R1a COW container API.

`Caller::call_in` runs function values for `map`, `filter`, `key=` and `sort`. `function(name)` returns
a registry-indexed `FuncKind::Builtin` value; `constant(name)` supplies `math.pi`, `math.inf`, and
`inf`. It receives a reentrant `BuiltinContext`, so the tier can run nested calls on the same host and RNG
without borrowing another runtime. Registry-backed builtin callbacks work without a tier Caller.
User callbacks and non-local exits from callbacks use the tier Caller and its control-flow handling.
Context-free Rust closures may implement the simpler `Caller::call`.

`Host` injects output, stdin, file operations, wall time, monotonic time and sleep.
`SystemHost` uses the OS; `MemoryHost` captures text and advances a virtual clock for deterministic
tests. A wasm host can implement the same trait. Optional numeric parsing returns `None` on invalid
or out-of-range strings; direct conversions raise R217/R202.

`Philox` is Philox4x32-10 with the seed as the 64-bit key and a 128-bit word position.
Tensors reserve a word interval on `runtime.rng`, then distribute `Philox::word_at(seed, index)`
across workers. Reservations occur in program order, never worker completion order. Reseeding resets
both the position and the cached Gaussian variate. Random API differential tests use CPython Random
methods with an independent Philox entropy provider, since CPython normally uses MT19937.

`builtins.toml` is the signature/purity registry. `scripts/gen-r2-builtins.py` generates
`registry.rs` and `spec/builtins.md`; `--check` checks both without writes. Number/Iterable/Sequence/
Sized/MappingOrPairs are signature categories for F8. M3–M7 entries declare the tensor surface;
R2 does not implement or modify tensors. `scripts/gen-r2-unicode.py` freezes CPython 3.13 Unicode 15.1
classification and casing data, including contextual final-sigma support, into the std-only runtime.

Validation:

```
/root/.cargo/bin/cargo test --manifest-path ptl_rt/Cargo.toml
python3 scripts/gen-r2-builtins.py --check
```

`R2_PYTHON` selects the CPython executable; acceptance requires CPython 3.13 or newer.
The differential fixture covers each Python-named entry at least 20 times, compares repr/output
byte for byte and maps Python exceptions to Yukon fault codes. It includes Unicode, optional
parameters, signed divmod, banker's rounding, preserved input spaces, empty sequences, JSON,
callbacks, random APIs, mixed numeric sums, and modular powers. The RNG tests additionally check a
published zero-key vector and 100,000 words across 1/2/3/8 workers at four seeds.

Integration details to resolve in R3/F8:

- R1a `Value` has no iterator/view variant. `enumerate`, `zip`, `reversed`, `map`, `filter`, and
  `dict.keys/values/items` return eager materialized snapshots. Differential tests consume the
  CPython iterator/view before comparing. Lazy callback timing and live dict-view behavior need
  an iterator/view representation if the same-look rule is intended to cover those observations.
- Yukon strings contain Unicode scalars. `chr` rejects surrogate code points, and JSON rejects
  unpaired surrogate escapes; CPython can store those code points in strings.
- R1a uses deterministic string hashing rather than CPython’s process hash seed. Numeric set
  repr/order is compared byte for byte; textual sets need order normalization for a CPython oracle.
- The complete Yukon program corpus needs F4/R3 to call this library. R2 acceptance runs directly
  against `ptl_rt`; it does not claim whole-program tier parity.

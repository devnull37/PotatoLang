# Yukon P1 VM

`ptl_vm` is the runtime-independent register VM over the shared 16-byte `ptl_rt::Value`.
The front-end compiler and CLI adapter live in `potato_lang/src/vm/yukon.rs` and
`yukon_cli.rs`; `potato run FILE --tier vm` selects this implementation.

The compiler accepts F8 HIR (`compile_hir`) or F7 checked/resolved syntax (`compile`).
The CLI uses the same typed preflight as R3. Function bodies translate lazily on first
entry; the module translates immediately. Locals use fixed slots, direct calls use
function indices, and registers and activation records live in contiguous vectors.
Stable Rust `match` dispatch uses ordinary generic scalar handlers; quickening,
specialized bytecode and inline caches remain P2 work.

Bytecode source spans are held in a side table. Faults retain source text, the stack,
locals, and assertion operands for the common diagnostic renderer. Runtime effects
use an injected `BuiltinContext`, including reentrant higher-order builtin callbacks
and M4 transformed function callbacks. COW mutation freezes indices once, reconstructs
nested paths, and preserves the previous value if a typed mutation boundary fails.
Tests are compiled lazily and run only when selected through `Program.tests` and
`Vm::call_entry`.

## Verification

```sh
$HOME/.cargo/bin/cargo test --release --manifest-path ptl_vm/Cargo.toml
$HOME/.cargo/bin/cargo test --release --manifest-path potato_lang/Cargo.toml --test yukon_vm
$HOME/.cargo/bin/cargo test --release --manifest-path potato_lang/Cargo.toml
python3 ptl_vm/bench/parity.py
python3 ptl_vm/bench/run.py --cpu 7
```

`frames.rs` verifies 10,000 activation records on a 128 KiB native stack, reuse after a
fault or exit, and heap return/COW behavior across frame cleanup. `yukon_vm.rs` checks the
compiler, lazy translation, callbacks, closures, records, loops, typed mutation faults,
selected test bodies, diagnostics, and structural parity with the R3 interpreter
across every `.ptl` file in `tests/yukon/`.

`bench/parity-results.json` records the public CLI's stdout, exit status and detailed
diagnostic JSON comparison. `bench/results.json` contains raw wall-time samples, best
and median results, binary hash, CPU affinity, and the initial shared-host load.
The harness asserts stdout parity before timing and fixes all runtime thread counts
to one. Both tiers use the same executable and source fixtures. Defaults are seven
measurements per tier; `--reference-repeat` can shorten exploratory measurements.

P1's absolute performance acceptance limits are 400 ms for fib(32), 200 ms for loop3m,
and 2 ms for Hello World. These are hard limits: a relative speedup alone does not
satisfy them. See the raw report for pass/fail; current shared-host measurements miss
these limits. The loop fixture follows the roadmap's multiply/remainder workload.

## Integration ownership

All implementation is in the new P1 crate, two new VM adapter/compiler modules,
and P1 tests/benchmarks. The only shared integration edits are the `ptl_vm` dependency,
two VM module exports, and a three-line CLI dispatcher hook. The legacy VM is retained
for existing phase-1 clients. No git write commands or commits are required.

## Current acceptance checkpoint

The public CLI build identified by `bench/results.json` matched **670/670** corpus programs
for stdout, process/embedded exit status, and detailed diagnostic JSON. The focused compiler
suite passed **11/11** release tests. The final VM core passed **4/4** release frame tests.

| Workload | VM best / median (ms) | R3 best (ms) | Speedup | P1 gate | Result |
|---|---:|---:|---:|---:|---|
| fib | 2089.56 / 2486.58 | 33597.88 | 16.08x | 400 ms | FAIL |
| loop3m | 1157.16 / 1878.88 | 5323.16 | 4.60x | 200 ms | FAIL |
| startup | 3.96 / 4.76 | 4.02 | 1.02x | 2 ms | FAIL |

Both tiers were measured seven times, pinned to CPU 7, with one runtime thread.
The shared VPS was running the other work packages concurrently. The absolute gates remain
unmet; dispatch/call throughput and process startup need further work. These results must
not be treated as P1 performance acceptance.

The full project release rerun is blocked by concurrent changes outside P1; the build logs
are in `.tmp/all-release-tests.log` and `.tmp/final-check.log`. The CLI/corpus checkpoint
preceded the final frame-metadata borrowing and exit-cleanup changes; those final changes
are covered by the core release tests and still need a complete project rerun once the
other work packages compile.

A temporary dispatch probe without register bounds checks reduced CPU time by about 10%
on three fib runs, far short of the missing margin. It was not adopted; the delivered
register accesses remain safe Rust.

The last integration rerun (`--no-default-features`) failed in the concurrently added
`potato_lang/src/yukon/shapes/mod.rs` (pattern/type errors and borrowing during HIR
rewrites), outside P1 ownership. The default-feature test command was queued behind
other shared Cargo work; full release certification remains outstanding.

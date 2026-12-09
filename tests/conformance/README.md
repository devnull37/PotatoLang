# Cross-engine conformance

`generate.py` produces deterministic Yukon source from a seed and index. Sixteen
families cover typed/untyped integer limits, float signed zero/subnormals/explicit
infinity, Unicode slices, list/dict/set and nested-record copy-on-write, captured
closures, recursion, break/continue, early returns, conversions and small tensors.
Separate uncaught-error probes include NaN/new infinity, overflow, zero division,
bounds, missing keys, conversion/domain faults, tensor faults and recursion at
997/999/1001 calls. No random test performs filesystem/network operations.

The bounded expression trees follow `scripts/gen-expr-cases.py`; structured
loops follow `potato_lang/tests/yukon_p6/fuzz-loops.py`. Result extraction follows
`scripts/p5-parity.py`, adding default/eager tiering, assembly support detection,
isolated fault probes, batching and reduction.

Build a matching binary and runtime archive (the default features include JIT):

```sh
PTL_AGENT=conformance PTL_THREADS=1 CARGO_TARGET_DIR=/root/.cache/ptl-targets/conformance \
  /root/.cache/ptl-targets/bin/ptl-slot /root/.cargo/bin/cargo build \
  --manifest-path potato_lang/Cargo.toml --lib --bin potato -j 1
```

Fixed-seed CI smoke (2,000 generated cases plus 32 uncaught-error probes):

```sh
PTL_AGENT=conformance PTL_THREADS=1 /root/.cache/ptl-targets/bin/ptl-slot \
  python3 tests/conformance/run.py \
  --binary /root/.cache/ptl-targets/conformance/debug/potato \
  --count 2000 --fault-count 32 --seed 20261013 --jobs 2 \
  --report tests/conformance/smoke.json
```

For a larger campaign, combine the varied-source smoke above with parameter
sweeps. Every sweep case is also a complete standalone program with unique
literal arguments. In a batch, typed and dynamic functions are defined once and
called with each input tuple, preserving fresh local/COW state for every call.
The two functions cross the default 1,000-call threshold in a 2,048-case batch.
This exercises runtime input variation and tier transitions; it does not count
200,000 distinct function ASTs. The varied-source mode supplies AST variation.

```sh
PTL_AGENT=conformance PTL_THREADS=1 /root/.cache/ptl-targets/bin/ptl-slot \
  python3 tests/conformance/campaign.py \
  --binary /root/.cache/ptl-targets/conformance/debug/potato --count 200000
```

The campaign holds one slot across its 64-case/32-fault preflight and sweep.
Direct sweep commands use `--mode sweep --count 200000 --batch-size 2048`.
For more AST variation use `--mode varied --count 200000 --batch-size 512`.
`--start` resumes at a
deterministic index; keep each batch report under a distinct name. `--engines`
can restrict a diagnosis, but must include `interp`. All heavy commands on this
shared VPS must use the slot wrapper. The runner permits only one or two workers,
sets `PTL_THREADS=1`, disables JIT background workers/cache, and keeps transient
sources/C/assembly/executables under `conformance-scratch`, deleting them after
each batch. It never kills processes by name.

Each successful case has independent local state in its own function. Functions
are grouped by family in a single ptl source and hence one C translation unit;
gcc startup and linking are amortized. Begin/end markers preserve each case's
stdout exactly. Counts mean **generated case bodies actually executed**, not
separate CLI launches or necessarily separate native compilations. Native C and
JIT can fall back to VM for unsupported constructs; a native executable result
is not proof that every operation used C. Native/fallback entry counts from
`PTL_AOT_STATS` are recorded separately. Uncaught faults run as standalone files
to compare process status, language exit and runtime error code directly.

Engines: `--tier interp`, `--tier vm`, `--tier jit` with default tiering, JIT with
`PTL_TIER_AFTER=1,1`, `bake --to exe` followed by the resulting C/gcc executable,
and `bake --to asm` followed by `as`/`ld`. Default JIT thresholds in `tier.rs`
are 1,000 calls and 10,000 loop latches. Some generated loops exceed 10,000
latches. The assembly emitter's explicit “not implemented” diagnostic is a
support skip; assembler/linker failures, crashes, timeouts and wrong results
are disagreements. Unsupported mixed batches are checked one member at a time.

Comparison uses stdout without whitespace/float normalization, process status,
language exit, and error code. Timing, source spans, engine labels and diagnostic
prose are excluded. The checker rejects invalid generator output before any
coverage is counted; invalid programs are reported and make the command fail.
The error probes additionally check spec-derived expected codes on interp.

Candidates are saved as `cases/*.ptl` and `cases/*.json`. Rebuild the shared tree
before confirming or publishing findings, then run:

```sh
PTL_AGENT=conformance PTL_THREADS=1 /root/.cache/ptl-targets/bin/ptl-slot \
  python3 tests/conformance/run.py \
  --binary /root/.cache/ptl-targets/conformance/debug/potato --recheck
```

Recheck discards stale disagreements from active edits, shrinks valid source by
removing statements/balanced blocks and simplifying constants, and groups
structurally identical minimized failures. The predicate preserves the original
error code and run/compile phase. Reduction is bounded by `--reduce-budget`
(default 80 trials); the result is locally minimal under the attempted changes,
not a proof of global minimality. JSON stores rebuilt binary identity and exact
outcomes. `FINDINGS.md` records confirmed bugs in code owned by other agents;
conformance may fix interpreter/VM/runtime-core bugs with regression tests.

Harness-only regressions:

```sh
PTL_AGENT=conformance /root/.cache/ptl-targets/bin/ptl-slot \
  python3 -m unittest discover -s tests/conformance -p test_harness.py
```

The design's release gate is 100% corpus parity and **one million** generated
programs without disagreement. A smoke run or a 200,000-case campaign does not
meet that gate. No GitHub workflow is modified here; release tooling owns CI.
When done, remove `/root/.cache/ptl-targets/conformance` and
`/root/.cache/ptl-targets/conformance-scratch` (only these agent-owned directories).

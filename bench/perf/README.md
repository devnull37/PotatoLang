# Yukon performance suite

Run `python3 bench/perf/run.py` from any working directory. The runner builds the
local release `potato` binary, compiles the C references, checks output parity
before it times anything, and writes a raw JSON artifact under `results/`.
Use `--no-build` to use an existing `potato` binary, `--only fib,loop3m` to
select cases, and `--baseline FILE` to fail on a median runtime regression
greater than 10% against a previous artifact.

The manifest contains all 20 rows from section 7.1. Four currently have
executable source triplets: `fib`, `loop3m`, `startup`, and `compile_big`.
`compile_big` generates equivalent 20k-line sources in a temporary directory.
The other workloads are recorded with their dependency/status so follow-on work
can add implementations in place. Typed Yukon runs are reported as unavailable
until whole-program type inference and the typed tier are available. An
unavailable measurement is never silently treated as zero.

Each execution is launched in a fresh process. The runner records wall time,
peak RSS (when `/usr/bin/time` exists), and allocation counts when runtime
instrumentation is available. Allocation counts currently remain null because
the available potato binary and native C references do not expose counters.
Raw samples, medians, best-of-seven values, compile time, host details, parity and
availability reasons are retained in the artifact. A separate `perf stat` pass
records instruction counts when available and permitted; its timing is not
included in the wall samples.

For CI, pass a checked-in or downloaded prior result with `--baseline`; timing
regressions above 10% make the runner exit nonzero. CPU pinning is controlled
with `--cpu N` (Linux `taskset`) and thread counts are set to one by default.
For noisy/shared hosts, retain the raw artifact and compare only equivalent
hosts/builds.

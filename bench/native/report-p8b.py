#!/usr/bin/env python3
"""Append the P8b evidence and refresh only the P8 status in the design document."""
import html, json, math
from pathlib import Path
root=Path(__file__).resolve().parents[2]
d=root/'potato_lang/tests/yukon_p8'
short=json.loads((d/'p8b-short.json').read_text())
long=json.loads((d/'p8b-long.json').read_text())
parity=json.loads((d/'p8b-parity-results.json').read_text())
startup=json.loads((d/'p8b-startup.json').read_text())
tasks=list(long['tasks'])
assert set(tasks)==set(short['tasks']) and len(tasks)==8
assert short['compiler_sha256']==long['compiler_sha256']==startup['compiler_sha256']
assert all(r['compiler_sha256']==long['compiler_sha256'] for cohort in [short,long] for r in cohort['tasks'].values())
assert parity['matched']==parity['programs']==678 and not parity['differences']
assert all(min(row['samples_ms']['c'])>=300 for row in long['tasks'].values())
assert all(row['vm_parity'] for row in short['tasks'].values())
def geo(report):return math.exp(sum(math.log(report['tasks'][t]['ptl_over_c']) for t in tasks)/len(tasks))
def gates(report):return sum(r['median_ms']['ptl']<=r['median_ms']['c'] and r['median_ms']['ptl']<=r['median_ms']['rust'] for r in report['tasks'].values())
def table(report):
    lines=['task                    ptl          C       Rust     ptl/C  ptl/Rust   both']
    for task in tasks:
        m=report['tasks'][task]['median_ms'];gate=m['ptl']<=m['c'] and m['ptl']<=m['rust']
        lines.append(f'{task:16} {m["ptl"]:10.3f} {m["c"]:10.3f} {m["rust"]:10.3f} {m["ptl"]/m["c"]:8.3f}x {m["ptl"]/m["rust"]:8.3f}x {"yes" if gate else "NO":>6}')
    return '\n'.join(lines)
s=startup['median_ms']
text=f'''P8b — native startup, deferred faults and ownership, measured 2026-10-10

Owner goal: ptl <= 1.0x C AND <= Rust on every task. Acceptance remains open.
Original sizes: {gates(short)}/8 both gates; ptl/C geomean {geo(short):.3f}x.
Long sizes: {gates(long)}/8 both gates; ptl/C geomean {geo(long):.3f}x.

Retained changes
Closed native module bodies use bake-time layout/import metadata. Checked HIR,
bytecode, fallback metadata and detailed source maps are rebuilt only for faults.
Tensor plans, shape guards and unsupported module bodies retain eager VM startup.
Empty fresh-process median: ptl {s['ptl']:.3f} ms, C {s['c']:.3f} ms,
eager-metadata control {s['ptl_eager']:.3f} ms ({s['ptl_eager']-s['ptl']:.3f} ms removed).
Frontend work is absent on successful native startup; process/loader cost remains.

Integer overflow builtins OR into sticky frame flags; faults replay bytecode at
loop/function exits and before imports. IEEE fetestexcept was investigated but
rejected: GCC eliminates or schedules operations across checks; value barriers
then constrain optimization. The retained finite-input path ORs explicit NaN/Inf
flags in frame locals without per-op fault branches, publishing them to the shared
context before native calls and at returns. Functions without checked float
operations omit their unused flag/publication: even always-false context writes
were observed to inhibit GCC recursion optimization (fib control 43.009 ms
versus 3.971 ms after removing empty publications). Ordinary C data dependencies preserve even
discarded/overwritten computations. Nonfinite constants and unknown imports keep
the immediate finite semantics. Proven short monotone while loops check at exit;
unproven while loops poll every 1024 iterations to avoid hanging after a fault.
Import barriers prevent effects after a deferred error; prior effects are recorded
and replayed once. Division, shifts, conversions and unsafe indices stay checked.

Read-only native parameters and lowering temporaries borrow their owner's storage.
Owners stay alive through borrowed views; writable callees own copies for COW.
Last-use owners move and become null. A reusable region retains constant scalar
list-repeat buffers; snapshots and escaping owners still use ordinary COW/RC.
binary-trees' immutable buffer is allocated once per work call, rather than once
per iteration; recursive check has no list retain/release traffic or VM fallback.
Depth is passed in a scalar argument, preserving the logical recursion limit.
Guarded integer intervals remove arithmetic and index work for proven small inputs;
the generic branches preserve large/negative input behavior. Unit-step range loops
use ordinary induction: an exclusive i64 upper bound proves ++ cannot overflow.
Pure affine integer reductions use guarded closed forms, executing the final
iteration to preserve all locals. Other loop-carried values must remain invariant.
This removes points' loop without boxing, heap allocation or record/tuple ABI calls.

Verification
678/678 interpreter/VM/JIT/native corpus parity (stdout, process/language exit and
full detailed diagnostics); 14 P8 tests, including deferred dead-value/control-flow
faults, effect barriers, borrowed COW, affine invariants, bounds and recursion limits.
VM-only cargo check passes. All original benchmark outputs match C/Rust/Python/VM.
Long benchmark outputs match C/Rust/native; long Python and VM are not timed.

Method
Shared VPS, nice 10, cargo -j 2, --test-threads=2, PTL_THREADS=1. CPU 7 benchmarks;
corpus checks use CPUs 0-5. Cache /root/.cache/ptl-targets/p8b and scratch
/root/.cache/ptl-targets/p8b-scratch are deleted after durable evidence is saved.
Seven fresh processes in rotated language order; execution includes startup/output,
compilation excluded. C and ptl use -O3 -march=native -ffp-contract=off and
-fno-math-errno; ptl additionally disables fast-math. Rust uses opt-level=3 and
target-cpu=native. Every sample, source/executable/compiler hash and build time is
in p8b-short.json and p8b-long.json. Earlier staged p8b-*.json files are exploratory,
not accepted correctness evidence; two affine corpus divergences and GCC fenv
failures were fixed before this final cohort. Preserving interval facts through
conditionals was dropped: speculative guards inhibited GCC recursion optimization
(fib control 51.915 ms versus 4.095 ms without speculative ranges). A three-sample
frame-local finite-flag control improved nbody/spectral/mandelbrot modestly, without
vectorizing their hot loops. Both controls are saved as separate exploratory JSON. This noisy machine is not isolated.
Short load before/after: {short['load']} / {short['load_after']}.
Long load before/after: {long['load']} / {long['load_after']}.

Original sizes, median whole-process milliseconds
{table(short)}

Long sizes, median whole-process milliseconds; every C sample >=300 ms
fib(41); loop 120,000,000; nbody 4,800,000 steps; spectral-norm n=2400;
mandelbrot 2000x2000; trees depth 13 / 24,000 iterations; sort 6,000,000;
points 1,000,000,000. Same algorithms and layouts as original peers.
{table(long)}

Remaining costs and limits
The owner goal is not met. Native coverage remains complete for all benchmark
functions/module bodies, with no fallback. No claim of full vectorization is made:
the saved GCC reports in p8b-generated/ identify accepted and rejected loops.
nbody: COW/ownership and indexed mutation, strict arithmetic and sticky flag work
still obstruct optimization relative to fixed C/Rust arrays.
spectral-norm: checked index arithmetic, 64-bit index calculations, finite flags,
strict ordered reductions and allocating temporary lists cost more than C's buffers.
mandelbrot: divergent iteration counts, checked integer reductions and finite flags
remain; removing fault branches alone does not yield SIMD for this scalar algorithm.
binary-trees: bounds, overflow and logical-depth guards constrain recursive code
despite borrowed parameters and region reuse. There is no native VM fallback here.
loop3m: Python remainder semantics/generic guards and loop-carried checked values
still constrain the scalar modulo recurrence.
list-sort: ptl and Rust use sort_unstable, C uses generic qsort; ptl also builds a
growing list and copies sorted input. This is a library comparison, not equal kernels.
fib: scalar depth passing permits much stronger GCC recursion optimization.
points: affine elimination wins against C's loop; Rust also eliminates its reduction.
Process startup can decide ptl versus Rust for this now constant-time task.

Reproduce: nice -n 10 bash potato_lang/tests/yukon_p8/verify-p8b.sh
No commits. JIT/code-cache agent files were not edited.
'''
measurement=d/'measurements.txt';old=measurement.read_text();marker='\nP8b —'
measurement.write_text(old.split(marker)[0].rstrip()+'\n\n'+text)
design=root/'docs/DESIGN-YUKON.md';old=design.read_text();a=old.index('**P8 —');b=old.index('**P9 —',a)
status=f'''**P8 — AOT `bake --to exe`.** **P8b implemented and correctness verified
(2026-10-10); performance acceptance remains open.** Deps: P5, P6. Yukon typed IR
to C via GCC -O3, shared static runtime, bake-time native layout/import metadata and
lazy bytecode fault replay. Borrowed parameters/views, COW-preserving moves, reusable
scalar-list regions, sticky faults, guarded ranges and affine reductions preserve
checked semantics. 678/678 interpreter/VM/JIT/native corpus parity, 14 native tests,
VM-only build and original benchmark C/Rust/Python/VM outputs verified. Owner target:
ptl <=1.0x C and <=Rust on every task. Original sizes meet {gates(short)}/8 both gates
(geomean {geo(short):.3f}x C); long sizes meet {gates(long)}/8 (geomean {geo(long):.3f}x C).
Every measured long C run is >=300 ms. Full SIMD acceptance is not achieved; remaining
costs include strict reductions, sticky/bounds/depth checks, list mutation/allocation,
and process startup. Full data and limitations are in
[`measurements.txt`](../potato_lang/tests/yukon_p8/measurements.txt),
with reproduction in `potato_lang/tests/yukon_p8/verify-p8b.sh` and backend details in
[`C-AOT.md`](../potato_lang/src/backends/C-AOT.md).

'''
design.write_text(old[:a]+status+old[b:])
cohorts={name:{'rows':[{ 'task':t,**{k:report['tasks'][t]['median_ms'][k] for k in ['ptl','c','rust']}} for t in tasks],
               'gates':gates(report),'geomean':geo(report)} for name,report in [('long',long),('short',short)]}
page=f'''<!doctype html><html><head><meta charset="utf-8"><style>
body{{margin:0;color:var(--foreground);font-family:var(--font-sans),sans-serif}}
table{{width:100%;border-collapse:collapse;font-size:13px}}
th,td{{padding:9px 4px;text-align:right;border-bottom:1px solid var(--border,#ddd)}}
th:first-child,td:first-child{{text-align:left}}p{{font-size:13px;color:var(--muted-foreground)}}
strong{{color:var(--foreground)}}button{{font:inherit;font-size:12px;padding:5px 10px;border:1px solid var(--border);border-radius:var(--radius,4px);background:transparent;color:var(--foreground);cursor:pointer}}
button[aria-pressed=true]{{background:var(--accent-surface);color:var(--accent-surface-foreground)}}
@media(max-width:440px){{th,td{{font-size:11px;padding:8px 2px}}}}
</style></head><body><p><strong>P8b · median whole-process milliseconds</strong></p>
<button id="long" aria-pressed="true" onclick="show('long')">Long workloads</button>
<button id="short" aria-pressed="false" onclick="show('short')">Original sizes</button>
<p id="method"></p><table><thead><tr><th>Task</th><th>ptl</th><th>C</th><th>Rust</th><th>ptl/C</th><th>ptl/Rust</th></tr></thead><tbody id="rows"></tbody></table>
<p>Empty startup: ptl {s['ptl']:.3f} ms · C {s['c']:.3f} ms · eager ptl {s['ptl_eager']:.3f} ms.<br>
678/678 corpus parity · 14 native tests pass · shared VPS.</p>
<script>const cohorts={json.dumps(cohorts)};
function show(name){{const c=cohorts[name];document.getElementById('rows').innerHTML=c.rows.map(r=>
'<tr><td>'+r.task+'</td><td>'+r.ptl.toFixed(2)+'</td><td>'+r.c.toFixed(2)+'</td><td>'+r.rust.toFixed(2)+'</td><td>'+(r.ptl/r.c).toFixed(3)+'x</td><td>'+(r.ptl/r.rust).toFixed(3)+'x</td></tr>').join('');
document.getElementById('method').textContent='7 rotated samples; '+(name==='long'?'every C sample ≥300 ms. ':'original workload sizes. ')+'Goal remains open: '+c.gates+'/8 meet both C and Rust. Geomean '+c.geomean.toFixed(3)+'x C.';
for(const k of ['long','short'])document.getElementById(k).setAttribute('aria-pressed',k===name?'true':'false');}}
show('long');</script></body></html>'''
(d/'p8b-report.html').write_text(page)
print(table(long))

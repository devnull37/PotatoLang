#!/usr/bin/env python3
"""Summarize saved P8 raw results; requires complete VM/native corpus parity."""
import html, json, math
from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / 'potato_lang/tests/yukon_p8'
r = json.loads((OUT / 'bench-results.json').read_text())
p = json.loads((OUT / 'parity-results.json').read_text())
assert p['matched'] == p['programs'] and not p['differences'], 'Corpus parity is incomplete'
assert len(r['tasks']) == 8 and all(t['vm_parity'] for t in r['tasks'].values())
assert all(t['sources_sha256']['ptl'] for t in r['tasks'].values())
met = sum(t['target_met'] for t in r['tasks'].values())
geomean = math.exp(sum(math.log(t['ptl_over_c']) for t in r['tasks'].values()) / 8)
lines = [
    'P8 — Optimizing C AOT, measured 2026-10-10 (Asia/Dubai)', '',
    'Implementation and correctness verified; performance acceptance remains open.',
    f'Target: ptl <= 1.10x C on every task. Met: {met}/8. Geomean ptl/C: {geomean:.3f}x.', '',
    'What works',
    'potato bake FILE --to exe emits C and links an optimizing GCC executable with the',
    'shared static runtime (ptl_rt, VM, tensor kernels and the AOT adapter). --to c and',
    '--stdout expose C. Default builds require GCC and the matching runtime archive.',
    'Typed whole-program inference/specialization feeds direct C functions, inline',
    'records/tuples, optional values, unboxed integer/float lists, and loops. GCC chooses',
    'whole-unit inlining. Data views use restrict; RC headers may share and are not',
    'restrict-qualified. COW preserves source copies. GCC overflow builtins preserve',
    'checked i64 arithmetic; scalar floats keep finite checks and strict operation order.',
    'Proven range(0,len(xs),1) reads omit checks. Unknown/negative indices retain checks.',
    'Assignment and loop-carried writes invalidate aliases, lengths and constant facts.',
    'Unsupported entries/callers use bytecode; the availability probe avoids converting',
    'rejected arguments. Mutating imports (including random.shuffle), incompatible',
    'nested layouts and dynamic/callback/closure operations retain runtime execution.',
    'Recursive type graphs currently cause whole-program VM fallback. Tensor imports',
    'call the shared ptl_tensor kernels; tracked AD arguments retain VM execution.',
    'Native faults replay bytecode with recorded effects for exact VM diagnostics.', '',
    'Verification',
    f"{p['matched']}/{p['programs']} corpus programs match interp/VM/JIT/native stdout, process",
    'exit, language exit, and full detailed diagnostics. P8 has 10 passing tests, covering',
    'bounds/alias/loop-carried facts, overflow/effect replay, unbound variables, recursion',
    'limits, records/layouts/COW, mixed numerics, binary strings, tensors and fallback.',
    'Earlier full release checkpoint: 412 passed, 2 ignored; the final AOT guards were',
    'checked by the focused P8 suite and full corpus. VM-only cargo check also passed.',
    'All eight benchmark outputs match all four languages and the VM byte-for-byte.', '',
    'Method',
    'QEMU Virtual CPU 2.5+, KVM, 8 vCPUs, x86_64. Measurements pin CPU 7; our concurrent',
    'corpus validation uses CPUs 0-5. PTL_THREADS=1. This is a busy shared VPS, not an',
    'isolated machine: medians and minima vary substantially, and no universal claim',
    'should be inferred. Every raw sample and source hash is in bench-results.json.',
    f"Load before: {r['load']}; after: {r.get('load_after')}. Driver/subjects nice: {r['nice']}.",
    f"Versions: {r['versions']['gcc']}; {r['versions']['rust']}; {r['versions']['python']}.",
    'Builds/benchmarks use nice -n 10 (inherited by measured subjects), cargo -j 2,',
    '--test-threads=2, CARGO_TARGET_DIR=/root/.cache/ptl-targets/p8 and',
    'TMPDIR=/root/.cache/ptl-targets/p8-scratch. Nested build niceness can reach 19.',
    'GCC: -std=gnu11 -O3 -march=native -ffp-contract=off -fno-fast-math; static runtime',
    'linked with --gc-sections. C peers: -O3 -march=native -ffp-contract=off.',
    'Rust peers: -C opt-level=3 -C target-cpu=native. Shared Rust runtime: cargo release',
    'with profile.release.package.potatolang.codegen-units=16. Python runs its source.',
    'Seven fresh-process samples per language, rotated order. Median elapsed execution',
    'includes loader, process startup, and output; compilation is excluded and recorded',
    'separately. Native startup rebuilds checked bytecode/host metadata from embedded',
    'source. No C compilation or JIT compilation happens during native execution.', '',
    'These are original deterministic equivalents, not canonical Benchmarks Game sources.',
    'fib(35); loop3m modulo checksum; five-body softened nbody, 20,000 steps;',
    'spectral-norm n=300, 10 iterations; mandelbrot 400x400, 50 iterations;',
    'binary-trees depth 13, 128 complete array-backed trees (all languages same layout);',
    'list-sort 150,000 integers; points 10,000,000 inline records/tuples.',
    'The tree parameter is inferred, avoiding an unrelated VM whole-list annotation',
    'scan on every recursive call. Rust black_box prevents whole-input compile-time',
    'evaluation; compiler algebraic transforms and ptl specialization remain allowed.', '',
    'Median whole-process execution, milliseconds',
    f"{'task':16} {'ptl':>10} {'C':>10} {'Rust':>10} {'Python':>12} {'ptl/C':>9} {'<=1.10':>8}",
]
rows = []
for name, t in r['tasks'].items():
    m = t['median_ms']
    lines.append(f"{name:16} {m['ptl']:10.3f} {m['c']:10.3f} {m['rust']:10.3f} {m['python']:12.3f} {t['ptl_over_c']:8.2f}x {'yes' if t['target_met'] else 'NO':>8}")
    cells = ''.join(f'<td>{m[k]:,.3f}</td>' for k in ('ptl', 'c', 'rust', 'python'))
    rows.append(f'<tr><th scope="row">{html.escape(name)}</th>{cells}<td class="{"pass" if t["target_met"] else "miss"}">{t["ptl_over_c"]:.2f}×</td></tr>')
lines += ['', 'Best observed execution, milliseconds (independent minima, not a paired ratio)',
          f"{'task':16} {'ptl':>10} {'C':>10} {'Rust':>10} {'Python':>12}"]
for name, t in r['tasks'].items():
    b = t['best_ms']; lines.append(f"{name:16} {b['ptl']:10.3f} {b['c']:10.3f} {b['rust']:10.3f} {b['python']:12.3f}")
lines += ['', 'Coverage and remaining costs',
    'Every timed ptl task reports all of its functions and module body native, with',
    'fallback=[]. The emitted points loop contains inline records/tuples and no heap',
    'allocation; a P8 allocation counter was not run. Explanations below come from',
    'generated-code inspection, not a quantitative attribution profile.',
    'fib: checked arithmetic and logical depth tracking constrain recursion optimization.',
    'loop3m: checked i64 multiply/add and Python signed remainder semantics remain.',
    'nbody: heap list headers/COW/RC and indexed-write checks remain even for five-element',
    'lists; finite arithmetic checks constrain optimization versus C/Rust fixed arrays.',
    'spectral-norm: checked integer index arithmetic and strict finite/division checks',
    'remain in the inner loop; data/length/ownership facts are conservative.',
    'mandelbrot: finite checks and checked iteration/checksum arithmetic remain.',
    'binary-trees: recursive calls repeatedly retain/release list arguments, track depth',
    'and check indices; C uses borrowed pointers. This is the largest remaining gap.',
    'list-sort: specialized raw integer sort uses Rust sort_unstable, while C qsort uses',
    'a generic comparator. Equal integers are indistinguishable under value semantics.',
    'This measures standard library choices; C could also implement a specialized sort.',
    'points: checked reduction inhibits algebraic/vector transforms available to C/Rust.',
    'All rows also include ptl frontend/metadata startup and the static runtime loader.',
    'Next performance work: borrow read-only native parameters, release dead source',
    'owners, widen safe data/length views, strengthen range/overflow proofs, and encode',
    'bytecode/host metadata at bake time instead of rebuilding it at startup.', '',
    'Reproduce: nice -n 10 bash potato_lang/tests/yukon_p8/verify.sh',
    'The verification script saves raw results, regenerates this report and deletes',
    'both required cache/scratch directories on exit. No commits were made.',
]
(OUT / 'measurements.txt').write_text('\n'.join(lines) + '\n')
page = '''<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><style>
body{margin:0;color:var(--foreground);font-family:var(--font-sans,system-ui)}
table{width:100%;border-collapse:collapse;font-size:clamp(10px,1.7vw,13px)}
caption{text-align:left;font-size:14px;font-weight:600;padding-bottom:10px}
th,td{padding:9px 4px;border-bottom:1px solid var(--border,#ccc)}
thead th{color:var(--muted-foreground);font-weight:500}th{text-align:left}
td,thead th:not(:first-child){text-align:right;font-family:var(--font-mono,monospace);font-variant-numeric:tabular-nums}
.pass{color:var(--success,#159447);font-weight:700}.miss{color:var(--warning,#b67d18)}
p{font-size:12px;line-height:1.5;color:var(--muted-foreground);margin:10px 0 0}
.scroll{overflow-x:auto}
</style></head><body><div class="scroll"><table><caption>Native benchmark medians · milliseconds</caption><thead><tr><th>Task</th><th>ptl</th><th>C</th><th>Rust</th><th>Python</th><th>ptl/C</th></tr></thead><tbody>'''
page += ''.join(rows) + f'''</tbody></table></div><p>Target ≤1.10× C: {met}/8 met. Seven rotated fresh-process samples, startup included. CPU 7, nice 10, shared VPS.</p><p>All eight workloads ran natively and matched all four languages and the VM byte-for-byte. GCC 14.2 · Rust 1.99 · Python 3.13.5.</p></body></html>'''
(OUT / 'report.html').write_text(page)
design = ROOT / 'docs/DESIGN-YUKON.md'
text = design.read_text()
start = text.index('**P8 —')
end = text.index('**P9 —', start)
passed = ', '.join(name for name, task in r['tasks'].items() if task['target_met']) or 'none'
section = f"""**P8 — AOT `bake --to exe`.** **Implemented and correctness verified (2026-10-10);
performance acceptance remains open.** Deps: P5, P6. Out: whole-program-inferred/specialized
Yukon typed IR to C, optimized with `gcc -O3 -march=native`, linked with the shared static
`ptl_rt`/VM/tensor runtime. Inline records/tuples, unboxed lists, direct calls, scoped `restrict`
data views, checked integer arithmetic and conservative bounds proofs; unsupported entries
retain bytecode. LLVM is not required. Revised acceptance: corpus parity and every native
benchmark within 1.10x C built with the same GCC flags. Results: {p['matched']}/{p['programs']}
interp/VM/JIT/native corpus parity, 10 native parity tests and all eight benchmark outputs
matching the VM and C/Rust/Python twins. {met}/8 C performance gates met ({passed}); geomean
{geomean:.3f}x C. Remaining costs include checked arithmetic, RC/bounds/depth checks, and
frontend/metadata startup. Full results and reproduction commands are in
[`potato_lang/tests/yukon_p8/measurements.txt`](../potato_lang/tests/yukon_p8/measurements.txt);
backend details are in [`C-AOT.md`](../potato_lang/src/backends/C-AOT.md).

"""
design.write_text(text[:start] + section + text[end:])
print(f'Reported {met}/8 C gates; corpus {p["matched"]}/{p["programs"]}; geomean {geomean:.3f}x C')

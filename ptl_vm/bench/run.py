#!/usr/bin/env python3
"""P1 acceptance benchmarks: parity first, pinned CPU, wall time, best/median of seven."""
import argparse, hashlib, json, os, pathlib, platform, statistics, subprocess, time

ROOT = pathlib.Path(__file__).resolve().parents[2]
parser = argparse.ArgumentParser()
parser.add_argument('--binary', type=pathlib.Path, default=ROOT / 'potato_lang/target/release/potato')
parser.add_argument('--output', type=pathlib.Path, default=ROOT / 'ptl_vm/bench/results.json')
parser.add_argument('--repeat', type=int, default=7)
parser.add_argument('--cpu', type=int)
parser.add_argument('--reference-repeat', type=int, default=7)
args = parser.parse_args()
if hasattr(os, 'sched_getaffinity'):
    cpu = args.cpu if args.cpu is not None else min(os.sched_getaffinity(0))
    os.sched_setaffinity(0, {cpu})
else:
    cpu = None
for key in ('PTL_NUM_THREADS', 'OMP_NUM_THREADS', 'OPENBLAS_NUM_THREADS', 'MKL_NUM_THREADS'):
    os.environ[key] = '1'
report = {'platform': platform.platform(), 'binary_sha256': hashlib.sha256(args.binary.read_bytes()).hexdigest(), 'load_average': os.getloadavg(), 'cpu_affinity': cpu, 'repetitions': args.repeat, 'reference_repetitions': args.reference_repeat, 'binary': str(args.binary.resolve()), 'benchmarks': {}}
for name, expected, gate in [('startup', 'Hello, World\n', 2), ('fib', '2178309\n', 400), ('loop3m', '8999997\n', 200)]:
    path = ROOT / 'ptl_vm/bench' / (name + '.ptl')
    outputs = {}
    for tier in ('interp', 'vm'):
        result = subprocess.run([str(args.binary), 'run', str(path), '--tier', tier, '--json'], text=True, capture_output=True, check=True)
        data = json.loads(result.stdout)
        outputs[tier] = (data['exit'], data['stdout'], data.get('error'))
    assert outputs['vm'] == outputs['interp'], (name, outputs)
    assert outputs['vm'][:2] == (0, expected), (name, outputs)
    row = {'gate_ms': gate, 'tiers': {}}
    # Alternate tiers to reduce systematic bias from the shared VPS load.
    samples = {tier: [] for tier in outputs}
    for i in range(args.repeat):
        for tier in (('vm', 'interp') if i % 2 else ('interp', 'vm')):
            if tier == 'interp' and i >= args.reference_repeat:
                continue
            start = time.perf_counter_ns()
            result = subprocess.run([str(args.binary), 'run', str(path), '--tier', tier], text=True, capture_output=True, check=True)
            elapsed = (time.perf_counter_ns() - start) / 1e6
            assert result.stdout == expected, (name, tier, result)
            samples[tier].append(elapsed)
    for tier, times in samples.items():
        row['tiers'][tier] = {'wall_ms': times, 'best_ms': min(times), 'median_ms': statistics.median(times)}
    row['speedup'] = row['tiers']['interp']['best_ms'] / row['tiers']['vm']['best_ms']
    row['acceptance_pass'] = row['tiers']['vm']['best_ms'] <= gate
    report['benchmarks'][name] = row
    args.output.write_text(json.dumps(report, indent=2) + '\n')
    print(name, json.dumps(row), flush=True)

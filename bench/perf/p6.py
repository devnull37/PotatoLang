#!/usr/bin/env python3
"""P6 typed optimization probes, CPython and gcc -O2; rotated best/median of 7."""
import argparse, hashlib, importlib.util, json, os, platform, statistics, sys, tempfile, time
from pathlib import Path
HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
spec = importlib.util.spec_from_file_location('perf', HERE / 'run.py')
perf = importlib.util.module_from_spec(spec); spec.loader.exec_module(perf)
def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--before', type=Path, required=True)
    parser.add_argument('--after', type=Path, required=True)
    parser.add_argument('--json', type=Path, required=True)
    parser.add_argument('--cpu', type=int, default=7)
    parser.add_argument('--runs', type=int, default=7)
    args = parser.parse_args()
    env = perf.runner_env(); env['PTL_THREADS'] = '1'
    rows = []
    with tempfile.TemporaryDirectory(prefix='p6-numeric-') as scratch:
        for name in ['points', 'sum_floats', 'bounds', 'inline']:
            base = HERE / 'p6' / name
            dest = Path(scratch) / name
            start = time.monotonic()
            perf.call(['cc', '-O2', '-ffp-contract=off', '-std=c11', str(base.with_suffix('.c')), '-o', str(dest)], timeout=180, env=env)
            compile_s = time.monotonic() - start
            commands = {'python': [sys.executable, str(base.with_suffix('.py'))], 'c_O2': [str(dest)]}
            for label, binary in [('before', args.before), ('after', args.after)]:
                for tier in ['default', 'jit']:
                    commands[label + '_' + tier] = [str(binary), 'run', str(base.with_suffix('.ptl'))] + ([] if tier == 'default' else ['--tier', tier])
            outputs = {k: perf.sample(c, timeout=60, env=env, cpu=args.cpu)['stdout'] for k, c in commands.items()}
            if len(set(outputs.values())) != 1: raise RuntimeError(f'{name}: parity mismatch {outputs}')
            samples = {k: [] for k in commands}
            for round in range(args.runs):
                keys = list(commands); keys = keys[round % len(keys):] + keys[:round % len(keys)]
                for key in keys:
                    value = perf.sample(commands[key], timeout=60, env=env, cpu=args.cpu)
                    if value['stdout'] != outputs['python']: raise RuntimeError(f'{name}/{key}: changed output')
                    samples[key].append({k:v for k,v in value.items() if k not in ('stdout', 'stderr')})
            tiers = {k: {'best_s': min(v['wall_s'] for v in vs), 'median_s': statistics.median(v['wall_s'] for v in vs), 'samples': vs} for k,vs in samples.items()}
            row = {'benchmark':name, 'parity':True, 'stdout': outputs['python'], 'c_compile_s': compile_s, 'tiers': tiers}
            rows.append(row); print(json.dumps(row), flush=True)
    data = {'schema':'ptl.p6-numeric/1', 'runs':args.runs, 'cpu_pin':args.cpu, 'threads':1, 'python':platform.python_version(), 'c_flags':'-O2 -ffp-contract=off', 'load':os.getloadavg(), 'binaries':{label:hashlib.sha256(binary.read_bytes()).hexdigest() for label,binary in [('before',args.before),('after',args.after)]}, 'rows':rows}
    args.json.write_text(json.dumps(data, indent=2)+'\n')
    for row in rows:
        t=row['tiers']; print(f"{row['benchmark']}: after {t['after_default']['best_s']*1000:.3f} ms; before {t['before_default']['best_s']*1000:.3f} ms; CPython {t['python']['best_s']/t['after_default']['best_s']:.2f}x; gcc -O2 {t['after_default']['best_s']/t['c_O2']['best_s']:.2f}x", flush=True)
if __name__=='__main__': main()

#!/usr/bin/env python3
"""P5 tier adapter for E1's bench/perf and phase-2 bench/speed workloads.

Uses the existing perf runner's parity, process wall/RSS, instruction-count,
best/median and CPU-pinning helpers. New canonical fixtures preserve each Python
reference's work. No cargo builds, and no changes to legacy benchmark fixtures.
"""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import platform
import statistics
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
spec = importlib.util.spec_from_file_location('perf', HERE / 'run.py')
perf = importlib.util.module_from_spec(spec)
spec.loader.exec_module(perf)

def main(default_suite='perf'):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--binary', type=Path, default=Path(os.environ.get('POTATO_BIN', '/root/.cache/ptl-targets/p5/release/potato')))
    p.add_argument('--suite', choices=['perf', 'speed'], default=default_suite)
    p.add_argument('--only')
    p.add_argument('--runs', type=int, default=7)
    p.add_argument('--cpu', type=int)
    p.add_argument('--timeout', type=int, default=600)
    p.add_argument('--json', type=Path, required=True)
    p.add_argument('--tiers', default='default,vm,jit')
    a = p.parse_args()
    if a.runs < 1: p.error('--runs must be positive')
    base = ROOT / 'bench' / a.suite
    names = a.only.split(',') if a.only else (['fib','loop3m','startup'] if a.suite=='perf' else ['fib','loops','strings','lists'])
    env = perf.runner_env()
    env['PTL_THREADS'] = '1'
    rows = []
    with tempfile.TemporaryDirectory(prefix='p5-bench-') as scratch:
        for name in names:
            commands = {'python':[sys.executable, str(base / (name+'.py'))]}
            for tier in a.tiers.split(','):
                commands[tier] = [str(a.binary),'run',str(base/'p5'/(name+'.ptl'))] + ([] if tier=='default' else ['--tier',tier])
            compile_s = None
            if a.suite=='perf' and (base/(name+'.c')).exists():
                dest=Path(scratch)/name
                compile_s=perf.compile_c(base/(name+'.c'),dest,'cc',env)
                commands['c']=[str(dest)]
            outputs, failures = {}, {}
            for tier, cmd in commands.items():
                try:
                    outputs[tier] = perf.sample(cmd, timeout=a.timeout, env=env, cpu=a.cpu)['stdout']
                except RuntimeError as error:
                    if tier == 'python': raise
                    failures[tier] = str(error)
                    print(f'{name}/{tier}: unavailable: {error}', flush=True)
            if len(set(outputs.values()))!=1: raise RuntimeError(f'{name}: output mismatch: {outputs!r}')
            samples={tier:[] for tier in commands}
            # Rotate ordering on the shared host rather than timing every sample of
            # one engine before another. Each observation is a fresh process.
            for round in range(a.runs):
                keys=list(commands);keys=keys[round%len(keys):]+keys[:round%len(keys)]
                for tier in keys:
                    if tier in failures: continue
                    try:
                        one=perf.sample(commands[tier],timeout=a.timeout,env=env,cpu=a.cpu)
                    except RuntimeError as error:
                        failures[tier] = str(error)
                        continue
                    if one['stdout']!=outputs['python']:raise RuntimeError(f'{name}/{tier}: changed output')
                    samples[tier].append({k:v for k,v in one.items() if k not in ('stdout','stderr')})
            tiers={}
            for tier,observations in samples.items():
                if tier in failures:
                    tiers[tier] = {'available':False, 'reason':failures[tier], 'completed_samples':observations}
                    continue
                times=[x['wall_s'] for x in observations]
                tiers[tier]={'available':True,'samples':observations,'best_s':min(times),'median_s':statistics.median(times),**perf.instruction_count(commands[tier],timeout=a.timeout,env=env,cpu=a.cpu)}
            row={'benchmark':name,'stdout':outputs['python'],'parity':None if failures else True,'timeout_s':a.timeout,'c_compile_s':compile_s,'tiers':tiers}
            rows.append(row)
            print(json.dumps(row),flush=True)
    data={'schema':'ptl.p5-perf/1','suite':a.suite,'runs':a.runs,'cpu_pin':a.cpu,'threads':1,'python':platform.python_version(),'platform':platform.platform(),'load':os.getloadavg(),'binary_sha256':hashlib.sha256(a.binary.read_bytes()).hexdigest(),'rows':rows,'notes':['All process start, checking, lowering, cold compilation and tier-up are included in wall time.','C compilation is separate. Allocation instrumentation is unavailable.','Fixtures cover the runnable perf subset, not the complete release suite.']}
    a.json.parent.mkdir(parents=True,exist_ok=True);a.json.write_text(json.dumps(data,indent=2)+'\n')
    for row in rows:
        py=row['tiers']['python']
        for tier in ['default','jit']:
            if tier in row['tiers'] and 'best_s' in row['tiers'][tier]:
                x=row['tiers'][tier];print(f"{row['benchmark']}/{tier}: best {x['best_s']*1000:.3f} ms; median {x['median_s']*1000:.3f} ms; CPython best speedup {py['best_s']/x['best_s']:.2f}x")
    return 0
if __name__=='__main__':raise SystemExit(main())

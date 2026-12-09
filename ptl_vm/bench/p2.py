#!/usr/bin/env python3
"""P2: same-binary generic/quickened comparison and CPython 3.13, best of seven.

The currently available Yukon compute fixtures (fib/loop3m) and three focused
P2 probes are included.
This report does not certify the full E1 untyped-suite geomean.
"""
import argparse, hashlib, json, math, os, pathlib, platform, resource, statistics, subprocess, time
ROOT = pathlib.Path(__file__).resolve().parents[2]
p = argparse.ArgumentParser()
p.add_argument('--binary', type=pathlib.Path, required=True)
p.add_argument('--python', default='python3.13')
p.add_argument('--cpu', type=int, default=7)
p.add_argument('--repeat', type=int, default=7)
p.add_argument('--output', type=pathlib.Path, default=ROOT/'ptl_vm/bench/p2-results.json')
a = p.parse_args()
os.sched_setaffinity(0, {a.cpu})
for key in ['PTL_NUM_THREADS','OMP_NUM_THREADS','OPENBLAS_NUM_THREADS','MKL_NUM_THREADS']:
    os.environ[key] = '1'
report = {'schema':'ptl.p2-perf/1','platform':platform.platform(),'cpu_affinity':a.cpu,
    'python_version':subprocess.check_output([a.python,'--version'],text=True).strip(),
    'binary':str(a.binary.resolve()),'binary_sha256':hashlib.sha256(a.binary.read_bytes()).hexdigest(),
    'load_average':os.getloadavg(),'repetitions':a.repeat,'benchmarks':{},
    'full_suite_acceptance':'unverified: E1 has no runnable Yukon fixtures for most suite entries'}
programs = [('fib','2178309\n'),('loop3m','8999997\n'),('p2-fields','600000\n'),('p2-calls','19999900000\n'),('p2-floats','312500.0\n'),('startup','Hello, World\n')]
# Use identical source/workload, rather than E1's legacy loop fixture (different arithmetic).
python_sources = {
    'fib':'def fib(n):\n    if n < 2: return n\n    return fib(n-1)+fib(n-2)\nprint(fib(32))\n',
    'loop3m':'i=0\ns=0\nwhile i<3000000:\n    s=s+i*2%7\n    i+=1\nprint(s)\n',
    'p2-fields':'from dataclasses import dataclass\n@dataclass\nclass Point:\n    x:int\n    y:int\n    z:int\ndef field(p): return p.z\np=Point(1,2,3)\ni=total=0\nwhile i<200000:\n    total+=field(p)\n    i+=1\nprint(total)\n',
    'p2-calls':'def identity(x): return x\ndef apply(f,x): return f(x)\ni=total=0\nwhile i<200000:\n    total+=apply(identity,i)\n    i+=1\nprint(total)\n',
    'p2-floats':'i=0\ntotal=0.0\nx=1.25\nwhile i<500000:\n    total=total+x*0.5\n    i+=1\nprint(total)\n',
    'startup':'print("Hello, World")\n'}
for name,expected in programs:
    commands = {'generic':[str(a.binary),'run',str(ROOT/'ptl_vm/bench'/f'{name}.ptl'),'--tier','vm'],
        'quickened':[str(a.binary),'run',str(ROOT/'ptl_vm/bench'/f'{name}.ptl'),'--tier','vm'],
        'python':[a.python,'-c',python_sources[name]]}
    samples={k:[] for k in commands}
    for i in range(a.repeat):
        # Rotate ordering to reduce systematic effects of competing work packages.
        order=list(commands);order=order[i%3:]+order[:i%3]
        for tier in order:
            env=dict(os.environ,PTL_VM_QUICKEN='0' if tier=='generic' else '1')
            start_cpu=resource.getrusage(resource.RUSAGE_CHILDREN);start=time.perf_counter_ns()
            r=subprocess.run(commands[tier],env=env,capture_output=True,text=True,check=True)
            wall=(time.perf_counter_ns()-start)/1e6;end_cpu=resource.getrusage(resource.RUSAGE_CHILDREN)
            cpu=(end_cpu.ru_utime+end_cpu.ru_stime-start_cpu.ru_utime-start_cpu.ru_stime)*1000
            assert r.stdout==expected,(name,tier,r.stdout,r.stderr)
            samples[tier].append({'wall_ms':wall,'cpu_ms':cpu})
    row={'tiers':{tier:{'samples':values,'best_ms':min(x['wall_ms'] for x in values),
        'median_ms':statistics.median(x['wall_ms'] for x in values),
        'best_cpu_ms':min(x['cpu_ms'] for x in values)} for tier,values in samples.items()}}
    row['quickening_speedup']=row['tiers']['generic']['best_ms']/row['tiers']['quickened']['best_ms']
    row['vs_cpython']=row['tiers']['python']['best_ms']/row['tiers']['quickened']['best_ms']
    if name=='fib':row['acceptance_280ms']=row['tiers']['quickened']['best_ms']<=280
    report['benchmarks'][name]=row
    a.output.write_text(json.dumps(report,indent=2)+'\n')
    print(name, {k:v for k,v in row.items() if k!='tiers'},
        {k:round(v['best_ms'],2) for k,v in row['tiers'].items()},flush=True)
report['available_compute_geomean_vs_cpython']=math.sqrt(math.prod(report['benchmarks'][n]['vs_cpython'] for n in ['fib','loop3m']))
report['available_compute_geomean_quickening']=math.sqrt(math.prod(report['benchmarks'][n]['quickening_speedup'] for n in ['fib','loop3m']))
a.output.write_text(json.dumps(report,indent=2)+'\n')
print('compute_geomean_vs_cpython',report['available_compute_geomean_vs_cpython'],flush=True)

#!/usr/bin/env python3
"""Measure fresh-process empty native startup, including the eager metadata control."""
import argparse, hashlib, json, os, statistics, subprocess, time
from pathlib import Path
p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--binary',type=Path,required=True)
p.add_argument('--scratch',type=Path,required=True)
p.add_argument('--output',type=Path,required=True)
p.add_argument('--samples',type=int,default=101)
p.add_argument('--cpu',type=int,default=7)
a=p.parse_args()
os.sched_setaffinity(0,{a.cpu})
env=dict(os.environ,TMPDIR=str(a.scratch),PTL_THREADS='1')
a.scratch.mkdir(parents=True,exist_ok=True)
source=a.scratch/'empty.ptl'; source.write_text('')
c=a.scratch/'empty.c'; c.write_text('int main(void){return 0;}\n')
native=a.scratch/'empty.ptl.exe'; peer=a.scratch/'empty.c.exe'
subprocess.run([str(a.binary),'bake',str(source),'--to','exe','-o',str(native)],env=env,check=True,capture_output=True)
subprocess.run(['gcc','-O3',str(c),'-o',str(peer)],env=env,check=True)
times={k:[] for k in ['ptl','c','ptl_eager']}
for i in range(a.samples):
    order=list(times); order=order[i%3:]+order[:i%3]
    for lang in order:
        run_env=dict(env)
        if lang=='ptl_eager': run_env['PTL_AOT_EAGER']='1'
        start=time.perf_counter_ns()
        r=subprocess.run([str(peer if lang=='c' else native)],env=run_env,capture_output=True,check=True)
        assert r.stdout==b'' and r.stderr==b''
        times[lang].append((time.perf_counter_ns()-start)/1e6)
report={'samples_ms':times,'median_ms':{k:statistics.median(v) for k,v in times.items()},
        'best_ms':{k:min(v) for k,v in times.items()},'cpu':a.cpu,'nice':os.getpriority(os.PRIO_PROCESS,0),
        'compiler_sha256':hashlib.sha256(a.binary.read_bytes()).hexdigest(),
        'native_sha256':hashlib.sha256(native.read_bytes()).hexdigest(),
        'c_sha256':hashlib.sha256(peer.read_bytes()).hexdigest()}
a.output.write_text(json.dumps(report,indent=2)+'\n')
print(json.dumps({k:report[k] for k in ['median_ms','best_ms']},indent=2))

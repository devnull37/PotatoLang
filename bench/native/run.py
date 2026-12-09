#!/usr/bin/env python3
"""Build and time equivalent ptl/C/Rust/Python workloads; save every sample and parity result."""
import argparse, hashlib, json, os, platform, statistics, subprocess, time
from pathlib import Path
ROOT=Path(__file__).resolve().parents[2]
D=Path(__file__).parent
TASKS=['fib','loop3m','nbody','spectral-norm','mandelbrot','binary-trees','list-sort','points']
p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--binary',type=Path,default=Path('/root/.cache/ptl-targets/p8/release/potato'))
p.add_argument('--scratch',type=Path,default=Path('/root/.cache/ptl-targets/p8-scratch'))
p.add_argument('--output',type=Path,default=ROOT/'potato_lang/tests/yukon_p8/bench-results.json')
p.add_argument('--samples',type=int,default=7)
p.add_argument('--cpu',type=int)
p.add_argument('--skip-vm-parity',action='store_true')
p.add_argument('--vm-timeout',type=int,default=600)
p.add_argument('--languages',default='ptl,c,rust,python',help='Comma-separated measured languages (C and ptl required).')
p.add_argument('--tasks',default=','.join(TASKS))
p.add_argument('--fixtures',type=Path,default=D)
p.add_argument('--inputs',type=Path,help='JSON {task: stdin text}: the workload size is read at run time by every language (fair set).')
p.add_argument('--min-c-ms',type=float,default=0,help='Reject a cohort if any C sample is shorter.')
a=p.parse_args()
D=a.fixtures
inputs=json.loads(a.inputs.read_text()) if a.inputs else {}
TASKS=a.tasks.split(',')
languages=a.languages.split(',')
a.scratch.mkdir(parents=True,exist_ok=True)
env=dict(os.environ,TMPDIR=str(a.scratch),PTL_THREADS='1',PYTHONDONTWRITEBYTECODE='1',PTL_CODE_CACHE_DIR=str(a.scratch/'code-cache'),PATH='/root/.cargo/bin:'+os.environ['PATH'])
if a.cpu is not None: os.sched_setaffinity(0,{a.cpu})
def run(cmd,timeout=120,stdin=None):
    start=time.perf_counter_ns()
    # Inherit the driver's nice 10; avoid adding ten again to measured children.
    priority=os.getpriority(os.PRIO_PROCESS,0)
    prefix=['nice','-n',str(max(0,10-priority))] if priority<10 else []
    r=subprocess.run(prefix+list(map(str,cmd)),env=env,capture_output=True,timeout=timeout,input=stdin)
    elapsed=(time.perf_counter_ns()-start)/1e6
    if r.returncode: raise RuntimeError(f'{cmd}: exit {r.returncode}\n{r.stderr.decode()}\n{r.stdout.decode()}')
    return r.stdout,elapsed,r.stderr.decode()
versions={n:run(cmd)[0].decode().splitlines()[0] for n,cmd in [('gcc',['gcc','--version']),('rust',['rustc','--version']),('python',['python3','--version'])]}
report={'schema':'ptl.p8-native/1','compiler_sha256':hashlib.sha256(a.binary.read_bytes()).hexdigest(),'samples':a.samples,'versions':versions,'platform':platform.platform(),'affinity':sorted(os.sched_getaffinity(0)),'load':os.getloadavg(),'nice':os.getpriority(os.PRIO_PROCESS,0),'flags':{'C':'-O3 -march=native -ffp-contract=off -fno-math-errno','Rust':'-C opt-level=3 -C target-cpu=native','ptl':'gcc -O3 -march=native -ffp-contract=off -fno-fast-math -fno-math-errno (checked arithmetic)'},'tasks':{}}
print(f"{'task':16} {'ptl ms':>10} {'C ms':>10} {'Rust ms':>10} {'Python ms':>11} {'ptl/C':>8}",flush=True)
for task in TASKS:
    # Keep generated ptl C beside its executable without the C peer overwriting it.
    binaries={lang:a.scratch/(task+'.'+lang+'.exe') for lang in ('ptl','c','rust')}
    stdin=inputs[task].encode() if task in inputs else None
    extra={'c_checked':('c','.checked.c'),'rust_checked':('rust','.checked.rs')}
    compile_ms={}
    compiler_hash=hashlib.sha256(a.binary.read_bytes()).hexdigest()
    _,compile_ms['ptl'],coverage=run([a.binary,'bake',D/(task+'.ptl'),'--to','exe','-o',binaries['ptl']])
    _,compile_ms['c'],_=run(['gcc','-O3','-march=native','-ffp-contract=off','-fno-math-errno',D/(task+'.c'),'-lm','-o',binaries['c']])
    _,compile_ms['rust'],_=run(['rustc','-C','opt-level=3','-C','target-cpu=native',D/(task+'.rs'),'-o',binaries['rust']])
    for lang,(kind,suffix) in extra.items():
        src=D/(task+suffix)
        if src.exists() and lang in languages:
            binaries[lang]=a.scratch/(task+'.'+lang+'.exe')
            if kind=='c': _,compile_ms[lang],_=run(['gcc','-O3','-march=native','-ffp-contract=off','-fno-math-errno',src,'-lm','-o',binaries[lang]])
            else: _,compile_ms[lang],_=run(['rustc','-C','opt-level=3','-C','target-cpu=native','--crate-name',task.replace('-','_')+'_checked',src,'-o',binaries[lang]])
    commands={lang:[binary] for lang,binary in binaries.items()}
    commands['python']=['python3',D/(task+'.py')]
    commands={lang:cmd for lang,cmd in commands.items() if lang in languages}
    times={k:[] for k in commands}
    wanted=None
    for sample in range(a.samples):
        order=list(commands)
        order=order[sample%len(order):]+order[:sample%len(order)]
        for lang in order:
            output,elapsed,_=run(commands[lang],stdin=stdin)
            if wanted is None:wanted=output
            if output != wanted:raise AssertionError((task,lang,wanted,output))
            times[lang].append(elapsed)
    if not a.skip_vm_parity:
        vm,_,_=run([a.binary,'run',D/(task+'.ptl'),'--tier','vm'],timeout=a.vm_timeout,stdin=stdin)
        if vm!=wanted:raise AssertionError((task,'vm',wanted,vm))
    med={k:statistics.median(v) for k,v in times.items()}
    best={k:min(v) for k,v in times.items()}
    if best['c'] < a.min_c_ms:
        raise AssertionError(f'{task}: C minimum {best["c"]:.3f} ms < {a.min_c_ms}; enlarge the workload')
    if 'python' not in med: med['python']=None; best['python']=None
    row={'compiler_sha256':compiler_hash,'native_sha256':hashlib.sha256(binaries['ptl'].read_bytes()).hexdigest(),'sources_sha256':{ext:hashlib.sha256((D/(task+'.'+ext)).read_bytes()).hexdigest() for ext in ('ptl','c','rs','py')},'stdout':wanted.decode(),'samples_ms':times,'median_ms':med,'best_ms':best,'stdin':stdin.decode() if stdin else None,'compile_ms':compile_ms,'ptl_over_c':med['ptl']/med['c'],'ptl_over_rust':med['ptl']/med['rust'],'target_met':med['ptl']<=med['c'] and med['ptl']<=med['rust'],'vm_parity':not a.skip_vm_parity,'coverage':coverage}
    report['tasks'][task]=row
    a.output.write_text(json.dumps(report,indent=2)+'\n')
    py=f"{med['python']:11.3f}" if med['python'] is not None else '      --   '
    print(f"{task:16} {med['ptl']:10.3f} {med['c']:10.3f} {med['rust']:10.3f} {py} {row['ptl_over_c']:7.2f}x",flush=True)
report['load_after']=os.getloadavg()
a.output.write_text(json.dumps(report,indent=2)+'\n')

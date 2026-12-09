import os,sys,subprocess,re
S='/root/.cache/ptl-targets/p6c-scratch'; N='/root/PotatoLang/bench/native'
bins=sys.argv[1].split(','); runs=int(sys.argv[2]); xs=(sys.argv[3] if len(sys.argv)>3 else '').split(';')
tasks='fib,loop3m,nbody,spectral-norm,mandelbrot,points'.split(',')
def ms(s):
    m=re.match(r'([\d.]+)(ms|µs|ns|s)',s); v=float(m.group(1)); return v*{'ms':1,'µs':1e-3,'ns':1e-6,'s':1e3}[m.group(2)]
print(f"{'task':14}"+''.join(f"{os.path.basename(b)[7:]+':'+x:>22}" for b in bins for x in xs)+"   (cold ms + speed ms, min of runs)")
for k in tasks:
    row=f"{k:14}"
    for b in bins:
        for x in xs:
            best=None
            for _ in range(runs):
                env=dict(os.environ,TMPDIR=S,PTL_THREADS='1',PTL_JIT_THREADS='0',PTL_JIT_CACHE='0',PTL_JIT_CACHE_TRACE='1',PTL_X=x)
                r=subprocess.run([b,'run',f'{N}/{k}.ptl'],env=env,capture_output=True,text=True)
                t=[ms(l.split(': ')[1]) for l in r.stderr.splitlines() if 'codegen/finalize' in l]
                if best is None or sum(t)<sum(best): best=t
            row+=f"{' + '.join(f'{v:.1f}' for v in best):>22}"
    print(row,flush=True)

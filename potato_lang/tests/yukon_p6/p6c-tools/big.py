#!/usr/bin/env python3
import os,sys
sys.path.insert(0,'/root/.cache/ptl-targets/p6c-scratch')
import pc
S='/root/.cache/ptl-targets/p6c-scratch'
mode=os.environ.get('MODE','big')   # big: scaled; small: official bench/native
N=S+'/big' if mode=='big' else '/root/PotatoLang/bench/native'
env=dict(os.environ,TMPDIR=S,PTL_THREADS='1',PTL_CODE_CACHE_DIR=S+'/code-cache')
if os.environ.get('NOCACHE'): env['PTL_JIT_CACHE']='0'
bins=sys.argv[1].split(','); runs=int(sys.argv[2]); tasks=(sys.argv[3] if len(sys.argv)>3 and sys.argv[3] else 'fib,loop3m,nbody,spectral-norm,mandelbrot,points').split(',')
xs=(sys.argv[4] if len(sys.argv)>4 else '').split(';')
cfgs=[(b,x) for b in bins for x in xs]
def name(b,x): return (os.path.basename(b)[7:]+(':'+x if x else ''))[:14]
print(f"{'task':13}{'C Mcyc':>8}"+''.join(f"{name(b,x):>17}" for b,x in cfgs)+"   (cycles M / ratio vs C cycles)")
for k in tasks:
    c=f'{N}/c-{k}' if mode=='big' else f'{S}/c-{k}'
    if not os.path.exists(c):
        import subprocess; subprocess.check_call(['gcc','-O2','-ffp-contract=off','-fno-math-errno',f'{N}/{k}.c','-lm','-o',c])
    best={}; cb=1e18; ib=0
    for b,x in cfgs:
        pc.run([b,'run',f'{N}/{k}.ptl'],dict(env,PTL_X=x))
    for _ in range(runs):
        i,cy,w=pc.run([c],env); cb=min(cb,cy)
        for b,x in cfgs:
            i,cy,w=pc.run([b,'run',f'{N}/{k}.ptl'],dict(env,PTL_X=x))
            o=best.get((b,x),(1e18,1e18,1e18)); best[(b,x)]=(min(o[0],i),min(o[1],cy),min(o[2],w))
    print(f"{k:13}{cb/1e6:8.1f}"+''.join(f"{best[c][1]/1e6:9.1f}{best[c][1]/cb:6.2f}x" for c in cfgs),flush=True)
    if os.environ.get('INSTR'): print(' '*21+''.join(f"{best[c][0]/1e6:9.1f}M instr  " for c in cfgs))

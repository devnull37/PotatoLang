#!/usr/bin/env python3
import os,sys,subprocess,time,resource
S='/root/.cache/ptl-targets/p6c-scratch'; N='/root/PotatoLang/bench/native'
env=dict(os.environ,TMPDIR=S,PTL_THREADS='1',PTL_CODE_CACHE_DIR=S+'/code-cache')
bins=sys.argv[1].split(','); runs=int(sys.argv[2]); tasks=(sys.argv[3] if len(sys.argv)>3 else 'fib,loop3m,nbody,spectral-norm,mandelbrot,points').split(',')
nocache=os.environ.get('NOCACHE')
def t(cmd,e=env):
    best=(1e9,1e9)
    for _ in range(runs):
        s=time.perf_counter(); p=subprocess.Popen(cmd,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,env=e)
        _,_,ru=os.wait4(p.pid,0); w=time.perf_counter()-s
        best=(min(best[0],w*1000),min(best[1],(ru.ru_utime+ru.ru_stime)*1000))
    return best
print(f"{'task':14}{'C wall/cpu':>16}"+''.join(f"{os.path.basename(os.path.dirname(b)) or b:>22}" for b in bins))
for k in tasks:
    c=f'{S}/c-{k}'
    if not os.path.exists(c): subprocess.check_call(['gcc','-O2','-ffp-contract=off','-fno-math-errno',f'{N}/{k}.c','-lm','-o',c])
    cw,cc=t([c]); row=f"{k:14}{cw:8.1f}/{cc:6.1f}"
    for b in bins:
        e=dict(env)
        if nocache: e['PTL_JIT_CACHE']='0'
        # warm
        subprocess.run([b,'run',f'{N}/{k}.ptl'],env=e,stdout=subprocess.DEVNULL)
        w,cpu=t([b,'run',f'{N}/{k}.ptl'],e)
        row+=f"{w:9.1f}/{cpu:6.1f} {w/cw:5.2f}x"
    print(row,flush=True)

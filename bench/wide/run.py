#!/usr/bin/env python3
"""Reproducible BENCH-W build, calibration, correctness, timing and evidence driver."""
import argparse, datetime as dt, hashlib, json, math, os, platform, shutil, statistics, subprocess, sys, time
from pathlib import Path
from generate import MAX_N
D=Path(__file__).resolve().parent
ROOT=D.parents[1]
TARGET=Path('/root/.cache/ptl-targets/wide')
SCRATCH=Path('/root/.cache/ptl-targets/wide-scratch')
SLOT='/root/.cache/ptl-targets/bin/ptl-slot'
TASKS=['fannkuch-redux','fasta','k-nucleotide','reverse-complement','json-roundtrip','word-frequency','record-sort','matrix-multiply','grid-dp','csv-aggregation','string-building','hash-map']
SMALL=dict(zip(TASKS,[7,2000,300,1000,300,300,1000,24,100,300,1000,10000]))
START=dict(zip(TASKS,[10,500000,100000,100000,100000,100000,200000,400,1500,100000,200000,10000000]))
FLAGS={'c':['-O3','-march=native','-ffp-contract=off'], 'rust':['-C','opt-level=3','-C','target-cpu=native'], 'ptl':'gcc -std=gnu11 -O3 -march=native -ffp-contract=off -fno-fast-math -fno-math-errno -ffunction-sections -fdata-sections -no-pie -static-libgcc; private libpotatolang.a + libptl_rt.a; -Wl,--gc-sections -lm -ldl -lpthread'}
def utc():return dt.datetime.now(dt.timezone.utc).isoformat()
def sha(p):return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def save(p,obj):p.write_text(json.dumps(obj,indent=2)+'\n')
def execute(cmd,env,timeout=120):
    t=time.perf_counter_ns()
    try:
        r=subprocess.run(list(map(str,cmd)),env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=timeout)
        return {'status':'ok' if r.returncode==0 else 'error','exit':r.returncode,'ms':(time.perf_counter_ns()-t)/1e6,'stdout':r.stdout.decode(errors='replace'),'stderr':r.stderr.decode(errors='replace')}
    except subprocess.TimeoutExpired as e:
        return {'status':'timeout','limit_s':timeout,'ms':(time.perf_counter_ns()-t)/1e6,'stdout':(e.stdout or b'').decode(errors='replace'),'stderr':(e.stderr or b'').decode(errors='replace')}
    except OSError as e:
        return {'status':'error','exit':None,'ms':(time.perf_counter_ns()-t)/1e6,'stdout':'','stderr':str(e)}
def checked(cmd,env,timeout=120):
    r=execute(cmd,env,timeout)
    if r['status']!='ok':raise RuntimeError(f'{cmd}: {r}')
    return r
def env_base():
    # The shared compiler sources can change while Cargo builds. Audit the flags
    # the frozen baker actually passes to GCC, rather than infer them afterward.
    shim_dir=SCRATCH/'toolchain';shim_dir.mkdir(parents=True,exist_ok=True)
    shim=shim_dir/'gcc'
    if not shim.exists():
        real=shutil.which('gcc')
        shim.write_text('#!/usr/bin/env python3\nimport json, os, sys, time\nwith open('+repr(str(D/'gcc-invocations.jsonl'))+', "a") as f: f.write(json.dumps({"time_ns":time.time_ns(),"argv":sys.argv[1:]})+"\\n")\nos.execv('+repr(real)+', ["gcc", *sys.argv[1:]])\n')
        shim.chmod(0o755)
    return dict(os.environ,PATH=str(shim_dir)+':/root/.cargo/bin:'+os.environ['PATH'],TMPDIR=str(SCRATCH),PTL_THREADS='1',PTL_JIT_CACHE='1',PTL_CODE_CACHE_DIR=str(SCRATCH/'code-cache'/'aux'),PYTHONDONTWRITEBYTECODE='1',PYTHONHASHSEED='0',PTL_AOT_RUNTIME=str(SCRATCH/'libpotatolang.a'))
def binary(lang,task):return SCRATCH/(task+'.'+lang+'.exe')
def commands(task,n,seed):
    args=[str(n),str(seed)];src=D/(task+'.ptl')
    return {'cold':[SCRATCH/'potato','run',src,'--',*args], 'warm':[SCRATCH/'potato','run',src,'--',*args], 'native':[binary('ptl',task),*args], 'c':[binary('c',task),*args], 'rust':[binary('rust',task),*args], 'python':['python3','-B',D/(task+'.py'),*args]}
def lane_env(base,task,lang):
    return dict(base,PTL_CODE_CACHE_DIR=str(SCRATCH/'code-cache'/task/lang))
def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('action',choices=['build','compile','smoke','calibrate','measure','profile','idiomatic','cleanup'])
    p.add_argument('--tasks',default=','.join(TASKS));p.add_argument('--cpu',type=int,default=7)
    p.add_argument('--samples',type=int,default=7);p.add_argument('--seed',type=int,default=42)
    p.add_argument('--small',action='store_true');p.add_argument('--timeout',type=float,default=60)
    p.add_argument('--output',type=Path);a=p.parse_args()
    tasks=a.tasks.split(',')
    if any(t not in TASKS for t in tasks):p.error('unknown task')
    if a.samples<7:p.error('at least seven samples required')
    if a.action!='cleanup' and os.environ.get('PTL_WIDE_IN_SLOT')!='1':
        os.execvpe(SLOT,[SLOT,sys.executable,'-B',str(Path(__file__).resolve()),*sys.argv[1:]],dict(os.environ,PTL_AGENT='wide',PTL_WIDE_IN_SLOT='1'))
    if a.action=='cleanup':
        for directory in [TARGET,SCRATCH]:
            if directory.exists():shutil.rmtree(directory)
        return
    SCRATCH.mkdir(parents=True,exist_ok=True)
    env=env_base()
    if a.cpu not in os.sched_getaffinity(0):p.error('CPU not allowed')
    allowed=os.sched_getaffinity(0)
    os.sched_setaffinity(0,((set(range(6)) & allowed) or {a.cpu}) if a.action=='build' else {a.cpu})
    if a.action=='build':
        if (SCRATCH/'potato').exists():p.error('private snapshot already built; use compile to reuse')
        env.update(PTL_GIT_COMMIT=subprocess.check_output(['git','rev-parse','HEAD'],cwd=ROOT,text=True).strip()+'-uncommitted',PTL_BUILD_DATE=utc())
        started=utc();print('BUILD started '+started,flush=True);r=execute(['/root/.cargo/bin/cargo','build','--release','--manifest-path',ROOT/'potato_lang/Cargo.toml','--bin','potato','-j','1'],dict(env,CARGO_TARGET_DIR=str(TARGET)),3600)
        (D/'build.log').write_text(r['stdout']+r['stderr'])
        if r['status']!='ok':raise RuntimeError(r)
        shutil.copy2(TARGET/'release/potato',SCRATCH/'potato')
        archives=list((TARGET/'release/deps').glob('libpotatolang-*.a'))
        archive=max(archives,key=lambda p:p.stat().st_mtime_ns)
        shutil.copy2(archive,SCRATCH/'libpotatolang.a')
        for file in (TARGET/'release/deps').glob('libptl_rt-*.a'):shutil.copy2(file,SCRATCH/'libptl_rt.a')
        meta={'start_utc':started,'finish_utc':utc(),'duration_ms':r['ms'],'affinity':sorted(os.sched_getaffinity(0)),'build_command':'cargo build --release --manifest-path potato_lang/Cargo.toml --bin potato -j 1','target_dir':str(TARGET),'build_env':{k:env.get(k) for k in ['RUSTFLAGS','CARGO_PROFILE_RELEASE_CODEGEN_UNITS','CARGO_PROFILE_RELEASE_LTO','CARGO_PROFILE_RELEASE_STRIP','PTL_GIT_COMMIT','PTL_BUILD_DATE']},'compiler_sha256':sha(SCRATCH/'potato'),'archives':{p.name:sha(p) for p in SCRATCH.glob('*.a')},'source_note':'Shared uncommitted tree; source files may change during this single build. Executable and archives are privately frozen afterward.'}
        save(D/'build.json',meta);print(meta,flush=True);return
    if not (SCRATCH/'potato').exists():p.error('run build first')
    if a.action=='compile':
        report=json.loads((D/'compile.json').read_text()) if (D/'compile.json').exists() else {}
        for task in tasks:
            report[task]={}
            check=execute([SCRATCH/'potato','check',D/(task+'.ptl'),'--json'],env)
            test=execute([SCRATCH/'potato','test',D/(task+'.ptl'),'--json'],env)
            report[task]['check']=check;report[task]['test']=test
            for lang,cmd in [('c',['gcc',*FLAGS['c'],D/(task+'.c'),'-o',binary('c',task)]),('rust',['rustc',*FLAGS['rust'],D/(task+'.rs'),'-o',binary('rust',task)]),('ptl',[SCRATCH/'potato','bake',D/(task+'.ptl'),'--to','exe','-o',binary('ptl',task)])]:
                report[task][lang]=execute(cmd,dict(env,PTL_AOT_STATS='1'))
                if report[task][lang]['status']=='ok':report[task][lang]['sha256']=sha(binary(lang,task))
            generated=execute([SCRATCH/'potato','bake',D/(task+'.ptl'),'--to','c','--stdout'],dict(env,PTL_AOT_STATS='1'))
            if generated['status']=='ok':
                (D/'generated').mkdir(exist_ok=True);(D/'generated'/(task+'.c')).write_text(generated.pop('stdout'))
            report[task]['generated_c']=generated
            report[task]['sources_sha256']={ext:sha(D/(task+'.'+ext)) for ext in ['ptl','c','rs','py']}
            report[task]['common_sha256']={p.name:sha(p) for p in [D/'common.h',D/'common.rs']}
            save(D/'compile.json',report)
            print(task,{k:v['status'] for k,v in report[task].items() if isinstance(v,dict) and 'status'in v},flush=True)
        return
    if a.action in ['calibrate','smoke','measure','profile']:
        compiled=json.loads((D/'compile.json').read_text())
        for task in tasks:
            for ext,expected in compiled[task]['sources_sha256'].items():
                if sha(D/(task+'.'+ext))!=expected:p.error(task+': source changed; re-run compile')
            for name,expected in compiled[task]['common_sha256'].items():
                if sha(D/name)!=expected:p.error(name+': common kernel changed; re-run compile')
            for lang in ['c','rust','ptl']:
                expected=compiled[task][lang].get('sha256')
                if expected and sha(binary(lang,task))!=expected:p.error(task+': executable changed; re-run compile')
    if a.action=='calibrate':
        data=json.loads((D/'sizes.json').read_text()) if (D/'sizes.json').exists() else {}
        for task in tasks:
            n=START[task];tries=[]
            for _ in range(14):
                r=checked([binary('c',task),n,a.seed],env,a.timeout);tries.append({'n':n,**r})
                print(task,n,round(r['ms'],2),flush=True)
                if 350<=r['ms']<=900:break
                if task=='fannkuch-redux':
                    n=n+1 if r['ms']<350 else n-1
                    if len(tries)>=2 and n==tries[-2]['n']:break
                else:
                    exponent=3 if task=='matrix-multiply' else 2 if task=='grid-dp' else 1.15 if task=='record-sort' else 1
                    scale=(550/max(r['ms'],1))**(1/exponent)
                    candidate=min(MAX_N.get(task,10000000),max(1,int(n*min(3,max(.4,scale)))))
                    if candidate==n:break
                    n=candidate
            # Keep an actually measured size, including factorial-width and memory-cap misses.
            n=tries[-1]['n']
            data[task]={'n':n,'seed':a.seed,'trials':tries,'target_met':350<=r['ms']<=900}
            save(D/'sizes.json',data)
        return
    if a.action=='idiomatic':
        report={}
        for task in tasks:
            src=D/'idiomatic'/(task+'.ptl')
            if not src.exists():continue
            n=SMALL[task];entry={'n':n,'seed':a.seed,'runs':{}}
            report[task]=entry
            for name in ['check','test']:
                entry[name]=execute([SCRATCH/'potato',name,src,'--json'],env,a.timeout)
            exe=SCRATCH/(task+'.idiomatic.exe')
            entry['bake']=execute([SCRATCH/'potato','bake',src,'--to','exe','-o',exe],dict(env,PTL_AOT_STATS='1'),120)
            gen=execute([SCRATCH/'potato','bake',src,'--to','c','--stdout'],env)
            if gen['status']=='ok':(D/'generated'/('idiomatic-'+task+'.c')).write_text(gen['stdout'])
            args=[str(n),str(a.seed)]
            cmds={'cold':[SCRATCH/'potato','run',src,'--',*args],'warm':[SCRATCH/'potato','run',src,'--',*args],'native':[exe,*args],'python':['python3','-B',src.with_suffix('.py'),*args]}
            ref=checked(cmds['python'],env)['stdout'];entry['stdout']=ref
            entry['warmup']=execute(cmds['warm'],lane_env(env,'idiomatic-'+task,'warm'),a.timeout)
            entry['warmup']['parity']=entry['warmup']['status']=='ok' and entry['warmup']['stdout']==ref
            if entry['warmup']['status']=='ok' and not entry['warmup']['parity']:raise AssertionError((task,'warmup',ref,entry['warmup']))
            bad=set()
            if entry['bake']['status']!='ok':bad.add('native')
            for sample in range(a.samples):
                lanes=list(cmds);lanes=lanes[sample%4:]+lanes[:sample%4]
                for lane in lanes:
                    if lane in bad:continue
                    if lane=='cold':shutil.rmtree(SCRATCH/'code-cache'/('idiomatic-'+task)/lane,ignore_errors=True)
                    r=execute(cmds[lane],lane_env(env,'idiomatic-'+task,lane),a.timeout)
                    r['parity']=r['status']=='ok' and r['stdout']==ref
                    entry['runs'].setdefault(lane,[]).append(r)
                    if r['status']=='ok' and not r['parity']:raise AssertionError((task,lane,ref,r))
                    if r['status']!='ok':bad.add(lane)
            entry['median_ms']={l:statistics.median(r['ms'] for r in runs) for l,runs in entry['runs'].items() if len(runs)==a.samples and all(r['parity'] for r in runs)}
            entry['min_ms']={l:min(r['ms'] for r in runs) for l,runs in entry['runs'].items() if len(runs)==a.samples and all(r['parity'] for r in runs)}
            save(D/'idiomatic.json',report)
            print(task,entry['median_ms'],entry['bake']['stderr'].strip(),flush=True)
        return
    if a.action=='profile':
        for task in tasks:
            # profile currently has no program argv support: use a scratch copy changing only the driver.
            src=(D/(task+'.ptl')).read_text().replace('int(sys.argv[1])',str(SMALL[task])).replace('int(sys.argv[2])',str(a.seed))
            fixture=SCRATCH/(task+'.profile.ptl');fixture.write_text(src)
            r=execute([SCRATCH/'potato','profile',fixture,'--json'],env,a.timeout)
            (D/'profiles').mkdir(exist_ok=True);save(D/'profiles'/(task+'.json'),r)
            print(task,r['status'],flush=True)
        return
    sizes={t:{'n':SMALL[t],'seed':a.seed} for t in tasks} if a.small or a.action=='smoke' else json.loads((D/'sizes.json').read_text())
    output=a.output or D/('smoke.json' if a.action=='smoke' else 'small.json' if a.small else 'long.json')
    report={'schema':'ptl.wide/1','started_utc':utc(),'build':json.loads((D/'build.json').read_text()),'versions':{name:checked(cmd,env)['stdout'].strip().splitlines()[0] for name,cmd in [('gcc',['gcc','--version']),('rust',['rustc','--version']),('python',['python3','--version']),('ptl',[SCRATCH/'potato','version'])]},'flags':FLAGS,'settings':{k:env.get(k) for k in ['PTL_JIT_CACHE','PTL_P6D_DISABLE','PTL_AOT_EAGER','PTL_THREADS','PYTHONHASHSEED']},'platform':platform.platform(),'cpu':a.cpu,'affinity':sorted(os.sched_getaffinity(0)),'nice':os.getpriority(os.PRIO_PROCESS,0),'load_before':os.getloadavg(),'samples':a.samples,'tasks':{}}
    for task in tasks:
        n=sizes[task]['n'];seed=sizes[task]['seed'];cmds=commands(task,n,seed)
        row={'n':n,'seed':seed,'runs':{},'warmup':None,'order':[]};report['tasks'][task]=row
        reference=checked(cmds['c'],env,a.timeout)['stdout'];row['stdout']=reference
        if a.action=='smoke':
            from oracles import expected
            oracle=str(expected(task,n,seed))+'\n'
            if reference!=oracle:raise AssertionError((task,'independent oracle',oracle,reference))
            row['oracle_parity']=True
        warm_env=lane_env(env,task,'warm');warmup=execute(cmds['warm'],warm_env,a.timeout);row['warmup']=warmup
        if warmup['status']=='ok' and warmup['stdout']!=reference:raise AssertionError((task,'warmup',reference,warmup))
        row['cache_files_after_warmup']=sum(p.is_file() for p in (SCRATCH/'code-cache'/task/'warm').glob('**/*'))
        row['warm_trace_probe']=execute(cmds['warm'],dict(warm_env,PTL_JIT_CACHE_TRACE='1'),a.timeout) if warmup['status']=='ok' else {'status':'not attempted: warmup failed'}
        if row['warm_trace_probe']['status']=='ok':
            row['warm_trace_probe']['parity']=row['warm_trace_probe']['stdout']==reference
            if not row['warm_trace_probe']['parity']:raise AssertionError((task,'warm trace',reference,row['warm_trace_probe']))
        rounds=1 if a.action=='smoke' else a.samples
        langs=list(cmds)
        unavailable=set()
        for i in range(rounds):
            order=langs[i%len(langs):]+langs[:i%len(langs)];row['order'].append(order)
            for lang in order:
                if lang in unavailable:continue
                if lang=='cold':shutil.rmtree(SCRATCH/'code-cache'/task/'cold',ignore_errors=True)
                r=execute(cmds[lang],lane_env(env,task,lang),a.timeout)
                r['parity']=r['status']=='ok' and r['stdout']==reference
                row['runs'].setdefault(lang,[]).append(r)
                if r['status']=='ok' and not r['parity']:raise AssertionError((task,lang,reference,r))
                if r['status']!='ok':
                    # A timeout/error cannot yield seven valid samples; retain evidence and omit ratios.
                    unavailable.add(lang)
                print(task,n,i,lang,r['status'],round(r['ms'],3),flush=True)
                save(output,report)
        row['median_ms']={k:statistics.median([r['ms'] for r in v]) for k,v in row['runs'].items() if len(v)==rounds and all(r['parity'] for r in v)}
        row['min_ms']={k:min(r['ms'] for r in v) for k,v in row['runs'].items() if len(v)==rounds and all(r['parity'] for r in v)}
        row['c_target_met']=rounds>=7 and 300<=row['min_ms'].get('c',0) and row['median_ms'].get('c',1e99)<=1000
        row['cache_files_after_measurement']=sum(p.is_file() for p in (SCRATCH/'code-cache'/task/'warm').glob('**/*'))
        med=row['median_ms'];row['ratios']={lane:{'ptl_over_c':med[lane]/med['c'],'ptl_over_rust':med[lane]/med['rust'],'python_over_ptl':med['python']/med[lane]} for lane in ['cold','warm','native'] if all(k in med for k in [lane,'c','rust','python'])}
        save(output,report)
    report['finished_utc']=utc();report['load_after']=os.getloadavg();save(output,report)
if __name__=='__main__':main()

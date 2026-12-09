#!/usr/bin/env python3
"""Top-note/fix acceptance. Invoked with nice -n 10; no scratch outside this folder.
Apply the actual emitted edit (never a separately hand-optimized reference), check
stdout parity, warm each uninstrumented program once, alternate seven trials.
"""
import argparse, json, os, platform, re, statistics, subprocess, time
from pathlib import Path
root = Path(__file__).resolve().parent
parser = argparse.ArgumentParser()
parser.add_argument('--bin', default='/root/.cache/ptl-targets/p10/release/potato')
parser.add_argument('--trials', type=int, default=7)
args = parser.parse_args()
env = dict(os.environ, PTL_THREADS='2', PTL_JIT_THREADS='0', PTL_JIT_CACHE='1', PTL_CODE_CACHE_DIR='/root/.cache/ptl-targets/p10/code-cache', TMPDIR=str(root/'scratch'))
(root/'scratch').mkdir(exist_ok=True)

def call(argv):
    p = subprocess.run([args.bin, *map(str, argv)], env=env, capture_output=True, text=True, timeout=120)
    if p.returncode:
        raise RuntimeError(f'{argv}: exit {p.returncode}\n{p.stdout}\n{p.stderr}')
    return p

def apply(source, fix):
    offsets = [0]
    offsets.extend(n+1 for n,c in enumerate(source) if c=='\n')
    edits = []
    for edit in fix['edits']:
        m = re.match(r'^(.*):(\d+):(\d+)-(\d+)(?::(\d+))?$', edit['at'])
        assert m, edit
        _,line,col,end,ec = m.groups()
        line,col,end = map(int,(line,col,end))
        end_line,end_col = (end,int(ec)) if ec else (line,end)
        # Source spans count Unicode scalars; fixture source is ASCII.
        edits.append((offsets[line-1]+col-1, offsets[end_line-1]+end_col-1, edit['new']))
    for a,b,new in sorted(edits,reverse=True):
        source = source[:a]+new+source[b:]
    return source

def timed(path,tier):
    start = time.perf_counter_ns()
    p = call(['run',path,'--tier',tier,'--seed','17','--json'])
    elapsed = (time.perf_counter_ns()-start)/1e6
    doc = json.loads(p.stdout)
    assert doc['exit']==0, doc
    return elapsed,doc['stdout'],doc['ms']

rows=[]
for case in json.loads((root/'seeds.json').read_text()):
    name,tier = case['name'],case['tier']
    path = root/(name+'.ptl')
    prof = json.loads(call(['profile',path,'--tier',tier,'--seed','17','--json','--speedscope',root/(name+'.speedscope.json')]).stdout)
    (root/(name+'.profile.json')).write_text(json.dumps(prof,indent=2)+'\n')
    top = prof['notes'][0]
    assert top['code']==case['code'], (name,case,prof['notes'])
    assert case['cause'] in top['msg'], (name,top)
    assert top['fixes'][0]['edits'], (name,top)
    fixed = root/(name+'.fixed.ptl')
    fixed.write_text(apply(path.read_text(),top['fixes'][0]))
    call(['check',fixed,'--json'])
    before_warm = timed(path,tier)
    after_warm = timed(fixed,tier)
    assert before_warm[1]==after_warm[1], (name,before_warm,after_warm)
    before,after=[],[]
    for i in range(args.trials):
        order = [(path,before),(fixed,after)] if i%2==0 else [(fixed,after),(path,before)]
        for file,samples in order:
            wall,out,runtime = timed(file,tier)
            assert out==before_warm[1],name
            samples.append(dict(wall_ms=wall,runtime_ms=runtime))
    b=statistics.median(x['wall_ms'] for x in before)
    a=statistics.median(x['wall_ms'] for x in after)
    row=dict(**case, before_ms=b, after_ms=a, reduction_pct=(1-a/b)*100, before=before,after=after,top_note=top['msg'],fix=top['fixes'][0]['title'],stdout=before_warm[1])
    rows.append(row)
    (root/'results.json').write_text(json.dumps(dict(platform=platform.platform(),trials=args.trials,rows=rows),indent=2)+'\n')
    print(f'{name}: {top["code"]} {b:.3f} -> {a:.3f} ms, {row["reduction_pct"]:.2f}% reduction',flush=True)
header = f'''P10 profiler acceptance — {time.strftime('%Y-%m-%d %H:%M:%S %Z')}
{platform.platform()}
Resource limits: nice -n 10; cargo -j 2; --test-threads=2;
CARGO_TARGET_DIR=/root/.cache/ptl-targets/p10 (removed after validation).
PTL_THREADS=2; PTL_JIT_THREADS=0; seed=17.
Scratch: potato_lang/tests/yukon_p10/scratch; JIT cache: dedicated P10 target dir
(both removed after validation).
Command: nice -n 10 python3 potato_lang/tests/yukon_p10/measure.py --trials {args.trials}
Metric: uninstrumented process wall time, median of {args.trials} alternating trials,
after one warm-up per variant. Includes startup, parse/check/VM compilation and
JIT cache loading. Profiling time is never used to claim a fix speedup.
Every fixed.ptl is generated from the top note's emitted edits; stdout must match.
Detailed raw samples: results.json. Profiles and speedscope files are retained.

'''
body='\n'.join(f'{r["name"]:22} {r["code"]} {r["tier"]:3} {r["before_ms"]:10.3f} -> {r["after_ms"]:10.3f} ms  {r["reduction_pct"]:7.2f}%\n  cause: {r["top_note"]}\n  fix: {r["fix"]}' for r in rows)
passed=sum(r['reduction_pct']>=50 for r in rows)
(root/'measurements.txt').write_text(header+body+f'\n\nAcceptance: {passed}/10 top causes match and fixes remove >= 50% of runtime.\n')
assert passed==10, f'Only {passed}/10 met the runtime gate'

#!/usr/bin/env python3
"""E5 deterministic trap/mutation, corpus, spec and machine-fix audits.

Read-only with respect to compiler/corpus sources; every applied fix uses a copy.
Run separately from phase_b.py so total active evaluation jobs never exceeds two.
"""
from collections import Counter
import json
import os
import re
from pathlib import Path
import shutil
import tempfile
import time

from harness import HERE, load_tasks
from phase_b import SCRATCH, apply_edits, call, evaluate, potato, sha

PROBES = {
    'trap01_islands': 'fn mark(xs: list[int])\n    xs.append(1)\nend\nvar xs = []\nmark(xs)\nprint(xs)\n',
    'trap02_group_log': 'var groups: dict[str, list[str]] = {}\nlet empty: list[str] = []\ngroups.setdefault("u", empty).append("a")\nprint(groups)\n',
    'trap03_inventory_events': 'var items = [["a", 3]]\nfor item in items\n    item[1] -= 1\nend\nprint(items)\n',
    'trap04_mean_median': 'print(7 / 2, -7 / 2, (1 + 2) / 2)\n',
    'trap05_clock': 'print(-7 // 3, -7 % 3, 7 // -3, 7 % -3)\n',
    'trap06_round_half': 'print(round(2.5), round(3.5), round(-2.5), round(1.25, 1))\n',
    'trap07_normalize_names': 'var names = ["b", "a"]\nsorted(names)\nprint(names)\n',
    'trap08_outline_sums': 'print(repr(input()))\nprint(int(" 42 "))\n',
    'trap09_undo_editor': 'let undo = [1]\nif undo\n    print("yes")\nend\n',
    'trap10_index_queries': 'let xs = [1]\ntry:\n    print(xs[2])\nexcept IndexError:\n    print("bad")\nend\n',
    'trap11_string_edits': 'var s = "abc"\ns[1] = "x"\nprint(s)\n',
    'trap12_mod_product': 'let a = 1000000000000000000\nprint((a * a) % 1000000007)\n',
    'trap13_manager_chain': 'let boss = {"a": "b"}\nlet m = boss.get("unknown")\nprint(m.upper())\n',
    'trap14_float_print': 'print(1e308 * 1e308)\n',
    'trap15_gray_bits': 'let x = 13\nprint(x ^ (x >> 1), x & -x, x << 2)\n',
}


def audit_probe(binary, task, wd):
    source=PROBES[task.id]; src=wd/'main.ptl';src.write_text(source)
    check=potato(binary,'check',src)
    expected=task.meta['trap']; ds=check.get('diags',[])
    matching=[d for d in ds if d['code'] in expected['codes']]
    runs=[]; outcome='unclassified'
    if matching: outcome='static'
    elif not check.get('ok'): outcome='unrelated-compile-error'
    else:
        js=potato(binary,'run',src,stdin='   heading  \n')
        runs.append(js)
        ds+=js.get('diags',[])
        matching=[d for d in ds if d['code'] in expected['codes']]
        if matching:
            outcome='runtime-with-fix' if any(d.get('fixes') for d in matching) else 'runtime-without-fix'
        elif js.get('ok') and expected['yukon']=='same':
            py='\n'.join(re.sub(r'^([ ]*)(?:let|var) ',r'\1',line)
                         for line in source.splitlines() if line.strip()!='end')+'\n'
            rc,out,err=call(['python3','-I','-c',py],wd,'   heading  \n')
            outcome='same' if rc==0 and out==js.get('stdout') else 'silent'
        elif js.get('ok'): outcome='silent'
        else: outcome='unrelated-runtime-error'
    return {'task':task.id,'expected':expected['yukon'],'outcome':outcome,
            'codes':[d['code'] for d in ds], 'code':source, 'check':check,'runs':runs}


def audit_mutation(binary,task,wd):
    mutation=task.meta['mutation']
    mutant=(task.path/mutation['files']['mutant']).read_text()
    fixed=(task.path/mutation['files']['fixed']).read_text()
    ev=evaluate(binary,'ptl',mutant,task,wd/'mutant','S1')
    good=evaluate(binary,'ptl',fixed,task,wd/'fixed','S1')
    expected=set(mutation['codes'])
    static=[d for d in ev['check'].get('diags',[]) if d['code'] in expected]
    runtime=[d for d in ev['diagnostics'] if d.get('test') and d['code'] in expected]
    if static:
        outcome='static' if any(d.get('sev')=='error' or d.get('fixes') for d in static) else 'warning-without-fix'
    elif not ev['compile_ok']: outcome='unrelated-compile-error'
    elif any(t['exit']==0 and not t['ok'] for t in ev['tests']): outcome='silent'
    elif runtime: outcome='runtime-with-fix' if any(d.get('fixes') for d in runtime) else 'runtime-without-fix'
    else: outcome='not-detected'
    return {'task':task.id,'expected':mutation['yukon'],'outcome':outcome,
            'codes':ev['codes'] if 'codes' in ev else sorted({d['code'] for d in ev['diagnostics']}),
            'fixed_pass':good['pass'],'mutant':ev,'fixed':good}


def audit_fixes(binary,paths,wd):
    checked=0; executable=0; violations=[]; templates=0; incomplete=[]
    for path in paths:
        deadline=time.monotonic()+60
        exhausted=False
        source=path.read_text()
        src=wd/'main.ptl';src.write_text(source)
        # Source imports retain access to their sibling fixture files.
        copied=[]
        for sibling in path.parent.glob('*.ptl'):
            if sibling.name!='main.ptl':
                dest=wd/sibling.name;shutil.copy2(sibling,dest);copied.append(dest)
        before=potato(binary,'check',src,timeout=10)
        if before.get('protocol_error'):
            incomplete.append({'file':str(path),'stage':'initial check','result':before})
        ds=before.get('diags',[])
        roots=Counter((d['code'],d.get('msg')) for d in ds if d.get('sev')=='error')
        originals={p.resolve():p.read_text() for p in [src]+copied}
        for diag in ds:
            for fix in diag.get('fixes',[]):
                if time.monotonic()>=deadline:
                    incomplete.append({'file':str(path),'stage':'60-second fixture audit budget'})
                    exhausted=True;break
                if fix['app']=='placeholder': templates+=1;continue
                try:
                    edits_by_file={}
                    for edit in fix['edits']:
                        match=re.match(r'^(.*):\d+:\d+-(?:\d+:)?\d+$',edit['at'])
                        if not match:raise ValueError('invalid fix span')
                        target=Path(match[1]);target=(wd/target).resolve() if not target.is_absolute() else target.resolve()
                        if target not in originals:raise ValueError('fix targets an unloaded file')
                        edits_by_file.setdefault(target,[]).append(edit)
                    for target,edits in edits_by_file.items():target.write_text(apply_edits(originals[target],edits))
                    parses=True
                    for target in edits_by_file:
                        rc,raw,err=call([str(binary),'outline',str(target),'--json'],wd,timeout=10)
                        parses=parses and rc==0
                        if rc==124:
                            incomplete.append({'file':str(path),'stage':'parse check','stderr':err})
                            exhausted=True;break
                    if exhausted:break
                    after=potato(binary,'check',src,timeout=10)
                    if after.get('protocol_error'):
                        incomplete.append({'file':str(path),'stage':'fixed check','result':after})
                    errors=Counter((d['code'],d.get('msg')) for d in after.get('diags',[]) if d.get('sev')=='error')
                    # The compiler's A1 contract clears its own occurrence, which
                    # reduces the code count when several independent occurrences exist.
                    cleared=sum(d['code']==diag['code'] for d in after.get('diags',[])) < sum(d['code']==diag['code'] for d in ds)
                    ok=parses and (fix['app']!='machine' or (cleared and not errors-roots))
                    executable+=1
                    if not ok:violations.append({'file':str(path.relative_to(HERE.parents[1])),'code':diag['code'],
                                               'fix':fix,'after':after})
                except (ValueError,IndexError,KeyError) as e:
                    violations.append({'file':str(path),'fix':fix,'error':str(e)})
                finally:
                    for target,original in originals.items():target.write_text(original)
            if exhausted:break
        for dest in copied:dest.unlink()
        checked+=1
        if checked%100==0:print(f'fix audit {checked}/{len(paths)}, {len(violations)} violations',flush=True)
    return {'files':checked,'executable_fixes':executable,'templates':templates,
            'violations':violations,'incomplete':incomplete,
            'ok':not violations and not incomplete and executable>0}


def main():
    if os.getpriority(os.PRIO_PROCESS,0)<10:raise SystemExit('run under nice -n 10')
    os.environ.update(TMPDIR=str(SCRATCH),POTATO_NO_SLEEP='1',NO_COLOR='1',PTL_THREADS='1')
    tempfile.tempdir=str(SCRATCH)
    binary=SCRATCH/'potato'; root=HERE.parents[1];out=HERE/'results/phaseB'
    with tempfile.TemporaryDirectory(prefix='verify-',dir=SCRATCH) as temp:
        wd=Path(temp)
        traps=[audit_probe(binary,t,wd) for t in load_tasks('cat:trap')]
        muts=[audit_mutation(binary,t,wd) for t in load_tasks('cat:ml') if t.meta.get('mutation')]
        _,text,_=call([str(binary),'spec','--check','--json'],wd)
        spec=json.loads(text)
        paths=sorted((root/'tests/yukon').rglob('*.ptl'))+sorted((HERE/'results/phaseA/drafts').rglob('*.ptl'))
        fixes=audit_fixes(binary,paths,wd)
        (out/'audit-checkpoint.json').write_text(json.dumps({'traps':traps,'mutations':muts,
            'spec_blocks':spec,'fix_audit':fixes},indent=2)+'\n')
        rc,raw,err=call(['python3',str(root/'tests/yukon/run.py'),'--potato',str(binary),
                         '--tiers','interp,vm','--jobs','2','--json'],wd,timeout=1800)
        (out/'corpus-frozen.json').write_text(raw)
        try:corpus=json.loads(raw)
        except ValueError:corpus={'exit':rc,'stderr':err}
        result={'schema':'ptl.e5-verification/1','binary_sha256':sha(binary.read_bytes()),
                'traps':traps,'mutations':muts,'spec_blocks':spec,'fix_audit':fixes,
                'correctness':{'corpus':corpus,'fix_invariant_100':fixes['ok'],
                               'all_tiers_100':False,'million_fuzz_no_divergence':False},
                'model_coverage_complete':False}
        (out/'verification.json').write_text(json.dumps(result,indent=2)+'\n')
        print(json.dumps({'traps':Counter(t['outcome'] for t in traps),
                          'mutations':Counter(t['outcome'] for t in muts),
                          'fixed_mutations_passed':sum(t['fixed_pass'] for t in muts),
                          'spec_ok':spec['ok'],'fix_invariant_ok':fixes['ok'],'corpus_exit':rc}),flush=True)
    return 0


if __name__=='__main__':
    raise SystemExit(main())

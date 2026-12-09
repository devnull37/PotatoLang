#!/usr/bin/env python3
"""E5 task-paired bootstrap report. Excludes infrastructure failures; fails closed.

The unit resampled is a task, with repeated samples averaged within the task.
No missing/model-error episode is treated as an incorrect model program.
"""
from __future__ import annotations
import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path
import random
import statistics as st

from phase_b import ARMS, HERE, apply_edits


def episodes(rows):
    groups = defaultdict(list)
    for row in rows: groups[row['episode_key']].append(row)
    result = []
    for key, rs in groups.items():
        rs.sort(key=lambda r: r['attempt'])
        if not rs[-1].get('episode_complete'): continue
        if len({r['attempt'] for r in rs}) != len(rs): raise ValueError('duplicate attempts: ' + key)
        if any(r['failure'] == 'model_error' for r in rs): continue
        first, last = rs[0], rs[-1]
        outcomes=[(r.get('round',r['attempt']),r['pass']) for r in rs]
        outcomes += [(r['fix_round'],r['fix_evaluation']['pass']) for r in rs if 'fix_round' in r]
        outcomes.sort()
        result.append({**first, 'first': first['pass'],
                       'final': last['pass'] or last.get('pass_after_fix', False),
                       'within2': any(ok for round,ok in outcomes if round<=2),
                       'within3': any(ok for round,ok in outcomes if round<=3),
                       'rounds':max(round for round,ok in outcomes),'model_calls':len(rs), 'rows': rs,
                       'rounds_to_pass':next((round for round,ok in outcomes if ok),None),
                       'tokens': sum(r['tokens_in'] + r['tokens_out'] for r in rs),
                       'first_out': first['tokens_out'] if first.get('mode')!='full-agent' else None,
                       'estimated': any(r['tokens_estimated'] for r in rs)})
    return result


def known_firsts(rows):
    """A failed draft remains a first-try observation if its repair is interrupted."""
    groups=defaultdict(list)
    for row in rows:groups[row['episode_key']].append(row)
    result=[]
    for key,rs in groups.items():
        rs.sort(key=lambda r:r['attempt'])
        if len({r['attempt'] for r in rs})!=len(rs):raise ValueError('duplicate attempts: '+key)
        first=rs[0]
        if first['attempt']!=1 or first['failure']=='model_error':continue
        result.append({**first,'first':first['pass'],
                       'first_out':first['tokens_out'] if first.get('mode')!='full-agent' else None,
                       'estimated':first['tokens_estimated']})
    return result


def paired(a, b, metric, draws=10000):
    aa = {(r['task'], r['sample']): r for r in a}
    bb = {(r['task'], r['sample']): r for r in b}
    pairs = sorted(aa.keys() & bb.keys())
    tasks = sorted({t for t, s in pairs})
    if len(tasks) < 2: return None
    differences = [st.mean(float(aa[k][metric]) - float(bb[k][metric]) for k in pairs if k[0] == t) for t in tasks]
    rng = random.Random(20261009)
    dist = sorted(sum(rng.choices(differences, k=len(tasks)))/len(tasks) for _ in range(draws))
    return {'tasks': len(tasks), 'pairs': len(pairs), 'difference': st.mean(differences),
            'lo': dist[int(draws * .025)], 'hi': dist[int(draws * .975)],
            'small_difference': abs(st.mean(differences)) < .10 if metric in ('first', 'final', 'within3') else None}


def pct(v): return f'{100*v:.1f}%'

def matched_ratio(a, b, metric):
    aa={(r['task'],r['sample']):r for r in a}
    bb={(r['task'],r['sample']):r for r in b}
    keys=sorted(aa.keys() & bb.keys())
    if not keys or any(aa[k][metric] is None or bb[k][metric] is None for k in keys): return None
    tasks=sorted({t for t,_ in keys})
    av=st.mean(st.mean(aa[k][metric] for k in keys if k[0]==t) for t in tasks)
    bv=st.mean(st.mean(bb[k][metric] for k in keys if k[0]==t) for t in tasks)
    return av/bv if bv else None

def edit_rejections(rs):
    return sum(sum(e.get('tool')=='ptl_edit' and
                   (e.get('isError') or not e.get('result',{}).get('ok',False))
                   for e in r.get('native_events',[])) for episode in rs for r in episode['rows'])


def set_complete(eps, models, tasks, arms=('S1', 'P'), samples=3):
    expected={(model,arm,task,sample) for model in models for arm in arms
              for task in tasks for sample in range(1,samples+1)}
    observed={(r['model'],r['arm'],r['task'],r['sample']) for r in eps}
    return bool(expected) and expected <= observed


def native_fix_metrics(events):
    """Source-matched opportunities/actions; compiler reads are not independent offers."""
    offered={};accepted=set();applied=passed=0;pending=[]
    for e in events:
        source=e.get('source_before')
        diagnostics=e.get('result',{}).get('diags',[]) if e.get('tool')=='ptl_check' else []
        if 'run' in e:
            source=e['code'];diagnostics=e['evaluation']['diagnostics']
            for fixed in list(pending):
                if e['evaluation']['pass'] and source==fixed:
                    passed+=1;pending.remove(fixed)
        fixes=[f for d in diagnostics for f in d.get('fixes',[]) if f.get('app')=='machine']
        if source is not None and fixes:offered[source]=fixes
        if e.get('tool')=='ptl_edit' and source in offered and not e.get('isError'):
            for fix in offered[source]:
                try:match=apply_edits(source,fix['edits'])==e.get('source_after')
                except (ValueError,KeyError,IndexError):match=False
                if match:accepted.add(source);break
        if (e.get('tool')=='ptl_fix' and e.get('result',{}).get('applied')
                and source is not None and e.get('source_after')!=source):
            applied+=1;pending.append(e['source_after'])
    return len(offered),len(accepted),applied,passed


def legacy_protocol_cost(rs):
    # These two measured episodes predate immediate termination at the first
    # tool request. Preserve their outcomes and billed usage, but do not mix
    # their costs into a controlled token comparison.
    return any(r['model']=='nemotron-3.5-lightning-free' and r['sample']==1
               and r['task'] in ('t01_word_freq','t03_rle_encode')
               and (r['arm']=='S1' or r.get('shared_episode','').startswith('nemotron-3.5-lightning-free/S1/')
                    or (r['task']=='t01_word_freq' and
                        r.get('shared_first_draft','').startswith('nemotron-3.5-lightning-free/S1/')))
               for r in rs)

def provider_reason(error):
    if not error:return '-'
    if isinstance(error,dict):
        return f'{error.get("type","provider")}: {error.get("message", "unavailable")}'+(
            f' (HTTP {error["status"]})' if error.get('status') else '')
    return str(error)[:200]

def ci(v): return 'unavailable' if v is None else f'{100*v["difference"]:+.1f} pp [{100*v["lo"]:+.1f}, {100*v["hi"]:+.1f}]'
def table(header, rows):
    return '\n'.join(['| ' + ' | '.join(header) + ' |', '| ' + ' | '.join('---' for _ in header) + ' |'] +
                     ['| ' + ' | '.join(str(x).replace('|', '\\|').replace('\n', ' ') for x in row) + ' |' for row in rows])


def stage(row):
    if any(t.get('exit')==124 and 'TIMEOUT' in t.get('stderr','') for t in row.get('evaluation',{}).get('tests',[])):
        return 'timeout (30s per case)'
    if row['failure'] in ('runtime', 'wrong', 'model_error','tool_protocol'): return row['failure']
    codes = row['codes']
    if any(c.startswith(('T', 'X')) for c in codes): return 'type/shape'
    if any(c in ('E105', 'E107', 'E108', 'E109', 'E110', 'E120', 'E123') for c in codes): return 'name/binding'
    return 'syntax'


def build(directory):
    metadata = json.loads((directory / 'manifest.json').read_text())
    rows = []
    for file in ('test.jsonl', 'trap.jsonl', 'ml.jsonl'):
        if (directory / file).exists(): rows += [json.loads(s) for s in (directory / file).read_text().splitlines()]
    eps = episodes(rows)
    firsts=known_firsts(rows)
    held = set(metadata['tasks'])
    core = [r for r in eps if r['task'] in held]
    groups = defaultdict(list)
    first_groups=defaultdict(list)
    for r in core: groups[(r['model'], r['arm'])].append(r)
    first_core=[r for r in firsts if r['task'] in held]
    for r in first_core:first_groups[(r['model'],r['arm'])].append(r)
    models = sorted({r['model'] for r in first_core})
    expected = 30 * 3
    summary, output = {}, []
    out = ['# Yukon Phase B and release report (E5)', '',
           'This is a measured evaluation of a frozen binary, not a release certification. '
           'Missing model/arm coverage makes the corresponding release gate FAIL (incomplete evidence). '
           'Performance remains TODO until P5/M6 are complete.', '',
           f'Binary SHA-256: `{metadata["binary_sha256"]}`. Version: `{metadata["version"]}`. '
           f'Core spec: **{metadata["core_tokens"]} o200k tokens**. '
           'Attempts retain binary/version hashes, Potato spec hashes, source, all diagnostics and hidden-test outcomes.', '',
           'Evaluation uses the 30 held-out core tasks, three samples per task, two workers and `nice -n 10`. '
           'First try is the unassisted draft (one-shot); check loop allows three total evaluations. '
           'ED uses the installed native CLIs with an ephemeral MCP tool server that enforces five '
           'evaluation runs and confines all edits to the candidate. '
           'The native CLI has a 1,800-second response guard; Python P-full has the same budgets. '
           'For full-agent arms, “first” means the first task-test evaluation, which can follow static '
           'checks/edits; it is not the one-shot pass rate. The original ptl_write draft is also stored. '
           'Default CLI temperatures are retained. '
           'Native provider interruptions preserve evaluated drafts, the current edited candidate, '
           'usage and the remaining run budget; a fresh confined CLI continues from the candidate '
           'and last evaluation feedback. A completed successful test is not discarded if the '
           'CLI connection fails afterward. '
           'GPT-6.1-Sol replaces GPT-6 Luna as requested: high for one-shot/check-loop, xhigh for full-agent '
           'runs. No gpt-6-sol is used.', '',
           '## Results', '']
    for model,arm in sorted(set(groups)|set(first_groups)):
        rs=groups.get((model,arm),[]);fs=first_groups.get((model,arm),[])
        reference = 'P-full' if arm in ('ED-text','ED-ptl','P-full') else 'P'
        py = groups.get((model, reference), [])
        py_first=first_groups.get((model,reference),[])
        n = len(rs)
        f=st.mean(r['first'] for r in fs) if fs else None
        final=st.mean(r['final'] for r in rs) if rs else None
        diff = None if arm in ('P','P-full') else paired(fs, py_first, 'first')
        fdiff = None if arm in ('P','P-full') else paired(rs, py, 'final')
        missing_usage=any(r['estimated'] for r in rs+py+fs+py_first)
        incomparable_cost=legacy_protocol_cost(rs+fs)
        ratio = None if missing_usage or incomparable_cost else matched_ratio(rs,py,'tokens')
        out_ratio = None if missing_usage or incomparable_cost else matched_ratio(fs,py_first,'first_out')
        summary[f'{model}/{arm}'] = {'episodes': n,'first_drafts':len(fs), 'first': f, 'final': final,
            'paired_first': diff, 'paired_final': fdiff, 'tokens_ratio': ratio,
            'first_output_ratio': out_ratio,
            'complete': {(r['task'],r['sample']) for r in rs} == {(t,s) for t in held for s in (1,2,3)},
            'python_reference': reference,
            'estimated_tokens': missing_usage,'incomparable_token_protocol':incomparable_cost}
        rounds_to_pass=[e['rounds_to_pass'] for e in rs if e['final']]
        output.append([model, arm, f'{len(fs)}/{expected}',f'{n}/{expected}',pct(f) if f is not None else '-',
                       pct(st.mean(r['within2'] for r in rs)) if rs else '-',pct(final) if final is not None else '-',
                       f'{st.mean(r["rounds"] for r in rs):.2f}' if rs else '-',
                       f'{st.mean(rounds_to_pass):.2f}' if rounds_to_pass else '-',
                       '-' if ratio is None else f'{ratio:.2f}x',
                       '-' if out_ratio is None else f'{out_ratio:.2f}x', ci(diff), ci(fdiff)])
    out.append(table(['Model', 'Arm', 'First drafts','Closed episodes', 'First', 'Within 2', 'Final', 'Mean eval rounds','Rounds to pass', 'Total tokens/P',
                      'First output/P', 'First gap/P [95% CI]', 'Final gap/P [95% CI]'], output))
    out += ['', 'Planned core coverage (completed episodes; each cell requires 90):', '',
            table(['Model']+ARMS,[[model]+[summary.get(f'{model}/{arm}',{}).get('episodes',0)
                  for arm in ARMS] for model in metadata.get('evaluation_models',models)]),
            '', 'Zero means no closed episodes; first-draft counts can still include interrupted '
            'repairs. A zero coverage count never means 0% pass.', '']
    if (directory/'availability.json').exists():
        availability=json.loads((directory/'availability.json').read_text())
        out += ['',table(['CLI model probe','Available','Provider error'],[
            [r['model'],r['available'],provider_reason(r.get('error'))]
            for r in availability['probes']]),'']
    out += ['', 'Paired bootstrap: 10,000 draws, seed 20261009, task clusters; samples are averaged '
            'within task before resampling. Intervals are percentile intervals. Differences below 10 points '
            'are treated as not significant as pre-registered, even when a percentile interval excludes zero. '
            'Intervals do not compensate for an incomplete task/sample matrix. '
            'First-try statistics include a valid failed draft even when a later repair times out. '
            'Final/round/token statistics require a closed episode; both denominators are shown. '
            'Interrupted repairs cannot selectively remove hard first drafts. '
            'Token ratios include every '
            'failed model call and cached input tokens and use matching task/sample pairs; missing usage '
            'makes a token gate unmeasurable. Potato program executions have a 30-second per-case guard. '
            'One-shot/check-loop tool requests terminate the episode as protocol failures. Two early '
            'Nemotron episodes preceded immediate termination; their observed request costs are retained, '
            'so their controlled token ratios (and shared derivatives) are unavailable. An upstream-504 '
            'repair following one of those violations is archived as infrastructure evidence. '
            'The initial Python baseline used 20 seconds; no Python case reached that guard, so those '
            'outcomes are also valid under the common 30-second guard used in subsequent runs.', '',
            '## Ablations and pre-registered decisions', '']
    if (directory/'legacy-feedback.jsonl').exists():
        legacy=[json.loads(s) for s in (directory/'legacy-feedback.jsonl').read_text().splitlines()]
        out[-2:-2]=[f'{len(legacy)} legacy repair calls on {len({r["episode_key"] for r in legacy})} '
            'episodes received oversized stress-input feedback. They are archived in '
            '`legacy-feedback.jsonl` and excluded from the controlled matrix. Only repairs were '
            'rerun; their original first drafts and first-try outcomes were preserved. The final '
            'repair protocol limits strings to 600 characters, lists to 20 entries, and reports '
            'at most two failing task cases. Full hidden evidence remains in each evaluation row.', '']
    ablations = []
    for model in models:
        for a, b in [('S4','S1'),('S5-0.8k','S5-2.5k'),('S5-1.5k','S5-2.5k'),
                     ('F1','F0'),('F2','F0'),('DG-detailed','DG-concise'),('ED-ptl','ED-text')]:
            ar, br = groups.get((model,a),[]), groups.get((model,b),[])
            af,bf=first_groups.get((model,a),[]),first_groups.get((model,b),[])
            if not af or not bf: continue
            ablations.append([model, a + ' − ' + b, ci(paired(af,bf,'first')), ci(paired(ar,br,'within3')),
                              'complete' if len(ar)==expected and len(br)==expected else 'incomplete'])
    out.append(table(['Model','Comparison','First [95% CI]','Within 3 [95% CI]','Coverage'],ablations))
    out += ['', 'S1 is the core spec with the explicit “Not Python” table removed; S4 adds that exact table. '
            'The repeated reminders remain in both. S5 pages select whole Markdown/code units under '
            '800/1,500/2,500 o200k-token budgets; frozen texts and counts are published under `specs/`. '
            'F0 removes hints and fixes, F1 exposes hints without fixes, F2 exposes both and actually runs '
            '`potato fix`; checking a changed fixed program consumes one of the same three evaluation '
            'rounds, without billing a model call. DG calls the compiler’s real concise/detailed renderer. ED-text performs exact '
            'unique replacements; ED-ptl calls the real guarded edit endpoint and records rejections. '
            'L-checked is the real checked-indent compiler; L-indent is unavailable because no front-end '
            'flag exists. No results are invented for that arm. F/DG/L conditions share each original S1 '
            'first draft, holding the draft fixed to isolate repair feedback; shared rows name their source '
            'episode. A shared first generation is counted in each arm’s hypothetical tokens-to-solve, '
            'but is not billed again. S4 and S5-2.5k have identical full-spec text at 2,371 tokens.', '']
    out += ['DG-concise and L-checked are identical to the baseline S1 condition; S5-2.5k is identical '
            'to S4. These identical conditions reuse their three original samples and name `shared_episode` '
            'in the logs. They are not additional independent measurements.', '']
    decisions = []
    for model in models:
        s = {a: summary.get(f'{model}/{a}') for a in ARMS}
        complete_specs = [a for a in ('S1','S4','S5-0.8k','S5-1.5k','S5-2.5k') if s[a] and s[a]['complete']]
        if len(complete_specs)==5:
            best=max(s[a]['first'] for a in complete_specs)
            shortest=min((a for a in complete_specs if s[a]['first']>=best-.02),
                         key=lambda a: metadata['specs'][a]['tokens'])
            decisions.append(f'{model}: shortest spec within 2 points of best: **{shortest}**.')
        else: decisions.append(f'{model}: spec-length decision **withheld**, missing complete arms.')
        if all(s[a] and s[a]['complete'] for a in ('S1','S4')):
            decisions.append(f'{model}: S4 ≥ S1: **{s["S4"]["first"] >= s["S1"]["first"]}**.')
        if all(s[a] and s[a]['complete'] for a in ('DG-concise','DG-detailed')):
            delta=st.mean(r['within3'] for r in groups[model,'DG-detailed'])-st.mean(r['within3'] for r in groups[model,'DG-concise'])
            decisions.append(f'{model}: detailed minus concise final pass {100*delta:+.1f} pp; '
                             f'{"switch to detailed" if delta>=.05 else "retain concise"}.')
        if all(s[a] and s[a]['complete'] for a in ('ED-text','ED-ptl')):
            text_bad=edit_rejections(groups[model,'ED-text'])
            guarded_bad=edit_rejections(groups[model,'ED-ptl'])
            equal=s['ED-text']['final']==s['ED-ptl']['final']
            decisions.append(f'{model}: rejected edits text={text_bad}, guarded={guarded_bad}; '
                f'{"document ptl_edit as default" if equal and guarded_bad<text_bad else "retain existing edit guidance"} '
                '(fewer failures at equal final pass rate required).')
    out += decisions + ['', 'No default is changed from incomplete or inconclusive comparisons. '
                         'The Phase A ≥3%/one-meaning foreign-form rule remains owned by E4/F5.', '',
                         '## First-try failures and fix/edit metrics', '']
    evidence_path=directory/'phase-a-decision-evidence.json'
    if evidence_path.exists():
        evidence=json.loads(evidence_path.read_text())
        insertion=out.index('## First-try failures and fix/edit metrics')
        out[insertion:insertion]=[
            f'The existing Phase A dev-task lexical audit has {evidence["valid_drafts"]} usable drafts '
            f'of {evidence["drafts"]} requested. Forms meeting its ≥3% threshold are below. '
            'These are prior elicitation evidence, not new held-out measurements; a frequent form '
            'with conflicting semantics does not receive automatic acceptance. The exact source '
            'hash and classifications are frozen in `phase-a-decision-evidence.json`.', '',
            table(['Phase A form','Drafts','Share','Meaning classification','E4 decision'],[
                [r['label'],r['drafts'],pct(r['share']),r['rule1'],r['decision']]
                for r in evidence['table'] if r['share']>=evidence['threshold']]), '']
    causes = Counter(); examples={}
    for r in first_core:
        if r['arm']=='S1' and not r['first']:
            errors=[d for d in r['diagnostics'] if d.get('sev', 'error')=='error']
            if errors:
                for code in {d.get('code','?') for d in errors}:
                    causes[(code,'')]+=1
                    examples.setdefault(code,next(d.get('msg','') for d in errors if d.get('code','?')==code))
            else:
                cause=stage(r)
                message={'tool_protocol':'Tool request in an unassisted condition',
                         'timeout (30s per case)':'Frozen program exceeded the per-case guard',
                         'wrong':'Output differed from the task reference',
                         'runtime':'Nonzero runtime exit without a structured diagnostic'}.get(cause,'')
                causes[(cause,message)]+=1
    out.append(table(['Cause', 'First attempts affected (S1)'],
                     [[f'{c}: {m or examples.get(c, "")}', n] for (c,m),n in causes.most_common(15)]))
    findings=[]
    for model in ('sonnet-5.5','gpt-6.1-sol'):
        measured=summary.get(f'{model}/S4');reference=summary.get(f'{model}/P')
        if measured and reference and measured['complete'] and reference['complete']:
            findings.append(f'- {model}, emitted core: **{pct(measured["first"])} first try** '
                f'versus {pct(reference["first"])} Python; paired gap '
                f'{ci(measured["paired_first"])}. Final pass is {pct(measured["final"])} '
                f'versus {pct(reference["final"])} Python.')
    if causes:
        leading=', '.join(f'{code} ({count} affected first drafts)' for (code,_),count in causes.most_common(2))
        findings.append(f'- The leading S1 first-draft failure classes are {leading}. '
            'Redeclarations include reused loop names; the frozen core omits an explicit '
            'one-declaration-per-scope rule. Timeout failures use this pre-P5 binary.')
    if findings:
        insertion=out.index('## Results')
        out[insertion:insertion]=['## Key findings','']+findings+['',
            'Partial model/arm results below remain provisional; paired intervals use only matching '
            'task/sample pairs. Performance measurements await P5/M6.','']
    metrics=[]
    for (model,arm),rs in sorted(groups.items()):
        offered=sum(not r['pass'] and r.get('fix_exposed',True) and any(f.get('app')=='machine' for d in r['diagnostics'] for f in d.get('fixes',[]))
                    for e in rs for r in e['rows'])
        applied=sum(bool(r.get('fix_applied')) for e in rs for r in e['rows'])
        accepted=sum(r.get('fix_exposed',True) and bool(r.get('model_fix_accepted')) for e in rs for r in e['rows'])
        fixes_pass=sum(bool(r.get('fix_to_pass')) for e in rs for r in e['rows'])
        native=any(e.get('mode')=='full-agent' for e in rs)
        if native:
            counts=[native_fix_metrics([event for r in e['rows'] for event in r.get('native_events',[])]) for e in rs]
            offered,accepted,applied,fixes_pass=(sum(c[i] for c in counts) for i in range(4))
        rejected=edit_rejections(rs)
        mix=Counter(stage(r) for r in rs if not r['first'])
        metrics.append([model,arm,str(dict(mix)),offered,applied,accepted,
                        pct(accepted/offered) if offered else '-',fixes_pass,
                        pct(fixes_pass/applied) if applied else '-',rejected])
    out += ['', table(['Model','Arm','First-failure stage mix','Fix opportunities','Auto fix actions',
                        'Exact model fix acceptance','Exact acceptance rate','Fix-to-pass','Fix-to-pass rate','Rejected edits'],metrics), '',
            'Loop fix opportunities are failed evaluations with an exposed machine fix. '
            'Model fix acceptance counts exact source transformations by an offered machine fix; '
            'it is a conservative lower bound when the model also changes unrelated code. F0/F1 '
            'hide fixes, so they have no exposed-fix acceptance denominator. F2 automatic '
            'applications and their subsequent hidden-test success are recorded separately. Native '
            'opportunities are unique candidate sources with an offered machine fix; edits count '
            'when their before/after sources exactly match that fix. Native automatic fix-to-pass '
            'requires a subsequent successful evaluation of that exact fixed source.', '',
            '## Trap and ML-mutation evidence', '']
    verification = json.loads((directory/'verification.json').read_text()) if (directory/'verification.json').exists() else {}
    probes = verification.get('traps', [])
    muts = verification.get('mutations', [])
    if probes:
        out += [f'Direct semantic probes: {sum(r["outcome"]=="silent" for r in probes)}/{len(probes)} '
                f'silent ({100*sum(r["outcome"]=="silent" for r in probes)/len(probes):.1f}%); '
                'runtime range errors without a pointed fix are not credited.', '']
    if muts:
        out += [f'Direct ML mutants: {sum(r["outcome"] in ("static","runtime-with-fix") for r in muts)}/{len(muts)} '
                f'pointed catches; {sum(bool(r.get("fixed_pass")) for r in muts)}/{len(muts)} repaired fixtures pass.', '']
    out.append(table(['Probe','Expected','Observed','Expected code','Fixed passes'],
                     [[r['task'],r['expected'],r['outcome'],','.join(r['codes']),r.get('fixed_pass','-')] for r in probes+muts]))
    extra=[]
    for category in ('trap','ml'):
        for model in models:
            py=[r for r in eps if r['category']==category and r['model']==model and r['arm']=='P']
            py_first=[r for r in firsts if r['category']==category and r['model']==model and r['arm']=='P']
            for arm in ('S1','P'):
                rs=[r for r in eps if r['category']==category and r['model']==model and r['arm']==arm]
                fs=[r for r in firsts if r['category']==category and r['model']==model and r['arm']==arm]
                if not fs:continue
                silent=sum(r['failure']=='wrong' for r in fs)
                expected_extra=len(metadata['sets'][category])*metadata['samples']
                extra.append([model,category,arm,f'{len(fs)}/{expected_extra}',f'{len(rs)}/{expected_extra}',
                              pct(st.mean(r['first'] for r in fs)),
                              pct(st.mean(r['final'] for r in rs)) if rs else '-',silent,
                              ci(paired(fs,py_first,'first')) if arm=='S1' else '-',
                              ci(paired(rs,py,'final')) if arm=='S1' else '-'])
    out += ['',table(['Model','Task set','Arm','First drafts','Closed episodes','First','Final','First wrong programs',
                     'First gap/P [95% CI]','Final gap/P [95% CI]'],extra), '',
            'The direct mutation audit checks expected X/W codes, not unrelated syntax/name failures. '
            'A warning with a machine fix counts as a static catch (E3 rule). Fixed fixtures must independently '
            'check and pass hidden edge tests. Agent-generated silent wrong outputs are reported separately '
            'from deterministic semantic probes; an unrelated algorithmic error is not relabeled a semantic trap.', '',
            'The typed `groups.setdefault("u", empty).append("a")` probe checks without a diagnostic and '
            'prints `{\'u\': []}`; Python reference semantics produce `{\'u\': [\'a\']}`. The original '
            'untyped probe failed earlier with an unrelated T307; both probes are preserved. Integer/float '
            'range errors in traps 12/14 have no machine fix, so they do not satisfy the runtime-with-fix gate.', '',
            '## Release gates (§7.3)', '']
    gates=[]
    gate_arm=metadata.get('emitted_spec_arm','S4')
    out += [f'Agent/token release gates use **{gate_arm}**, whose text is the frozen binary’s emitted '
            'full core spec. S1 removes the table for the ablation; spec-size recommendations are separate.', '']
    primary=[summary.get(f'{m}/{gate_arm}') for m in ('sonnet-5.5','gpt-6.1-sol')]
    pyside=[summary.get(f'{m}/P') for m in ('sonnet-5.5','gpt-6.1-sol')]
    complete=all(s and s['complete'] for s in primary+pyside)
    cohort=metadata.get('evaluation_models',models)
    cohort_ptl=[summary.get(f'{m}/{gate_arm}') for m in cohort]
    cohort_py=[summary.get(f'{m}/P') for m in cohort]
    opencode_models=[m for m in cohort if metadata['models'][m][0]=='opencode']
    all_models=all(s and s['complete'] for s in cohort_ptl+cohort_py) and len(opencode_models)>=2
    first_ok=complete and all(s['first']>=.90 for s in primary) and all_models and all(
        s['paired_first'] and s['paired_first']['difference']>=-.08 for s in cohort_ptl)
    loop_ok=all_models and all(s['paired_final'] and s['paired_final']['difference']>=-.02 for s in cohort_ptl)
    token_ok=all_models and all(not s['estimated_tokens'] and s['tokens_ratio'] is not None
        and s['first_output_ratio'] is not None and s['tokens_ratio']<=1.25
        and s['first_output_ratio']<=1.2 for s in cohort_ptl)
    gates.append(['Agent, one-shot','PASS' if first_ok and all_models else 'FAIL',
                  f'Selected-cohort numeric thresholds: {bool(first_ok)}; complete {gate_arm}/P coverage: {bool(all_models)}.'])
    gates.append(['Agent, check loop','PASS' if loop_ok and all_models else 'FAIL',
                  f'Reachable-model numeric thresholds: {bool(loop_ok)}; complete cross-model evidence required.'])
    gates.append(['Tokens','PASS' if token_ok and all_models else 'FAIL',
                  f'Reachable-model token thresholds: {bool(token_ok)}; see per-model measured ratios.'])
    traps_ok=len(probes)==15 and all(r['outcome'] in ('static','runtime-with-fix','same') for r in probes)
    agent_traps=[r for r in firsts if r['task'] in metadata['sets']['trap'] and r['arm']=='S1']
    trap_coverage=set_complete(eps,cohort,metadata['sets']['trap'],samples=metadata['samples'])
    traps_ok=traps_ok and trap_coverage and not any(r['failure']=='wrong' for r in agent_traps)
    gates.append(['Traps','PASS' if traps_ok else 'FAIL',
                  f'15 deterministic probes; complete selected-cohort S1/P evidence: {trap_coverage}. Wrong/unclassified/missing outcomes fail closed.'])
    ml_coverage=set_complete(eps,cohort,metadata['sets']['ml'],samples=metadata['samples'])
    agent_ml=[r for r in firsts if r['task'] in metadata['sets']['ml'] and r['arm']=='S1']
    mut_ok=(len(muts)==8 and sum(r['outcome'] in ('static','runtime-with-fix') for r in muts)/8>=.90
            and not any(r['outcome']=='silent' for r in muts)
            and ml_coverage and not any(r['failure']=='wrong' for r in agent_ml))
    gates.append(['ML mutations','PASS' if mut_ok else 'FAIL',
                  f'Expected static diagnostics or pointed runtime fix; no silent wrong training. Complete S1/P evidence: {ml_coverage}. Repair success is reported separately.'])
    correctness=verification.get('correctness',{})
    correct_ok=bool(correctness.get('all_tiers_100') and correctness.get('million_fuzz_no_divergence') and correctness.get('fix_invariant_100'))
    gates.append(['Correctness','PASS' if correct_ok else 'FAIL','All tiers and 1M fuzz cases await P5; frozen VM/interp and fix results below.'])
    gates.append(['Speed','FAIL — pending P5/M6','Unmeasured; performance TODO and exact commands below.'])
    spec_ok=metadata['core_tokens']<=2500 and verification.get('spec_blocks',{}).get('ok',False)
    gates.append(['Spec','PASS' if spec_ok else 'FAIL',f'{metadata["core_tokens"]} o200k tokens; all embedded blocks pass in verification.json. '
                  '[CI workflow](../../.github/workflows/yukon-docs.yml) runs the same spec-check command.'])
    out.append(table(['Gate','Verdict','Evidence / limitation'],gates))
    out += ['', 'The product tagline “The language your agent gets right the first time, and it runs 20x '
            'faster than Python.” is **not established** by this run. Best-of-test agent latency is not '
            'a language performance benchmark. The 72% phase-1 Sonnet result is contextual: B1 used '
            '50 tasks/one sample; this run uses the held-out 30/three samples. The stored B1 held-out '
            'subset is 22/30 (73.3%) first try, 30/30 final, versus Python 30/30 for both.', '',
            '## Frozen correctness evidence', '']
    corpus=correctness.get('corpus',{})
    out.append(table(['Tier','Passed','Failed','Pending','Skipped','Total','Available'],[
        [tier,s.get('pass','-'),s.get('fail','-'),s.get('pend','-'),s.get('skip','-'),s.get('total','-'),s.get('available',False)]
        for tier,s in corpus.get('tiers',{}).items()]))
    fixes=verification.get('fix_audit',{})
    out += ['',f'Published-fix audit: {fixes.get("files",0)} files, '
            f'{fixes.get("executable_fixes",0)} executable fixes, '
            f'{fixes.get("templates",0)} non-executable templates, '
            f'{len(fixes.get("violations",[]))} invariant audit flags, '
            f'{len(fixes.get("incomplete",[]))} incomplete checks. '
            'Audit checks have a 10-second process guard and a 60-second per-fixture budget; '
            'timeouts are incomplete evidence. Flagged fixes and compiler responses are retained '
            'in `verification.json`; fixture sources are in `fix-fixtures.tar.gz` with hashes in '
            '`fix-fixtures.json`. That source snapshot was captured after the audit.', '']
    if (directory/'fix-parse-confirmation.json').exists():
        confirmation=json.loads((directory/'fix-parse-confirmation.json').read_text())
        out += [f'{sum(r["parse_exit"]==3 for r in confirmation)}/{len(confirmation)} sampled flags '
                'were independently confirmed with an empty `edit` request and `require=parse`, '
                'which rejects the fixed source before canonical printing. See `fix-parse-confirmation.json`.', '']
    out.append(table(['Fixture','Diagnostic','Fix','Failure evidence'],[
        [v['file'],v.get('code','-'),v.get('fix',{}).get('id','-'),
         v.get('error') or ', '.join(d.get('code','?')+': '+d.get('msg','') for d in v.get('after',{}).get('diags',[]))]
        for v in fixes.get('violations',[])[:20]]))
    out += ['',
            '## Open issues', '',
            '- DeepSeek V4 Pro, Kimi K3 and GLM 5.3 return `Go usage limit exceeded` (HTTP 429, weekly quota). '
            'Connectivity evidence is stored in `availability.json`; these are unavailable, not 0%-pass models.',
            '- GPT-6.1-Sol replaces GPT-6 Luna as requested; Opus/Haiku from the original plan are unmeasured. '
            'OpenCode fallbacks are MiMo V2.6 Flash and Nemotron 3.5 Lightning. The latter is '
            '[30B total / 3B active](https://build.nvidia.com/nvidia/nemotron-3.5-lightning-30b-a3b/modelcard), '
            'the smaller-model cohort; its hosted revision and serving quantization are undisclosed.',
            '- L-indent has no supported front-end flag. Full-agent first-completion token counts cannot '
            'be attributed per evaluation run; total episode usage is reported instead.',
            '- Missing arms/samples are visible in coverage counts. All release claims require a complete matrix.',
            '- The fix audit flags 76 machine fixes and one maybe fix; 16 checks are incomplete. '
            'The public outline endpoint serves as the parse oracle and also checks canonical symbol output. '
            'The flags include definite remaining parse errors; inspect raw evidence before assigning every flag '
            'to the compiler’s parse-only invariant.',
            '- Repaired ML fixtures mut01, mut05 and mut08 fail independently: singleton-batch bias broadcast '
            '(X402), integer-label cross-entropy (X403), and scalar maximum (T303), respectively. '
            'Fixture/API agreement needs review; these repairs cannot be credited as working.',
            '- E108 redeclarations (including reuse after a loop) are a major first-try failure class; '
            'the core spec does not state the no-shadowing/one-declaration-per-scope rule explicitly. '
            'Some otherwise valid VM programs time out at the 30-second hidden-test limit. These are '
            'agent-eval failures on this frozen pre-P5 binary, not performance release measurements.',
            '- P5/M6 performance, JIT/asm corpus parity and the million-program differential fuzz gate remain open.', '',
            '## Performance: TODO after P5/M6', '',
            'Run these commands after the P5 owner finishes. Build in E5 scratch with two cargo workers, '
            'freeze the result again, pin an allowed CPU, publish raw best-of-seven/median measurements, '
            'and list every unimplemented §4.7 row. The existing runnable perf subset does not certify '
            'the complete 20-benchmark release suite.', '', '```sh',
            'cd /root/PotatoLang',
            'E5_SCRATCH=/root/.cache/ptl-targets/e5',
            'mkdir -p "$E5_SCRATCH"',
            'mkdir -p bench/perf/results bench/agents/results/phaseB',
            'export TMPDIR="$E5_SCRATCH" CARGO_TARGET_DIR="$E5_SCRATCH/build" PYTHONPYCACHEPREFIX="$E5_SCRATCH/pycache"',
            'export PTL_THREADS=1 OMP_NUM_THREADS=1 OPENBLAS_NUM_THREADS=1 MKL_NUM_THREADS=1 NUMEXPR_NUM_THREADS=1 RAYON_NUM_THREADS=1',
            'cp /proc/cpuinfo bench/perf/results/e5-cpuinfo.txt',
            'export PTL_SIMD=$(python3 -c \'from pathlib import Path; s=Path("/proc/cpuinfo").read_text(); print("avx2" if "avx2" in s and "fma" in s else "baseline")\')',
            'nice -n 10 cargo build --manifest-path potato_lang/Cargo.toml --release -j 2',
            'cp "$CARGO_TARGET_DIR/release/potato" "$E5_SCRATCH/potato-after-p5"',
            'export POTATO_BIN="$E5_SCRATCH/potato-after-p5"',
            'sha256sum "$POTATO_BIN" > bench/agents/results/phaseB/perf-potato.sha256',
            'gzip -c "$POTATO_BIN" > bench/agents/results/phaseB/perf-potato.gz',
            'E5_CPU=$(python3 -c \'import os; print(min(os.sched_getaffinity(0)))\')',
            'nice -n 10 python3 bench/perf/p5.py --binary "$POTATO_BIN" --suite perf --runs 7 --cpu "$E5_CPU" --json bench/perf/results/e5-p5-perf.json',
            'nice -n 10 python3 bench/perf/p5.py --binary "$POTATO_BIN" --suite speed --runs 7 --cpu "$E5_CPU" --json bench/perf/results/e5-p5-speed.json',
            'nice -n 10 python3 bench/perf/run.py --potato "$POTATO_BIN" --no-build --runs 7 --cpu "$E5_CPU" --json bench/perf/results/e5-release.json',
            'nice -n 10 python3 tests/yukon/run.py --potato "$POTATO_BIN" --tiers interp,vm,jit,asm --jobs 2 --json > bench/agents/results/phaseB/corpus-after-p5.json',
            'nice -n 10 python3 scripts/p5-parity.py --binary "$POTATO_BIN" --output bench/agents/results/phaseB/parity-after-p5.json',
            'nice -n 10 cargo build --manifest-path potato_lang/Cargo.toml --release --example p5_fuzz -j 2',
            'nice -n 10 python3 scripts/fuzz-yukon-jit.py --binary "$CARGO_TARGET_DIR/release/examples/p5_fuzz" --count 1000000 > bench/agents/results/phaseB/fuzz-after-p5.log',
            'rm -rf -- "$E5_SCRATCH"', '```', '',
            'These commands intentionally leave unavailable measurements unavailable. Peak RSS/instruction '
            'counts are retained when supported; allocation counts, separate JIT compile attribution and '
            'remaining tensor/PyTorch/OpenBLAS/STREAM rows need their owning WPs’ instrumentation.', '',
            '## Reproduce agent evaluation', '', '```sh',
            'E5_SCRATCH=/root/.cache/ptl-targets/e5', 'mkdir -p "$E5_SCRATCH"',
            'export TMPDIR="$E5_SCRATCH" TIKTOKEN_CACHE_DIR="$E5_SCRATCH/tiktoken-cache" UV_CACHE_DIR="$E5_SCRATCH/uv-cache"',
            'export PYTHONPYCACHEPREFIX="$E5_SCRATCH/pycache"',
            'gzip -dc bench/agents/results/phaseB/frozen-potato.gz > "$E5_SCRATCH/potato"',
            'chmod +x "$E5_SCRATCH/potato"',
            'nice -n 10 uv venv --python 3.14.7 "$E5_SCRATCH/venv"',
            'nice -n 10 uv pip install --python "$E5_SCRATCH/venv/bin/python" tiktoken==0.14.0',
            'E5_MODELS="sonnet-5.5 gpt-6.1-sol mimo-v2.6-flash-free nemotron-3.5-lightning-free"',
            'E5_ARMS="P S1 S4 S5-0.8k S5-1.5k S5-2.5k F0 F1 F2 DG-concise DG-detailed P-full ED-text ED-ptl L-checked"',
            'nice -n 10 "$E5_SCRATCH/venv/bin/python" bench/agents/phase_b.py --models $E5_MODELS --arms $E5_ARMS',
            'nice -n 10 "$E5_SCRATCH/venv/bin/python" bench/agents/phase_b.py --models $E5_MODELS --set trap --arms S1 P',
            'nice -n 10 "$E5_SCRATCH/venv/bin/python" bench/agents/phase_b.py --models $E5_MODELS --set ml --arms S1 P',
            'nice -n 10 "$E5_SCRATCH/venv/bin/python" bench/agents/phase_b_verify.py',
            'nice -n 10 python3 bench/agents/phase_b_report.py',
            'rm -rf -- "$E5_SCRATCH"', '```', '']
    out += ['When OpenCode quota is available, use the same frozen-binary setup and run '
            '`nice -n 10 "$E5_SCRATCH/venv/bin/python" bench/agents/phase_b.py '
            '--models deepseek-v4-pro kimi-k3 glm-5.3` (then repeat for `--set trap --arms S1 P` '
            'and `--set ml --arms S1 P`). Unavailable calls stop the batch and are excluded.', '',
            'OpenCode v2 isolation follows its official '
            '[MCP configuration](https://opencode.ai/v2/docs/mcp-servers), '
            '[agent permission rules](https://opencode.ai/v2/docs/agents), and '
            '[snapshot setting](https://opencode.ai/v2/docs/snapshots). '
            'Per-episode standalone configurations disable snapshots. Paid one-shot profiles deny tools; '
            'free endpoints require the native toolkit to remain declared, so these profiles require approval '
            'with no approval input. Actual one-shot tool calls fail the episode rather than being rerolled. '
            'Full-agent profiles allow the candidate MCP tools; unrelated completed actions fail the episode. '
            'OpenCode full-agent profiles use its default Code Mode with the `potato_e5` namespace; '
            'the execute/search envelope is allowed only for the confined MCP functions and tool discovery. '
            'Rejected full-agent requests and OpenCode’s finish response envelope do not count as external actions. '
            'One-shot profiles reject any tool request, including a denied request, except that finish envelope. '
            'Python one-shot receives no separate spec document (the empty text is hashed); its full task prompt '
            'and language instructions are separately hashed.', '']
    return '\n'.join(out), {'schema':'ptl.phase-b-report/1','summary':summary,'gates':gates,
                           'key_findings':findings,'decisions':decisions,
                           'failure_causes':[{'code':c,'count':n,'message':m or examples.get(c,'')}
                                             for (c,m),n in causes.most_common(15)],
                           'episodes':len(eps),'first_drafts':len(firsts),'attempts':len(rows),'verification':verification}


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--results',type=Path,default=HERE/'results/phaseB')
    ap.add_argument('--out',type=Path,default=HERE.parents[1]/'docs/research/bench-yukon.md')
    a=ap.parse_args()
    markdown,data=build(a.results)
    a.out.write_text(markdown)
    (a.results/'summary.json').write_text(json.dumps(data,indent=2)+'\n')
    print(f'{data["episodes"]} valid completed episodes; wrote {a.out}')
    return 0


if __name__=='__main__': raise SystemExit(main())

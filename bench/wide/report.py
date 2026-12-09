#!/usr/bin/env python3
"""Render the saved, parity-checked measurements; never synthesize missing samples."""
import json
from pathlib import Path
D=Path(__file__).parent
LANES=['cold','warm','native','c','rust','python']
def read(name):
    p=D/name
    return json.loads(p.read_text()) if p.exists() else {}
def fmt(x):return f'{x:.3f}' if x is not None else '—'
def ratio(a,b):return f'{a/b:.2f}x' if a is not None and b else '—'
def coverage(task):return read('compile.json').get(task,{}).get('ptl',{}).get('stderr','').strip()
def render():
    build=read('build.json');out=['# BENCH-W results','', 'Measured on a shared VPS. These are whole-process elapsed milliseconds; no universal speed claim follows from this loaded machine.', '']
    if build:
        out += [f"Private compiler build: **{build['start_utc']} → {build['finish_utc']}**, {build['duration_ms']/1000:.1f} s (slot wait excluded).",f"Executable SHA256: `{build['compiler_sha256']}`. Matching archive hashes are in `build.json`. The shared uncommitted tree was read once and the executable/archives frozen before any measurements.",'']
    for filename,title in [('long.json','Long cohort: duration-target workloads'),('small.json','Small cohort: correctness and diagnostic timings')]:
        report=read(filename)
        if not report:continue
        out += [f'## {title}','',f"{report['started_utc']} to {report.get('finished_utc','INCOMPLETE')}; CPU {report['cpu']}; nice {report['nice']}; load before {report['load_before']}, after {report.get('load_after','pending')}. {report['samples']} interleaved fresh processes per successful lane.",'',*['- '+n+': '+v for n,v in report['versions'].items()], '', '| Task (N) | run cold | run warm | bake exe | C | Rust | Python | native/C | native/Rust | Python/native | C target |','|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|']
        for task,row in report['tasks'].items():
            m=row.get('median_ms',{});vals=[]
            for lane in LANES:
                if lane in m:vals.append(fmt(m[lane]));continue
                runs=row.get('runs',{}).get(lane,[]);failure=next((r for r in runs if r['status']!='ok'),None)
                vals.append('timeout >'+str(failure['limit_s'])+'s' if failure and failure['status']=='timeout' else 'ERROR' if failure else '—')
            out.append(f"| {task} ({row['n']}) | "+' | '.join(vals)+f" | {ratio(m.get('native'),m.get('c'))} | {ratio(m.get('native'),m.get('rust'))} | {ratio(m.get('python'),m.get('native'))} | "+('yes' if row.get('c_target_met') else 'no / diagnostic')+' |')
        out += ['', 'Minima (ms), independently selected; median ratios above are not ratios of minima.', '', '| Task | run cold | run warm | bake exe | C | Rust | Python |','|---|---:|---:|---:|---:|---:|---:|']
        for task,row in report['tasks'].items():out.append('| '+task+' | '+' | '.join(fmt(row.get('min_ms',{}).get(l)) for l in LANES)+' |')
        out += ['', 'Default-tier ratios (median). Warm means persistent code cache primed in another process.', '', '| Task | cold/C | cold/Rust | Python/cold | warm/C | warm/Rust | Python/warm | Cache files |','|---|---:|---:|---:|---:|---:|---:|---:|']
        for task,row in report['tasks'].items():
            m=row.get('median_ms',{});values=[]
            for l in ['cold','warm']:values += [ratio(m.get(l),m.get('c')),ratio(m.get(l),m.get('rust')),ratio(m.get('python'),m.get(l))]
            out.append('| '+task+' | '+' | '.join(values)+f" | {row.get('cache_files_after_measurement',0)} |")
        out += ['', 'Raw samples, every stdout/stderr, run order, flags and hashes: `'+filename+'`. Missing lanes are failed or censored, never assigned a fabricated ratio. Every successful timed sample passed byte-for-byte stdout parity.', '']
    out += ['## Native coverage and GAP LIST','', 'Coverage below is emitted by the privately frozen baker. Runtime imports within a native body can still be expensive; native coverage is not a claim that every operation runs unboxed. Source-profile evidence is from unmeasured small inputs. The top cause is a qualitative code-inspection attribution, not a measured percentage of elapsed time.', '']
    comp=read('compile.json');small=read('small.json');long=read('long.json')
    for task,c in comp.items():
        cov=coverage(task);out += ['### '+task,'', '```text', cov or str(c.get('ptl',{})), '```','']
        generated=(D/'generated'/(task+'.c'))
        code=generated.read_text() if generated.exists() else ''
        profile=read('profiles/'+task+'.json')
        try:prof=json.loads(profile.get('stdout','{}'))
        except json.JSONDecodeError:prof={}
        if 'fallback=[]' not in cov:
            reason='Top cause: native coverage is incomplete; the baker explicitly retains VM execution. Unsupported string/container/module operations therefore cannot be read as a fully native comparison.'
        elif task in ['hash-map','grid-dp','matrix-multiply','record-sort','fannkuch-redux']:
            reason='Top cause: conservative indexed-list/record access and arithmetic guards in the generated native kernel; see the retained C output. Direct native coverage does not remove bounds, COW or numeric semantics costs.'
        else:
            reason='Top cause: string/container construction and runtime imports in the generated native body. This workload has repeated decimal formatting, string traversal or allocation; see retained call sites and the profile.'
        out += [reason,'']
        if prof.get('hot_lines'):
            out += ['Profile hot lines (qualitative, including instrumentation):']
            for h in prof['hot_lines'][:3]:out.append(f"- `{h.get('src','').strip()}`: {h.get('pct',0):.1f}% sampled time at `{h.get('at','')}`.")
            out.append('')
        if prof.get('notes'):
            out.append('Profile notes: '+json.dumps(prof['notes'])[:3000]);out.append('')
        out += [f'Evidence: `generated/{task}.c`, `compile.json`, `profiles/{task}.json`; samples in `small.json` and `long.json`.','']
    out += ['## Practical feature gaps and fairness limits','', '- No big integers: pidigits omitted (SPEC.md makes int signed 64-bit).', '- Ordinary typed dict and actual JSON/CSV API probes are in `idiomatic/`; support, fallback and parity evidence are in `idiomatic.json`. These avoid making agent-written examples depend on custom probing logic.', '- Exact cross-language hash-library and general-parser internals cannot be aligned through the published ptl APIs. The accepted matched-kernel comparisons therefore use explicit common hash tables and a restricted JSON/CSV schema. They do not establish performance of idiomatic general JSON or builtin dicts against C/Rust libraries.', '- The frozen CLI profile command cannot forward program argv; source profiles use a scratch driver with small literal inputs. They are not timing samples.', '- Native and VM retain checked arithmetic, Unicode semantics and value/COW ownership; C/Rust need only handle the benchmark’s validated ASCII and i64-safe domain. Physical representation, allocator, growth policy and format implementation remain language/library differences.', '- CPU pinning does not isolate the CPU. Other agents and unrelated projects can contend with CPU 7. Record every sample; do not cherry-pick the minimum to claim the owner goal.', '- A cold persistent code cache is not a cold OS page cache, and a primed cache is not a warmed in-process JIT. Rows without code artifacts do not establish a code-cache benefit.', '- Long rows failing the C duration criterion or missing seven successful samples are explicitly diagnostic/censored. Small-row timings include material startup overhead and cannot substitute for the long acceptance cohort.', '']
    (D/'RESULTS.md').write_text('\n'.join(out))
if __name__=='__main__':render()

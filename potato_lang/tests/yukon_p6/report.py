#!/usr/bin/env python3
"""Assemble durable P6 tables from measured samples; never substitutes estimates."""
import json, math, re
from pathlib import Path

HERE = Path(__file__).resolve().parent
def load(name):
    return json.loads((HERE / name).read_text())
def time(row, tier):
    value = row['tiers'][tier]
    if 'best_s' not in value:
        return '>60 s timeout'
    assert len(value['samples']) == 7
    return f"{value['best_s'] * 1000:.3f}/{value['median_s'] * 1000:.3f}"
def speed(row, tier):
    value = row['tiers'][tier]
    if 'best_s' not in value:
        return 'unavailable'
    return f"{row['tiers']['python']['best_s'] / value['best_s']:.2f}x"
def geomean(values):
    return math.exp(sum(map(math.log, values)) / len(values))

lines = []
for suite in ['perf', 'speed']:
    before, after = load(f'{suite}-before.json'), load(f'{suite}-after.json')
    assert before['runs'] == after['runs'] == 7
    assert before['binary_sha256'] != after['binary_sha256']
    assert all(row['parity'] is True for row in after['rows'])
    lines += [f'bench/{suite}: BEFORE (best/median ms)',
              'workload       CPython             default             VM                  JIT                default speedup vs CPython']
    for row in before['rows']:
        lines.append(f"{row['benchmark']:14} {time(row,'python'):19} {time(row,'default'):19} {time(row,'vm'):19} {time(row,'jit'):19} {speed(row,'default')}")
    lines += ['', f'bench/{suite}: AFTER (best/median ms)',
              'workload       CPython             default             VM                  JIT                default speedup vs CPython']
    for row in after['rows']:
        lines.append(f"{row['benchmark']:14} {time(row,'python'):19} {time(row,'default'):19} {time(row,'vm'):19} {time(row,'jit'):19} {speed(row,'default')}")
    if suite == 'perf':
        lines += ['', 'Existing C references use the P5 runner gcc -O3 settings (not the P6 -O2 gate).',
                  'workload       C before            C after']
        for b, a in zip(before['rows'], after['rows']):
            lines.append(f"{a['benchmark']:14} {time(b,'c'):19} {time(a,'c')}")
    lines += ['', f"Before load: {before['load']}; after load: {after['load']}", '']

numeric = load('numeric.json')
assert all(row['parity'] for row in numeric['rows'])
for suite in ['perf','speed']:
    assert load(f'{suite}-after.json')['binary_sha256'] == numeric['binaries']['after']
    assert load(f'{suite}-before.json')['binary_sha256'] == numeric['binaries']['before']
lines += ['P6 typed optimization probes: BEFORE and AFTER in the same rotated batch.',
          'gcc -O2 -ffp-contract=off; best/median ms; CPython speedup uses after default best.',
          'workload       CPython             gcc -O2             before default      after default       before JIT          after JIT           CPython speedup / default:C']
ratios = []
jit_ratios = []
for row in numeric['rows']:
    t = row['tiers']
    ratio = t['after_default']['best_s'] / t['c_O2']['best_s']
    ratios.append(ratio)
    jit_ratios.append(t['after_jit']['best_s'] / t['c_O2']['best_s'])
    lines.append(f"{row['benchmark']:14} {time(row,'python'):19} {time(row,'c_O2'):19} {time(row,'before_default'):19} {time(row,'after_default'):19} {time(row,'before_jit'):19} {time(row,'after_jit'):19} {speed(row,'after_default')} / {ratio:.2f}x")
lines += ['', f'Typed probe geomean default/C = {geomean(ratios):.3f}x; explicit JIT/C = {geomean(jit_ratios):.3f}x.',
          'P6 <=1.5x gcc -O2 acceptance gate: NOT MET.',
          'These four probes are an optimization diagnostic subset, not the complete E1 release manifest.',
          f"Numeric load: {numeric['load']}", '',
          'Binaries (SHA256):', f"before: {numeric['binaries']['before']}",
          f"after:  {numeric['binaries']['after']}", '',
          'Warm calls (same process, seven calls after first native entry):',
          (HERE / 'warm.log').read_text().rstrip(), '',
          'Actual public-runner native coverage (includes module loop lifting):',
          (HERE / 'coverage.log').read_text().rstrip(), '', 'Verification counts:']
verification = {}
for name in ['release-final.log', 'release.log', 'final-targeted.log', 'jit-release.log', 'vm-release.log', 'no-feature.log']:
    path = HERE / name
    if not path.exists():
        continue
    contents = path.read_text()
    matches = re.findall(r'test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored', contents)
    assert matches and all(status == 'ok' and failed == '0' for status, passed, failed, ignored in matches), name
    passed, ignored = sum(int(m[1]) for m in matches), sum(int(m[3]) for m in matches)
    verification[name] = {'passed':passed, 'ignored':ignored, 'suites':len(matches)}
    lines.append(f'{name}: {passed} passed, {ignored} ignored across {len(matches)} suites.')
parity = load('parity-results.json')
assert not parity['differences']
lines += [f"Public interpreter/VM/JIT parity: {parity['matched']}/{parity['programs']} identical stdout, exit and full detailed diagnostic JSON.",
          'Final differential fuzz (fresh checked source and native compilation for every program):',
          (HERE / 'fuzz.log').read_text().splitlines()[-2],
          (HERE / 'fuzz.log').read_text().splitlines()[-1]]
verification['parity'] = parity
verification['fuzz'] = [json.loads(x) for x in (HERE / 'fuzz.log').read_text().splitlines()[-2:]]
assert verification['fuzz'][0]['divergences'] == 0
(HERE / 'verification-results.json').write_text(json.dumps(verification, indent=2) + '\n')
(HERE / 'measured-tables.txt').write_text('\n'.join(lines) + '\n')
print(f'Wrote measured-tables.txt; numeric gate {geomean(ratios):.3f}x gcc -O2.')

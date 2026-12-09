#!/usr/bin/env python3
"""P5 public interp/VM/JIT parity: output, exit, and full diagnostic JSON."""
import argparse
import json
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--binary', type=Path, required=True)
p.add_argument('--output', type=Path, required=True)
p.add_argument('--bake', action='store_true', help='Include optimizing C AOT executables (P8).')
p.add_argument('--scratch', type=Path, default=Path('/root/.cache/ptl-targets/p8-scratch'))
p.add_argument('--filter', help='Restrict to paths containing this text for reproducing a divergence.')
a = p.parse_args()
if a.bake:
    a.scratch.mkdir(parents=True, exist_ok=True)

env = dict(os.environ, POTATO_NO_SLEEP='1', NO_COLOR='1')
paths = sorted((ROOT / 'tests/yukon').rglob('*.ptl'))
if a.filter:
    paths = [path for path in paths if a.filter in str(path)]
failures = []
for number, path in enumerate(paths, 1):
    text = path.with_suffix('.in').read_text() if path.with_suffix('.in').exists() else ''
    rows = {}
    for tier in ('interp', 'vm', 'jit'):
        r = subprocess.run([str(a.binary), 'run', str(path), '--tier', tier,
                            '--json', '--format', 'detailed', '--input', text],
                           text=True, capture_output=True, env=env, timeout=60)
        try:
            d = json.loads(r.stdout)
            rows[tier] = {'process_exit': r.returncode, 'exit': d['exit'],
                          'stdout': d['stdout'], 'error': d.get('error')}
        except (ValueError, KeyError):
            rows[tier] = {'process_exit': r.returncode, 'raw_stdout': r.stdout,
                          'stderr': r.stderr}
    if a.bake:
        binary = a.scratch / 'parity-native'
        baked = subprocess.run(['nice', '-n', '10', str(a.binary), 'bake', str(path), '--to', 'exe', '-o', str(binary), '--json', '--format', 'detailed'],
                               text=True, capture_output=True, env=env, timeout=60)
        result = baked if baked.returncode else subprocess.run(['nice', '-n', '10', str(binary), '--json'], input=text,
                                                               text=True, capture_output=True, env=env, timeout=60)
        try:
            d = json.loads(result.stdout)
            rows['bake'] = {'process_exit': result.returncode, 'exit': d['exit'], 'stdout': d['stdout'], 'error': d.get('error')}
        except (ValueError, KeyError):
            rows['bake'] = {'process_exit': result.returncode, 'raw_stdout': result.stdout, 'stderr': result.stderr}
    if any(row != rows['vm'] for row in rows.values()):
        failures.append({'file': str(path.relative_to(ROOT)), **rows})
        print(f'difference: {path.relative_to(ROOT)}', flush=True)
    if number % 100 == 0:
        print(f'{number}/{len(paths)} checked, {len(failures)} differences', flush=True)
        a.output.parent.mkdir(parents=True, exist_ok=True)
        a.output.write_text(json.dumps({'schema': 'ptl.p5-parity/1', 'programs': len(paths), 'checked': number, 'bake': a.bake, 'matched': number-len(failures), 'differences': failures}, indent=2) + '\n')
report = {'schema': 'ptl.p5-parity/1', 'programs': len(paths), 'bake': a.bake,
          'matched': len(paths) - len(failures), 'differences': failures}
a.output.parent.mkdir(parents=True, exist_ok=True)
a.output.write_text(json.dumps(report, indent=2) + '\n')
print(f"{report['matched']}/{len(paths)} identical (stdout, exit, detailed diagnostic JSON)")
for f in failures[:10]:
    print(json.dumps(f))
raise SystemExit(bool(failures))

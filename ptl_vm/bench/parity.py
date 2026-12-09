#!/usr/bin/env python3
"""Compare the public tier adapters' stdout, process exit, and detailed diagnostic JSON."""
import argparse, json, pathlib, subprocess, os
ROOT = pathlib.Path(__file__).resolve().parents[2]
p = argparse.ArgumentParser()
p.add_argument('--binary', type=pathlib.Path, default=ROOT / 'potato_lang/target/release/potato')
p.add_argument('--output', type=pathlib.Path, default=ROOT / 'ptl_vm/bench/parity-results.json')
a = p.parse_args()
os.environ['POTATO_NO_SLEEP'] = '1'
paths = sorted((ROOT / 'tests/yukon').rglob('*.ptl'))
failures = []
for path in paths:
    text = path.with_suffix('.in').read_text() if path.with_suffix('.in').exists() else ''
    rows = {}
    for tier in ('interp', 'vm'):
        r = subprocess.run([str(a.binary), 'run', str(path), '--tier', tier, '--json', '--format', 'detailed', '--input', text], text=True, capture_output=True)
        try:
            d = json.loads(r.stdout)
            rows[tier] = {'process_exit': r.returncode, 'exit': d['exit'], 'stdout': d['stdout'], 'error': d.get('error')}
        except (ValueError, KeyError):
            rows[tier] = {'process_exit': r.returncode, 'raw_stdout': r.stdout, 'stderr': r.stderr}
    if rows['interp'] != rows['vm']:
        failures.append({'file': str(path.relative_to(ROOT)), **rows})
report = {'programs': len(paths), 'matched': len(paths) - len(failures), 'differences': failures}
a.output.write_text(json.dumps(report, indent=2) + '\n')
print(f"{report['matched']}/{len(paths)} identical (stdout, exit, detailed diagnostic JSON)")
for f in failures[:10]:
    print(json.dumps(f))
raise SystemExit(bool(failures))

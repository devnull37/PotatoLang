#!/usr/bin/env python3
"""Seven alternating one-epoch MNIST runs; data loading and evaluation excluded."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import time

ROOT = Path(__file__).resolve().parents[3]
p = argparse.ArgumentParser()
p.add_argument('--before', type=Path, required=True)
p.add_argument('--after', type=Path, required=True)
p.add_argument('--data', type=Path, required=True)
p.add_argument('--report', type=Path, required=True)
a = p.parse_args()
fixture = ROOT / 'potato_lang/tests/yukon_m6/mnist_epoch.ptl'
env = dict(os.environ, PTL_THREADS='2', OMP_NUM_THREADS='2', OPENBLAS_NUM_THREADS='2',
           PTL_JIT_CACHE='0', PTL_JIT_THREADS='0', PYTHONDONTWRITEBYTECODE='1')
# Export identical initial parameters for the optional PyTorch reference.
source = fixture.read_text().split('for epoch in range(1)')[0]
for key in ('w1', 'b1', 'w2', 'b2'):
    source += f'save_npy("{key}.npy", p.{key})\n'
export = a.data / 'export-parameters.ptl'
export.write_text(source)
subprocess.run([str(a.before), 'run', str(export), '--tier', 'vm'], cwd=a.data, env=env, check=True)
rows = {name: {'epoch_s': [], 'process_s': [], 'quality': []} for name in ('before', 'after')}
expected = None
for sample in range(7):
    engines = [('before', a.before), ('after', a.after)]
    if sample % 2: engines.reverse()
    for name, binary in engines:
        tick = time.perf_counter()
        r = subprocess.run([str(binary), 'run', str(fixture), '--tier', 'jit'], cwd=a.data,
                           env=env, capture_output=True, text=True, timeout=180)
        elapsed = time.perf_counter() - tick
        assert r.returncode == 0, (name, r.stdout, r.stderr)
        seconds = float(re.search(r'training_seconds=([0-9.]+)', r.stdout)[1])
        quality = re.sub(r'training_seconds=[0-9.]+\n', '', r.stdout)
        if expected is None: expected = quality
        assert quality == expected, (name, quality, expected)
        rows[name]['epoch_s'].append(seconds)
        rows[name]['process_s'].append(elapsed)
        rows[name]['quality'].append(quality)
        print(sample, name, seconds, quality.strip(), flush=True)
for row in rows.values():
    row['best_s'] = min(row['epoch_s']); row['median_s'] = sorted(row['epoch_s'])[3]
a.report.write_text(json.dumps({'threads': 2, 'batch': 64, 'rows': rows}, indent=2)+'\n')

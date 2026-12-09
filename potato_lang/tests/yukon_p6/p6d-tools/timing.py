#!/usr/bin/env python3
"""Cold + OSR-speed codegen time, rotated min of seven, no persistent cache."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys

binary, scratch = sys.argv[1], Path(sys.argv[2])
env = dict(os.environ, PTL_JIT_CACHE='0', PTL_JIT_THREADS='0', PTL_THREADS='1', PTL_JIT_CACHE_TRACE='1')
scale = {'fib': ('fib(39)', 'fib(35)'), 'loop3m': ('60000000', '3000000'),
         'nbody': ('400000', '20000'), 'spectral-norm': ('work(1200)', 'work(300)'),
         'mandelbrot': ('work(1600)', 'work(400)'), 'points': ('200000000', '10000000')}
rows = []
for task, (big, small) in scale.items():
    source = scratch / ('timing-' + task + '.ptl')
    source.write_text((scratch / 'sources' / (task + '.ptl')).read_text().replace(big, small))
    samples = {'before': [], 'after': []}
    for round_ in range(7):
        for label in (['before', 'after'] if round_ % 2 == 0 else ['after', 'before']):
            e = dict(env, PTL_P6D_DISABLE='warm,integer,ranges,bounds' if label == 'before' else '')
            p = subprocess.run([binary, 'run', str(source)], capture_output=True, text=True, env=e, check=True)
            ts = re.findall(r'jit-cache codegen/finalize: ([0-9.]+)(ns|µs|ms|s)', p.stderr)
            assert len(ts) == 2, (task, ts, p.stderr)
            samples[label].append([float(v) * {'ns': 1e-6, 'µs': 1e-3, 'ms': 1, 's': 1e3}[unit] for v, unit in ts])
    best = {label: min(ss, key=sum) for label, ss in samples.items()}
    row = dict(task=task, best_ms=best, samples_ms=samples)
    rows.append(row)
    print(json.dumps(row), flush=True)
(scratch / 'compile-times.json').write_text(json.dumps(rows, indent=2) + '\n')

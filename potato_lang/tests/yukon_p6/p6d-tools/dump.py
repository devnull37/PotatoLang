#!/usr/bin/env python3
"""Inspect all six hot functions, including the distinct entry-only speed code."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys

binary, scratch = sys.argv[1], Path(sys.argv[2])
dest = scratch / 'dumps'
dest.mkdir(exist_ok=True)
rows = []
sizes = {'fib': ('fib(39)', 'fib(20)'), 'loop3m': ('60000000', '30000'),
         'nbody': ('400000', '2000'), 'spectral-norm': ('work(1200)', 'work(40)'),
         'mandelbrot': ('work(1600)', 'work(100)'), 'points': ('200000000', '20000')}
for task, (big, small) in sizes.items():
    source = dest / (task + '.ptl')
    source.write_text((scratch / 'sources' / (task + '.ptl')).read_text().replace(big, small))
    for label, disable, entry in [('before', 'warm,integer,ranges,bounds', False),
                                  ('after-osr', '', False), ('after-entry', '', True)]:
        env = dict(os.environ, PTL_JIT_CACHE='0', PTL_JIT_THREADS='0', PTL_THREADS='1',
                   PTL_JIT_DUMP='1', PTL_P6D_DISABLE=disable)
        if entry:
            env['PTL_P6D_DUMP_ENTRY'] = '1'
        p = subprocess.run([binary, 'run', str(source)], capture_output=True, text=True, env=env, check=True)
        (dest / (task + '-' + label + '.txt')).write_text(p.stderr)
        sections = re.split(r'^=== (.*?) \((clif before opt|machine code)\)\n', p.stderr, flags=re.M)
        seen = {}
        for n in range(1, len(sections), 3):
            name, kind, body = sections[n:n+3]
            key = (name, kind)
            tier = seen.get(key, 0)
            seen[key] = tier + 1
            if kind == 'machine code':
                lines = [l.strip() for l in body.splitlines() if l.startswith('  ') and not l.strip().startswith('unwind')]
                row = dict(task=task, variant=label, function=name, tier='cold' if tier == 0 else 'speed',
                           instructions=len(lines), seto=sum(l.startswith('seto') for l in lines),
                           implicit_mul=sum('implicit: %rax, %rdx' in l for l in lines),
                           stack_operands=sum('(%rsp)' in l for l in lines))
            else:
                row = dict(task=task, variant=label, function=name, tier='cold' if tier == 0 else 'speed',
                           sadd_overflow=body.count('sadd_overflow'), smul_overflow=body.count('smul_overflow'),
                           brif=body.count('brif'))
            row['kind'] = kind
            rows.append(row)
            if kind == 'machine code' and tier > 0:
                print(json.dumps(row), flush=True)
(scratch / 'dump-counts.json').write_text(json.dumps(rows, indent=2) + '\n')

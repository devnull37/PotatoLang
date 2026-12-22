#!/usr/bin/env python3
"""Write cases/*.out: what CPython 3.13 prints for each program (np_*.py need numpy).

usage: python3 record.py [NAME...]
"""
import os
import pathlib
import subprocess
import sys

here = pathlib.Path(__file__).parent / 'cases'
for path in sorted(here.glob('*.py')):
    if sys.argv[1:] and path.stem not in sys.argv[1:]:
        continue
    r = subprocess.run([sys.executable, '-I', path.name], cwd=here, capture_output=True, timeout=60, env={**os.environ, 'TZ': 'UTC'})
    if r.returncode or r.stderr:
        print(f'{path.name}: exit {r.returncode} {r.stderr.decode()[-300:]}')
    path.with_suffix('.out').write_bytes(r.stdout)

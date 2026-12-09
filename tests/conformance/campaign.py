#!/usr/bin/env python3
"""Hold one shared slot for preflight and a large sweep; invoke through ptl-slot."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ap = argparse.ArgumentParser(description=__doc__)
ap.add_argument('--binary', type=Path, required=True)
ap.add_argument('--count', type=int, default=200000)
ap.add_argument('--seed', type=int, default=20261013)
a = ap.parse_args()
env = dict(os.environ, PTL_THREADS='1')
base = [sys.executable, str(HERE / 'run.py'), '--binary', str(a.binary), '--mode', 'sweep',
        '--seed', str(a.seed), '--jobs', '2', '--batch-size', '2048']
preflight = HERE / 'sweep-preflight.json'
subprocess.run(base + ['--count', '64', '--fault-count', '32', '--report', str(preflight)], env=env)
data = json.loads(preflight.read_text())
if data['invalid_programs'] or data['oracle_mismatches']:
    print('Preflight rejected generated source or a reference/spec expectation; campaign stopped.', flush=True)
    raise SystemExit(2)
result = subprocess.run(base + ['--count', str(a.count), '--fault-count', '0', '--report',
                               str(HERE / 'sweep-results.json')], env=env)
raise SystemExit(result.returncode)

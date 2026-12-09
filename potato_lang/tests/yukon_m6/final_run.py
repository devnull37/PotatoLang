#!/usr/bin/env python3
"""Run after the final release build; the caller must hold cargo-heavy.lock."""
import argparse
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent
p = argparse.ArgumentParser()
p.add_argument('--scratch', type=Path, required=True)
p.add_argument('--target', type=Path, required=True)
a = p.parse_args()

def run(name, command):
    print(name, flush=True)
    with (HERE / name).open('w') as log:
        subprocess.run(command, cwd=ROOT, stdout=log, stderr=subprocess.STDOUT,
                       check=True)

example = str(a.target / 'release/examples/m6_measure')
run('dispatch.txt', [example])
run('copy-step.txt', [example, '--step'])
run('copy-mlp.txt', [example, 'examples/ml/mlp.ptl'])
common = ['--before', str(a.scratch / 'potato-before'),
          '--after', str(a.scratch / 'potato-after')]
run('ml-results.log', [sys.executable, str(HERE / 'measure.py'), *common,
                       '--report', str(HERE / 'ml-results.json')])
run('mnist-results.log', [sys.executable, str(HERE / 'mnist_measure.py'), *common,
                          '--data', str(a.scratch / 'mnist'),
                          '--report', str(HERE / 'mnist-results.json')])
print('Final M6 measurements and parity checks passed.', flush=True)

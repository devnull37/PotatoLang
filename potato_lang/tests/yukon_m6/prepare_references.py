#!/usr/bin/env python3
"""Export the exact initial M8 inputs, labels and parameters for CPU references."""
import argparse
import os
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[3]
p = argparse.ArgumentParser()
p.add_argument('binary', type=Path)
p.add_argument('scratch', type=Path)
a = p.parse_args()
data = a.scratch / 'reference-data'
data.mkdir(parents=True, exist_ok=True)
fields = {
    'linear_regression': {'w': 'p.w', 'b': 'p.b'},
    'mlp': {k: f'p.{k}' for k in ('w1','b1','w2','b2')},
    'cnn': {k: f'p.{k}' for k in ('kernel','bias','w','b')},
    'char_bigram': {'table': 'table'},
    'kmeans': {'initial': 'initial'},
}
for name, parameters in fields.items():
    source = (ROOT / f'examples/ml/{name}.ptl').read_text().split('let initial_loss =')[0]
    tensors = dict(x='x', y='y', xt='xt', yt='yt')
    if name == 'kmeans': tensors = dict(x='x', xt='xt', yt='test_labels')
    tensors.update(parameters)
    for key, expression in tensors.items():
        source += f'save_npy("{data / (name + "-" + key + ".npy")}", {expression})\n'
    path = a.scratch / f'export-{name}.ptl'
    path.write_text(source)
    subprocess.run([str(a.binary), 'run', str(path), '--tier', 'vm'], cwd=ROOT,
                   env=dict(os.environ, PTL_THREADS='2'), check=True)
print(data)

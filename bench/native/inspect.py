#!/usr/bin/env python3
"""Save generated C and GCC vectorization decisions for manual inspection."""
import argparse
import hashlib
import json
import os
import subprocess
from pathlib import Path

p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--binary', type=Path, required=True)
p.add_argument('--scratch', type=Path, required=True)
p.add_argument('--output', type=Path, required=True)
p.add_argument('--cpu', type=int, default=6)
a = p.parse_args()
os.sched_setaffinity(0, {a.cpu})
a.output.mkdir(parents=True, exist_ok=True)
env = dict(os.environ, TMPDIR=str(a.scratch), PTL_THREADS='1')
flags = ['-std=gnu11', '-O3', '-march=native', '-ffp-contract=off',
         '-fno-fast-math', '-fno-math-errno']
report = {'compiler_sha256': hashlib.sha256(a.binary.read_bytes()).hexdigest(),
          'flags': flags, 'cpu': a.cpu, 'tasks': {}}
fixtures = Path(__file__).parent
for task in ['fib', 'nbody', 'spectral-norm', 'mandelbrot', 'binary-trees', 'points']:
    c = a.output / (task + '.c')
    diag = a.output / (task + '.vectorization.txt')
    subprocess.run([str(a.binary), 'bake', str(fixtures / (task + '.ptl')),
                    '--to', 'c', '-o', str(c)], env=env, check=True, capture_output=True)
    # GCC appends optimization remarks; remove previous-cohort output first.
    diag.unlink(missing_ok=True)
    subprocess.run(['gcc', *flags, '-fopt-info-vec-all=' + str(diag), '-c', str(c),
                    '-o', str(a.scratch / (task + '.vector.o'))],
                   env=env, check=True, capture_output=True)
    report['tasks'][task] = {'c_sha256': hashlib.sha256(c.read_bytes()).hexdigest(),
                            'report_sha256': hashlib.sha256(diag.read_bytes()).hexdigest()}
(a.output / 'manifest.json').write_text(json.dumps(report, indent=2) + '\n')

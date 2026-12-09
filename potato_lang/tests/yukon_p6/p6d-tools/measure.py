#!/usr/bin/env python3
"""Rotated perf_event_open samples: same frozen sources, CPU, and gcc flags.

Usage: measure.py SCRATCH RESULT.json LABEL=BIN[,LABEL=BIN...] [RUNS]
Optional PTL_P6D_TASKS restricts comma-separated tasks; each label has its own cache.
"""
import hashlib
import json
import math
import os
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'p6c-tools'))
import counters

scratch = Path(sys.argv[1]).resolve()
result = Path(sys.argv[2])
bins = dict(item.split('=', 1) for item in sys.argv[3].split(','))
for config in bins.values():
    binary, _, disable = config.partition('@')
    if disable and b'PTL_P6D_DISABLE' not in Path(binary).read_bytes():
        raise RuntimeError('Ablation binaries require p6d-tools/experiments.patch; production builds ignore these switches.')
hashes = {label: hashlib.sha256(Path(config.partition('@')[0]).read_bytes()).hexdigest()
          for label, config in bins.items()}
runs = int(sys.argv[4]) if len(sys.argv) > 4 else 7
assert runs >= 7
cpu = int(os.environ.get('PTL_P6D_CPU', '7'))
tasks = os.environ.get('PTL_P6D_TASKS',
    'fib,loop3m,nbody,spectral-norm,mandelbrot,points,probe-points,probe-sum_floats,probe-bounds,probe-inline').split(',')
env = dict(os.environ, TMPDIR=str(scratch), PTL_THREADS='1', PTL_JIT_THREADS='0',
           POTATO_NO_SLEEP='1', NO_COLOR='1')
rows = []
for task in tasks:
    source = scratch / 'sources' / task
    c = scratch / ('c-' + task)
    subprocess.run(['gcc', '-O2', '-ffp-contract=off', '-fno-math-errno',
                    str(source.with_suffix('.c')), '-lm', '-o', str(c)], check=True)
    configs = {'gcc': ([str(c)], env)}
    outputs = {}
    for label, config in bins.items():
        binary, _, disable = config.partition('@')
        e = dict(env, PTL_CODE_CACHE_DIR=str(scratch / ('cache-' + label)), PTL_P6D_DISABLE=disable.replace('+', ','))
        cmd = [str(Path(binary).resolve()), 'run', str(source.with_suffix('.ptl'))]
        configs[label] = (cmd, e)
    # Populate all artifacts before counting. Also reject failed runs and changed output.
    for label, (cmd, e) in configs.items():
        for _ in range(3 if label != 'gcc' else 1):
            p = subprocess.run(cmd, env=e, capture_output=True, text=True, check=True)
            if label in outputs:
                assert p.stdout == outputs[label], (task, label, 'unstable output')
            outputs[label] = p.stdout
    # C's float rendering can differ; PTL outputs must be byte-identical across builds.
    assert len({outputs[label] for label in bins}) == 1, (task, outputs)
    samples = {label: [] for label in configs}
    labels = list(configs)
    for round_ in range(runs):
        rotated = labels[round_ % len(labels):] + labels[:round_ % len(labels)]
        for label in rotated:
            cmd, e = configs[label]
            ins, cyc, ms = counters.run(cmd, e, cpu=cpu)
            samples[label].append(dict(instructions=ins, cycles=cyc, wall_ms=ms))
    best = {label: {metric: min(s[metric] for s in ss)
                    for metric in ['instructions', 'cycles', 'wall_ms']}
            for label, ss in samples.items()}
    ratios = {label: best[label]['cycles'] / best['gcc']['cycles'] for label in bins}
    row = dict(task=task, best=best, ratios=ratios, samples=samples, stdout=outputs,
               source_sha256={ext: hashlib.sha256(source.with_suffix(ext).read_bytes()).hexdigest()
                              for ext in ['.c', '.ptl']})
    rows.append(row)
    print(task, 'C', round(best['gcc']['cycles'] / 1e6, 2),
          ' '.join(f'{label} {ratios[label]:.3f}x {best[label]["instructions"]/1e6:.2f}M ins'
                   for label in bins), flush=True)
    result.write_text(json.dumps(dict(runs=runs, cpu=cpu, load=os.getloadavg(), binaries=bins,
                                     binary_sha256=hashes, rows=rows), indent=2) + '\n')
for group, selected in [('native', [r for r in rows if not r['task'].startswith('probe-')]),
                        ('probes', [r for r in rows if r['task'].startswith('probe-')])]:
    if selected:
        print(group, {label: math.exp(sum(math.log(r['ratios'][label]) for r in selected) / len(selected))
                      for label in bins}, flush=True)

#!/usr/bin/env python3
"""M6 follow-up: alternating baseline/optimized/PyTorch CPU, two threads.

Run with nice -n 10. Scratch must be supplied outside /tmp. MNIST retains the
original epoch timer. ML fixtures add only a timer after initial_loss and before
test declarations; training, evaluation, assertions and printed samples are timed.
Process times are also retained, but compared separately from internal timers.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent
NAMES = ['linear_regression', 'mlp', 'cnn', 'char_bigram', 'kmeans']


def torch_small(name, data):
    import torch
    import torch.nn.functional as F
    import numpy as np
    load = lambda n: torch.from_numpy(np.load(data / f'{name}-{n}.npy'))
    if name == 'linear_regression':
        x, y, xt, yt, w, b = [load(n) for n in ('x', 'y', 'xt', 'yt', 'w', 'b')]
        w = w.clone().requires_grad_(); b = b.clone().requires_grad_()
        optimizer = torch.optim.SGD([w, b], lr=0.15)
        tick = time.perf_counter()
        for _ in range(100):
            optimizer.zero_grad(set_to_none=True)
            loss = F.mse_loss(x @ w + b.reshape(1, 1), y)
            loss.backward(); optimizer.step()
        with torch.no_grad(): loss = float(F.mse_loss(xt @ w + b.reshape(1, 1), yt))
        seconds = time.perf_counter() - tick
        assert loss < 1e-8
        return seconds, loss
    x, xt, yt, c = [load(n) for n in ('x', 'xt', 'yt', 'initial')]
    tick = time.perf_counter()
    for _ in range(8):
        labels = ((x[:, None, :] - c[None, :, :]) ** 2).sum(2).argmin(1)
        centers = []
        for i in range(len(c)):
            members = x[labels == i]
            centers.append(members.mean(0) if len(members) else c[i])
        c = torch.stack(centers)
    distances = ((xt[:, None, :] - c[None, :, :]) ** 2).sum(2)
    loss = float(distances.min(1).values.mean())
    accuracy = float((distances.argmin(1) == yt).float().mean())
    seconds = time.perf_counter() - tick
    assert loss < 0.05 and accuracy >= 0.95
    return seconds, loss


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--before', type=Path, required=True)
    parser.add_argument('--after', type=Path, required=True)
    parser.add_argument('--scratch', type=Path, required=True)
    parser.add_argument('--report', type=Path, required=True)
    parser.add_argument('--mnist', action='store_true')
    a = parser.parse_args()
    env = dict(os.environ, PTL_THREADS='2', OMP_NUM_THREADS='2', OPENBLAS_NUM_THREADS='2',
               PTL_JIT_CACHE='0', PTL_JIT_THREADS='0', PYTHONDONTWRITEBYTECODE='1',
               TMPDIR=str(a.scratch))
    data = a.scratch / ('mnist' if a.mnist else 'reference-data')
    rows = []
    versions = None
    for name in (['mnist'] if a.mnist else NAMES):
        if a.mnist:
            fixture = HERE / 'mnist_epoch.ptl'
        else:
            source = (ROOT / f'examples/ml/{name}.ptl').read_text().split('\ntest "')[0]
            lines = source.splitlines()
            k = next(i for i, line in enumerate(lines) if line.startswith('let initial_loss ='))
            lines.insert(k+1, 'let m6b_started = time.perf_counter()')
            lines.append('print(f"training_seconds={time.perf_counter() - m6b_started:.9f}")')
            fixture = a.scratch / f'timed-{name}.ptl'
            fixture.write_text('\n'.join(lines)+'\n')
        samples = {key: {'raw_s': [], 'process_s': [], 'quality': []}
                   for key in ('before', 'after', 'torch')}
        expected = None
        for trial in range(7):
            order = ['before', 'after', 'torch']
            order = order[trial % 3:] + order[:trial % 3]
            for key in order:
                if key == 'torch':
                    # Isolate the engines: idle PyTorch workers cannot spin while
                    # a PTL sample runs. Imports/loading remain outside its timer.
                    tick = time.perf_counter()
                    r = subprocess.run([sys.executable, str(Path(__file__).resolve()),
                                        '--torch-case', name, str(data)], env=env,
                                       capture_output=True, text=True, timeout=180, check=True)
                    process = time.perf_counter() - tick
                    result = json.loads(r.stdout)
                    seconds, quality = result['seconds'], result['quality']
                    versions = result['versions']
                else:
                    binary = getattr(a, key)
                    tick = time.perf_counter()
                    r = subprocess.run([str(binary), 'run', str(fixture), '--tier', 'jit'],
                                       cwd=data if a.mnist else ROOT, env=env,
                                       capture_output=True, text=True, timeout=180)
                    process = time.perf_counter() - tick
                    assert r.returncode == 0, (name, key, r.stdout, r.stderr)
                    seconds = float(re.search(r'training_seconds=([0-9.]+)', r.stdout)[1])
                    quality = re.sub(r'training_seconds=[0-9.]+\n', '', r.stdout)
                    if expected is None: expected = quality
                    assert quality == expected, (name, key, quality, expected)
                samples[key]['raw_s'].append(seconds)
                samples[key]['process_s'].append(process)
                samples[key]['quality'].append(quality)
                print(name, trial, key, seconds, flush=True)
        for row in samples.values():
            row['best_s'] = min(row['raw_s']); row['median_s'] = statistics.median(row['raw_s'])
        rows.append({'example': name, 'engines': samples,
                     'ratio_best': samples['after']['best_s']/samples['torch']['best_s'],
                     'ratio_median': samples['after']['median_s']/samples['torch']['median_s'],
                     'source_sha256': hashlib.sha256(fixture.read_bytes()).hexdigest()})
    report = {'threads': 2, 'trials': 7, 'rows': rows, 'versions': versions, 'load': os.getloadavg(),
              'binaries': {key: hashlib.sha256(getattr(a, key).read_bytes()).hexdigest()
                           for key in ('before', 'after')},
              'inputs': {f.name: hashlib.sha256(f.read_bytes()).hexdigest() for f in data.glob('*.npy')}}
    a.report.write_text(json.dumps(report, indent=2)+'\n')


if __name__ == '__main__':
    if len(sys.argv) > 1 and sys.argv[1] == '--torch-case':
        # These references set intra-op threads=2 and inter-op threads=1.
        import references
        name, data = sys.argv[2], Path(sys.argv[3])
        if name == 'mnist': seconds, quality = references.mnist(data)
        elif name in ('linear_regression', 'kmeans'): seconds, quality = torch_small(name, data)
        else: seconds, quality = references.run(name, data)
        print(json.dumps({'seconds': seconds, 'quality': quality,
                          'versions': {'torch': references.torch.__version__, 'numpy': references.np.__version__}}))
    else:
        main()

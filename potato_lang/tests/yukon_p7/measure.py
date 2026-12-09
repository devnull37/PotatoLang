#!/usr/bin/env python3
"""Seven fresh-process observations; cold means empty code cache, not OS page cache."""
import argparse, hashlib, json, os, pathlib, re, shutil, statistics, subprocess, time

ROOT = pathlib.Path(__file__).resolve().parents[3]
SCRATCH = pathlib.Path(os.environ.get('CARGO_TARGET_DIR', '/root/.cache/ptl-targets/p7')) / 'scratch'

def compile_big():
    # Exactly 20,000 lines, 200 reachable functions; each does 96 checked updates.
    lines = []
    for k in range(200):
        lines += [f'fn f{k}(x: int) -> int', '    var n = x']
        lines += ['    n += 1'] * 96
        lines += [f'    return n + f{k+1}(0)' if k < 199 else '    return n', 'end']
    # Replace the last update with the driver outside its function: preserve 20k lines.
    lines[-4:] = ['    return n', 'end', 'print(f0(0))', '# compile_big driver']
    assert len(lines) == 20000
    path = SCRATCH / 'compile_big.ptl'
    path.write_text('\n'.join(lines) + '\n')
    return path

def duration(stderr, name):
    m = re.search(r'\b' + name + r': ([0-9.]+)(ns|µs|us|ms|s)', stderr)
    return float(m[1]) * {'ns': 1e-6, 'µs': 1e-3, 'us': 1e-3, 'ms': 1, 's': 1000}[m[2]] if m else None

def main():
    p = argparse.ArgumentParser()
    p.add_argument('--binary', required=True)
    p.add_argument('--label', required=True)
    p.add_argument('--out', required=True)
    args = p.parse_args()
    SCRATCH.mkdir(parents=True, exist_ok=True)
    fixtures = {n: ROOT / f'bench/perf/p5/{n}.ptl' for n in ('startup', 'fib', 'loop3m')}
    fixtures.update({n: ROOT / f'bench/perf/p6/{n}.ptl' for n in ('points', 'sum_floats', 'bounds', 'inline')})
    fixtures['compile_big'] = compile_big()
    base = dict(os.environ, PTL_THREADS='1', PTL_JIT_THREADS='1', PTL_JIT_CACHE='1',
                PTL_JIT_STATS='1', PYTHONDONTWRITEBYTECODE='1')
    result = {'schema': 'ptl.p7-measure/1', 'label': args.label, 'binary_sha256': hashlib.sha256(pathlib.Path(args.binary).read_bytes()).hexdigest(), 'load': os.getloadavg(), 'cpu': 7, 'runs': 7, 'benchmarks': {}}
    for name, path in fixtures.items():
        rows = {'cold': [], 'warm': []}
        expected = None
        for run in range(7):
            cache = SCRATCH / f'code-cache-{args.label}-{name}-{run}'
            shutil.rmtree(cache, ignore_errors=True)
            for phase in ('cold', 'warm'):
                env = dict(base, PTL_CODE_CACHE_DIR=str(cache))
                start = time.perf_counter_ns()
                # The harness itself runs at nice 10; children inherit it.
                r = subprocess.run(['taskset', '-c', '7', args.binary, 'run', str(path)], cwd=ROOT, env=env, capture_output=True, timeout=120)
                wall = (time.perf_counter_ns() - start) / 1e6
                assert r.returncode == 0, (name, r.stdout.decode(), r.stderr.decode())
                if expected is None: expected = r.stdout
                assert r.stdout == expected, (name, phase, 'output divergence')
                stderr = r.stderr.decode()
                rows[phase].append({'wall_ms': wall, 'jit_ms': duration(stderr, 'compile_time'), 'cache_load_ms': duration(stderr, 'cache_load_time'), 'background_ms': duration(stderr, 'background_time'), 'stats': stderr.strip()})
            shutil.rmtree(cache, ignore_errors=True)
        for phase in rows:
            samples = rows[phase]
            rows[phase] = {'samples': samples, 'best_ms': min(x['wall_ms'] for x in samples), 'median_ms': statistics.median(x['wall_ms'] for x in samples), 'jit_best_ms': min(x['jit_ms'] for x in samples if x['jit_ms'] is not None)}
        rows['stdout_sha256'] = hashlib.sha256(expected).hexdigest()
        result['benchmarks'][name] = rows
        print(name, {k: (round(v['best_ms'], 3), round(v['jit_best_ms'], 3)) for k,v in rows.items() if isinstance(v, dict)}, flush=True)
        pathlib.Path(args.out).write_text(json.dumps(result, indent=2) + '\n')

if __name__ == '__main__': main()

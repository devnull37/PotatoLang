#!/usr/bin/env python3
"""Run P5's source-level interpreter/VM/JIT differential generator (no cargo build).

The source generator is scripts/p5-fuzz.rs, included by Cargo example p5_fuzz.
Build that example with the same release features/profile as potato first.
All source checking and native compilation happens in process, one program at a
time; every case uses fresh source and tier state. This is not repeated execution
of a fixed IR template. The seed and exact failing source are printed on failure.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import time

p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--count', type=int, default=1_000_000)
p.add_argument('--seed', type=int, default=0x5035)
p.add_argument('--binary', type=Path, default=Path(os.environ.get('CARGO_TARGET_DIR', '/root/.cache/ptl-targets/p5')) / 'release/examples/p5_fuzz')
a = p.parse_args()
if a.count < 1:
    p.error('--count must be positive')
start = time.monotonic()
status = subprocess.call([str(a.binary), '--count', str(a.count), '--seed', str(a.seed)])
try:
    import resource
    peak = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
except ImportError:
    peak = None
print(json.dumps({'schema': 'ptl.p5-fuzz-resources/1', 'exit': status,
                  'wall_s': time.monotonic() - start, 'peak_rss_kb': peak}), flush=True)
raise SystemExit(status)

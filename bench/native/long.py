#!/usr/bin/env python3
"""Generate enlarged equivalents in scratch; keep the original startup-sensitive fixtures."""
import argparse
from pathlib import Path
p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--output',type=Path,required=True)
a=p.parse_args(); a.output.mkdir(parents=True,exist_ok=True)
d=Path(__file__).parent
# Sizes target >300 ms even at the earlier C minima. The runner records every
# C sample and rejects shorter samples when --min-c-ms=300 is supplied.
replacements={
    'fib':[('35','41')],
    'loop3m':[('3000000','120000000')],
    'nbody':[('20000','4800000')],
    'spectral-norm':[('300','2400')],
    'mandelbrot':[('400','2000')],
    'binary-trees':[('128','24000')],
    'list-sort':[('150000','6000000')],
    'points':[('10000000','1000000000')],
}
for task,changes in replacements.items():
    for ext in ('ptl','c','rs','py'):
        source=(d/(task+'.'+ext)).read_text()
        for old,new in changes: source=source.replace(old,new)
        (a.output/(task+'.'+ext)).write_text(source)

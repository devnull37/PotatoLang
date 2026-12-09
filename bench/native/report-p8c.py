#!/usr/bin/env python3
"""Print the P8c fair-set tables (runtime-input workloads) from the saved JSON cohorts.

usage: report-p8c.py [fair-long.json] [old-long.json]   (defaults under tests/yukon_p8/)
Each row: min and median ms for ptl, C, Rust (+ checked C/Rust peers where present), and ratios of
ptl to each, computed separately for the min of the samples and for the median.
"""
import json, statistics, sys
from pathlib import Path
d=Path(__file__).resolve().parents[2]/'potato_lang/tests/yukon_p8'
fair=Path(sys.argv[1]) if len(sys.argv)>1 else d/'p8c-fair-long.json'
old=Path(sys.argv[2]) if len(sys.argv)>2 else d/'p8c-long.json'
def table(path,title):
    r=json.loads(path.read_text()); out=[title,f'{"task":15}{"ptl":>10}{"C":>10}{"Rust":>10}{"C-chk":>10}{"Rs-chk":>10} | {"min p/C":>8}{"p/Rust":>8} | {"med p/C":>8}{"p/Rust":>8}   (ms; min of samples)']
    for t,row in r['tasks'].items():
        s=row['samples_ms'];mn={k:min(v) for k,v in s.items()};md={k:statistics.median(v) for k,v in s.items()}
        f=lambda k:f'{mn[k]:10.1f}' if k in mn else f'{"-":>10}'
        out.append(f'{t:15}{f("ptl")}{f("c")}{f("rust")}{f("c_checked")}{f("rust_checked")} | {mn["ptl"]/mn["c"]:8.2f}{mn["ptl"]/mn["rust"]:8.2f} | {md["ptl"]/md["c"]:8.2f}{md["ptl"]/md["rust"]:8.2f}')
    return '\n'.join(out)
print(table(fair,'Fair set, long sizes, N read at run time (stdin) by every language'))
if old.exists(): print(); print(table(old,'Old fixed-size set (constants in source), long sizes - for reference'))

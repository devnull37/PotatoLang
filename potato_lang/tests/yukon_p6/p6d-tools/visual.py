#!/usr/bin/env python3
"""Build the compact final before/after table from the production measurement JSON."""
import html
import json
import math
from pathlib import Path
import sys

data = json.loads(Path(sys.argv[1]).read_text())
groups = [('native', 'Native tasks'), ('probes', 'P6 probes')]
panels = []
for key, label in groups:
    rows = [r for r in data['rows'] if r['task'].startswith('probe-') == (key == 'probes')]
    cells = []
    for r in rows:
        name = r['task'].removeprefix('probe-')
        cells.append(f'<tr><td>{html.escape(name)}</td><td>{r["ratios"]["before"]:.2f}x</td><td>{r["ratios"]["after"]:.2f}x</td></tr>')
    geo = {label: math.exp(sum(math.log(r['ratios'][label]) for r in rows) / len(rows))
           for label in ['before', 'after']}
    cells.append(f'<tr class="total"><td>Geomean</td><td>{geo["before"]:.2f}x</td><td>{geo["after"]:.2f}x</td></tr>')
    panels.append(f'<section id="{key}" {"hidden" if key != "native" else ""}><table><thead><tr><th>Task</th><th>Before</th><th>After</th></tr></thead><tbody>{"".join(cells)}</tbody></table></section>')
page = '''<!doctype html><html><head><meta charset="utf-8"><style>
body{font-family:var(--font-sans,system-ui);color:var(--foreground);margin:0;font-size:14px}
nav{display:flex;gap:8px;margin-bottom:12px}button{font:inherit;background:transparent;color:var(--muted-foreground);border:1px solid var(--border);border-radius:6px;padding:6px 10px;cursor:pointer}button[aria-pressed=true]{color:var(--foreground);background:var(--secondary)}
table{width:100%;border-collapse:collapse;font-variant-numeric:tabular-nums}th,td{text-align:right;padding:9px 6px;border-bottom:1px solid var(--border)}th:first-child,td:first-child{text-align:left;padding-left:0}th{font-size:12px;color:var(--muted-foreground);font-weight:500}.total{font-weight:650}.note{font-size:12px;color:var(--muted-foreground);line-height:1.5;margin:12px 0 0}.gate{color:var(--warning-foreground,var(--foreground))}
</style></head><body><nav><button aria-pressed="true" data-tab="native">Native tasks</button><button aria-pressed="false" data-tab="probes">P6 probes</button></nav>''' + ''.join(panels) + '''<p class="note">User cycles / gcc -O2. Warm cache; rotated minimum of 7, CPU 7.<br>Native tasks use P6c's scaled sizes; probes include startup.<br><span class="gate">P6 gate ≤1.5x remains open.</span></p><script>
document.querySelectorAll('button').forEach(b=>b.onclick=()=>{document.querySelectorAll('button').forEach(x=>x.setAttribute('aria-pressed',String(x===b)));document.querySelectorAll('section').forEach(s=>s.hidden=s.id!==b.dataset.tab)});
console.log('table rows',document.querySelectorAll('tbody tr').length,'horizontal overflow',document.documentElement.scrollWidth>innerWidth);
</script></body></html>'''
Path(sys.argv[2]).write_text(page)

#!/usr/bin/env python3
"""E6 before/after tables from Phase B style JSONL logs (paired task-cluster bootstrap, seed 20261009).

usage: e6_report.py --before results/phaseB/test.jsonl --after results/e6/test.jsonl \
           [--fresh results/e6/fresh.jsonl] [--md out.md]
First try = attempt 1 of an episode (one-shot). Final = episode passes within 3 evaluations.
Pairing is by task (samples averaged within a task); `gap` is ptl minus Python on the same tasks.
"""
import argparse, json, random, statistics as st
from collections import defaultdict

DRAWS = 10000


def load(path):
    rows = [json.loads(l) for l in open(path) if l.strip()]
    ep = defaultdict(list)
    for r in rows:
        if r.get('failure') == 'model_error': continue
        ep[(r['model'], r['arm'], r['task'], r['sample'])].append(r)
    out = {}
    for k, rs in ep.items():
        rs.sort(key=lambda r: r['attempt'])
        first = rs[0]
        if first['attempt'] != 1: continue
        out[k] = dict(first=float(first['pass']), final=float(any(r['pass'] for r in rs[:3])),
                      codes=[c for c in first['codes']], failure=first['failure'])
    return out


def by_task(eps, model, arm, metric, tasks=None):
    d = defaultdict(list)
    for (m, a, t, s), v in eps.items():
        if m == model and a == arm and (tasks is None or t in tasks): d[t].append(v[metric])
    return {t: st.mean(v) for t, v in d.items()}


def boot(diffs):
    rng = random.Random(20261009)
    n = len(diffs)
    dist = sorted(sum(rng.choices(diffs, k=n)) / n for _ in range(DRAWS))
    return st.mean(diffs), dist[int(DRAWS * .025)], dist[int(DRAWS * .975)]


def paired(a, b):
    ts = sorted(a.keys() & b.keys())
    if len(ts) < 2: return None
    return boot([a[t] - b[t] for t in ts]) + (len(ts),)



def ci(p):
    if p is None: return 'n/a'
    return f'{100 * p[0]:+.1f} pp [{100 * p[1]:+.1f}, {100 * p[2]:+.1f}]'


def rate(d): return f'{100 * st.mean(d.values()):.1f}%' if d else 'n/a'


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--before'); ap.add_argument('--after'); ap.add_argument('--fresh')
    ap.add_argument('--models', nargs='+', default=['sonnet-5.5', 'gpt-6.1-sol'])
    ap.add_argument('--md')
    a = ap.parse_args()
    lines = []
    P = lines.append
    before = load(a.before) if a.before else {}
    after = load(a.after) if a.after else {}
    fresh = load(a.fresh) if a.fresh else {}
    if before and after:
        P('### Held-out set (30 tasks x 3 samples), S1 arm\n')
        P('| Model | Before first | After first | After - before (paired) | After final | Python first | After gap to Python | Gate (>=90 and gap <= 8) |')
        P('| --- | --- | --- | --- | --- | --- | --- | --- |')
        for m in a.models:
            b = by_task(before, m, 'S1', 'first'); n = by_task(after, m, 'S1', 'first')
            nf = by_task(after, m, 'S1', 'final'); py = by_task(before, m, 'P', 'first')
            gap = paired(n, py)
            ok = n and st.mean(n.values()) >= .9 and gap and gap[0] >= -.08
            P(f'| {m} | {rate(b)} | {rate(n)} | {ci(paired(n, b))} | {rate(nf)} | {rate(py)} | {ci(gap)} | {"PASS" if ok else "FAIL"} |')
        P('')
    if fresh:
        P('### Fresh clean set (15 tasks x 3 samples), never used for tuning\n')
        P('| Model | ptl S1 first | ptl S1 final | Python first | Gap to Python (paired) | Gate (>=90 and gap <= 8) |')
        P('| --- | --- | --- | --- | --- | --- |')
        for m in a.models:
            n = by_task(fresh, m, 'S1', 'first'); nf = by_task(fresh, m, 'S1', 'final'); py = by_task(fresh, m, 'P', 'first')
            gap = paired(n, py) if py else None
            ok = n and st.mean(n.values()) >= .9 and gap and gap[0] >= -.08
            P(f'| {m} | {rate(n)} | {rate(nf)} | {rate(py)} | {ci(gap)} | {"PASS" if ok else "FAIL"} |')
        P('')
    for name, eps in (('held-out after', after), ('fresh', fresh)):
        if not eps: continue
        P(f'First-draft failure causes, {name} (S1):\n')
        c = defaultdict(int)
        for (m, arm, t, s), v in eps.items():
            if arm == 'S1' and not v['first']: c[(m, v['failure'], tuple(v['codes'][:2]))] += 1
        P('| Model | Stage | Codes | Drafts |'); P('| --- | --- | --- | --- |')
        for (m, f, cs), n in sorted(c.items(), key=lambda x: -x[1]): P(f'| {m} | {f} | {", ".join(cs) or "-"} | {n} |')
        P('')
    text = '\n'.join(lines)
    print(text)
    if a.md: open(a.md, 'w').write(text + '\n')


if __name__ == '__main__':
    main()

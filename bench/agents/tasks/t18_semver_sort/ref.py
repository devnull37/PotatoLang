import sys
from functools import cmp_to_key
lines = sys.stdin.read().split("\n")
n = int(lines[0])
def parse(v):
    core, _, pre = v.partition("-")
    return [int(x) for x in core.split(".")], (pre.split(".") if pre else None)
def cmp_id(a, b):
    an, bn = a.isdigit(), b.isdigit()
    if an and bn:
        return (int(a) > int(b)) - (int(a) < int(b))
    if an != bn:
        return -1 if an else 1
    return (a > b) - (a < b)
def cmp(x, y):
    (cx, px), (cy, py) = parse(x), parse(y)
    if cx != cy:
        return -1 if cx < cy else 1
    if px is None or py is None:
        return (px is None) - (py is None)
    for a, b in zip(px, py):
        c = cmp_id(a, b)
        if c:
            return c
    return (len(px) > len(py)) - (len(px) < len(py))
vs = [l.strip() for l in lines[1:1 + n]]
for v in sorted(vs, key=cmp_to_key(cmp)):
    print(v)

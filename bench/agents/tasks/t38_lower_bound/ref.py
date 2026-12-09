import sys, bisect
d = sys.stdin.read().split()
n = int(d[0]); a = list(map(int, d[1:1 + n]))
q = int(d[1 + n]); out = []
for x in map(int, d[2 + n:2 + n + q]):
    lo = bisect.bisect_left(a, x); hi = bisect.bisect_right(a, x)
    out.append(f"{lo} {hi} {hi - lo}")
print("\n".join(out))

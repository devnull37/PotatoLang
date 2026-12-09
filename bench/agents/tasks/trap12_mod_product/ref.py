import sys
d = sys.stdin.read().split()
n, m = int(d[0]), int(d[1])
xs = [int(t) for t in d[2:2 + n]]
p = 1
s = 0
for a in xs:
    p = p * a % m
    s = (s + a * a) % m
print(p % m, s)

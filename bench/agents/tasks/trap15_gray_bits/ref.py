import sys
d = sys.stdin.read().split()
n = int(d[0])
for t in d[1:1 + n]:
    x = int(t)
    v, y = 0, x
    while y:
        v ^= y
        y >>= 1
    print(x ^ (x >> 1), bin(x).count("1"), x & -x, v)

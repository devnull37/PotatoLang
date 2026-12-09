import sys
d = sys.stdin.read().split()
n, k = int(d[0]), int(d[1])
a = d[2:2 + n]
if n:
    k %= n
    a = a[n - k:] + a[:n - k]
print(" ".join(a))

import sys
d = sys.stdin.read().split()
q = int(d[0])
for k in range(1, q + 1):
    n = int(d[k]); parts = []; p = 2
    while p * p <= n:
        if n % p == 0:
            e = 0
            while n % p == 0:
                n //= p; e += 1
            parts.append(str(p) if e == 1 else f"{p}^{e}")
        p += 1 if p == 2 else 2
    if n > 1:
        parts.append(str(n))
    print(" * ".join(parts))

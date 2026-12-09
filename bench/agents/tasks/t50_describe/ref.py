import sys, math
d = sys.stdin.read().split()
n = int(d[0]); a = sorted(map(int, d[1:1 + n]))
mean = sum(a) / n
med = a[n // 2] if n % 2 else (a[n // 2 - 1] + a[n // 2]) / 2
std = math.sqrt(sum((x - mean) ** 2 for x in a) / n)
cnt = {}
for x in a: cnt[x] = cnt.get(x, 0) + 1
mode = min(cnt, key=lambda x: (-cnt[x], x))
print(f"mean {mean:.4f}")
print(f"median {med:.4f}")
print(f"std {std:.4f}")
print(f"mode {mode}")
print(f"range {a[-1] - a[0]}")

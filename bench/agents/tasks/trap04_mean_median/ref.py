import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
for line in lines[1:1 + n]:
    xs = sorted(int(t) for t in line.split())
    k = len(xs)
    mean = sum(xs) / k
    med = xs[k // 2] if k % 2 else (xs[k // 2 - 1] + xs[k // 2]) / 2
    print(f"{mean:.2f} {med:.2f}")

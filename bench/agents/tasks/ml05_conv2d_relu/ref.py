import sys
d = sys.stdin.read().split()
h, w = int(d[0]), int(d[1])
img = [[int(t) for t in d[2 + r * w:2 + (r + 1) * w]] for r in range(h)]
p = 2 + h * w
k, s = int(d[p]), int(d[p + 1])
ker = [[int(t) for t in d[p + 2 + r * k:p + 2 + (r + 1) * k]] for r in range(k)]
total = 0
for r in range((h - k) // s + 1):
    row = []
    for c in range((w - k) // s + 1):
        v = sum(img[r * s + a][c * s + b] * ker[a][b] for a in range(k) for b in range(k))
        row.append(max(0, v))
    total += sum(row)
    print(" ".join(map(str, row)))
print("sum", total)

import sys
d = sys.stdin.read().split()
n, k = int(d[0]), int(d[1])
pts = [(float(d[2 + 2 * i]), float(d[3 + 2 * i])) for i in range(n)]
cen = [list(p) for p in pts[:k]]
assign = None; steps = 0
while steps < 100:
    new = []
    for x, y in pts:
        best = 0; bd = None
        for j, (cx, cy) in enumerate(cen):
            dd = (x - cx) ** 2 + (y - cy) ** 2
            if bd is None or dd < bd:
                bd = dd; best = j
        new.append(best)
    steps += 1
    if new == assign:
        break
    assign = new
    for j in range(k):
        mem = [pts[i] for i in range(n) if assign[i] == j]
        if mem:
            cen[j] = [sum(p[0] for p in mem) / len(mem), sum(p[1] for p in mem) / len(mem)]
print("steps", steps)
for j in range(k):
    print(f"{cen[j][0]:.3f} {cen[j][1]:.3f} {assign.count(j)}")

import sys
d = sys.stdin.read().split()
R, C = int(d[0]), int(d[1])
m = [[int(d[2 + i * C + j]) for j in range(C)] for i in range(R)]
for j in range(C):
    print(" ".join(str(m[i][j]) for i in range(R)))
print("rows: " + " ".join(str(sum(r)) for r in m))
print("cols: " + " ".join(str(sum(m[i][j] for i in range(R))) for j in range(C)))

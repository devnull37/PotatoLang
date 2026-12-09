import sys
d = list(map(int, sys.stdin.read().split()))
r1, c1 = d[0], d[1]; A = [d[2 + i * c1: 2 + (i + 1) * c1] for i in range(r1)]
p = 2 + r1 * c1
r2, c2 = d[p], d[p + 1]; B = [d[p + 2 + i * c2: p + 2 + (i + 1) * c2] for i in range(r2)]
if c1 != r2:
    print(f"ERROR shape ({r1},{c1}) @ ({r2},{c2})")
else:
    tot = 0
    for i in range(r1):
        row = [sum(A[i][k] * B[k][j] for k in range(c1)) for j in range(c2)]
        tot += sum(row)
        print(" ".join(map(str, row)))
    print("sum", tot)

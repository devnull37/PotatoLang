# 64x64 matrix scoring in pure CPython (lists, no NumPy).
n = 64
a = [[(i * n + j) * 0.001 for j in range(n)] for i in range(n)]
b = [[(i * n + j) * 0.002 for j in range(n)] for i in range(n)]
bt = list(zip(*b))
c = [[sum(x * y for x, y in zip(row, col)) for col in bt] for row in a]
peak = max(abs(v) for row in c for v in row)
c = [[v / peak for v in row] for row in c]
print(round(sum(v for row in c for v in row) / (n * n), 6))

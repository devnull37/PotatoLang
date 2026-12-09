import sys
d = sys.stdin.read().split()
n, m = int(d[0]), int(d[1])
def load(off, cnt):
    inv = {}
    for k in range(cnt):
        it, q = d[off + 2 * k], int(d[off + 2 * k + 1])
        inv[it] = inv.get(it, 0) + q
    return inv
A = load(2, n); B = load(2 + 2 * n, m)
diff = [it for it in sorted(set(A) | set(B)) if A.get(it, 0) != B.get(it, 0)]
if not diff:
    print("same")
for it in diff:
    print(f"{it}: {A.get(it, 0)} -> {B.get(it, 0)}")

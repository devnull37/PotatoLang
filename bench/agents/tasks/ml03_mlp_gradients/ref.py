import sys, math
d = sys.stdin.read().split()
p = 3
def take(k):
    global p
    out = [float(t) for t in d[p:p + k]]
    p += k
    return out
n, i, h = (int(t) for t in d[:3])
x = [take(i) for _ in range(n)]; y = take(n)
w1 = [take(h) for _ in range(i)]; b1 = take(h); w2 = take(h); b2 = take(1)[0]
dw1 = [[0.0] * h for _ in range(i)]; db1 = [0.0] * h; dw2 = [0.0] * h; db2 = 0.0; loss = 0.0
for r in range(n):
    hid = [math.tanh(sum(x[r][k] * w1[k][j] for k in range(i)) + b1[j]) for j in range(h)]
    pred = sum(hid[j] * w2[j] for j in range(h)) + b2
    e = pred - y[r]
    loss += e * e / n
    g = 2 * e / n
    db2 += g
    for j in range(h):
        dw2[j] += g * hid[j]
        gz = g * w2[j] * (1 - hid[j] ** 2)
        db1[j] += gz
        for k in range(i):
            dw1[k][j] += gz * x[r][k]
f = lambda v: f"{v:.4f}"
print("loss", f(loss))
print("dW1")
for row in dw1:
    print(" ".join(map(f, row)))
print("db1", " ".join(map(f, db1)))
print("dw2", " ".join(map(f, dw2)))
print("db2", f(db2))

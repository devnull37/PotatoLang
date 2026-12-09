import sys
d = sys.stdin.read().split()
p = 0
def take(k):
    global p
    out = [float(t) for t in d[p:p + k]]
    p += k
    return out
b, i, h, o = (int(t) for t in d[:4]); p = 4
w1 = [take(h) for _ in range(i)]; b1 = take(h)
w2 = [take(o) for _ in range(h)]; b2 = take(o)
for _ in range(b):
    x = take(i)
    hid = [max(0.0, sum(x[k] * w1[k][j] for k in range(i)) + b1[j]) for j in range(h)]
    lg = [sum(hid[k] * w2[k][j] for k in range(h)) + b2[j] for j in range(o)]
    m = max(range(o), key=lambda j: lg[j])
    print(m, f"{lg[m]:.4f}")

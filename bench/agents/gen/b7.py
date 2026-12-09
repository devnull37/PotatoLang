"""ML tasks, plain (category "ml", DESIGN-YUKON E3). Pure-stdlib Python references; a Yukon solution
is expected to use tensors. Float outputs use 4 decimals and a 1e-3 tolerance so that f32 tensor
code passes. The planted-bug mutation tasks are in b8.py."""
import math
import random
from fw import emit

R = random.Random(707)


def mat(r, c, lo=-1.0, hi=1.0, nd=3):
    return [[round(R.uniform(lo, hi), nd) for _ in range(c)] for _ in range(r)]


def fmt(m):
    return "\n".join(" ".join(str(v) for v in row) for row in m)


def vec(v):
    return " ".join(str(x) for x in v)


# ---------------------------------------------------------------- ml01
def mlp_case(b, i, h, o, kill=False, gap=1e-2):
    while True:
        w1, b1 = mat(i, h), [round(R.uniform(-0.5, 0.5), 3) for _ in range(h)]
        if kill:
            b1 = [-50.0] * h
        w2, b2 = mat(h, o), [round(R.uniform(-1, 1), 3) for _ in range(o)]
        x = mat(b, i, -2, 2)
        ok = True
        for row in x:
            hid = [max(0.0, sum(row[k] * w1[k][j] for k in range(i)) + b1[j]) for j in range(h)]
            lg = sorted((sum(hid[k] * w2[k][j] for k in range(h)) + b2[j] for j in range(o)), reverse=True)
            if o > 1 and lg[0] - lg[1] < gap:
                ok = False
        if ok:
            return f"{b} {i} {h} {o}\n{fmt(w1)}\n{vec(b1)}\n{fmt(w2)}\n{vec(b2)}\n{fmt(x)}\n"


emit("ml01_mlp_forward", "ml", """
# MLP forward pass

Run a two-layer perceptron on a batch of inputs:

```
hidden = relu(x @ W1 + b1)        relu(v) = max(v, 0) per element
logits = hidden @ W2 + b2
```

x is one input row (In values), W1 is In x H, b1 has H values, W2 is H x Out, b2 has Out values.

## Input
- Line 1: B In H Out.
- Next In lines: the rows of W1 (H numbers each). Next line: b1.
- Next H lines: the rows of W2 (Out numbers each). Next line: b2.
- Next B lines: the inputs (In numbers each).

## Output
B lines `k v`: k is the index (from 0) of the largest logit of that input, v is that logit with
4 digits after the decimal point. (The largest logit is always at least 0.01 above the others;
values within 1e-3 are accepted.)

## Example
Input:
```
2 2 2 2
1 0
0 1
0 0
1 -1
0 2
0 0.5
1 2
-1 3
```
Output:
```
1 3.5000
1 6.5000
```
""", r"""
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
""", [
    ("2 2 2 2\n1 0\n0 1\n0 0\n1 -1\n0 2\n0 0.5\n1 2\n-1 3\n", "1 3.5000\n1 6.5000\n"),
    (mlp_case(1, 1, 1, 1), None),
    (mlp_case(6, 4, 5, 3), None),
    (mlp_case(3, 3, 4, 4, kill=True), None),
    (mlp_case(12, 8, 16, 10), None),
], compare="float", tol=1e-3)

# ---------------------------------------------------------------- ml02
def logreg_case(n, f, lr, e):
    true_w = [R.uniform(-2, 2) for _ in range(f)]
    rows = []
    for _ in range(n):
        x = [round(R.uniform(-2, 2), 2) for _ in range(f)]
        z = sum(a * b for a, b in zip(x, true_w)) + R.gauss(0, 0.5)
        rows.append(x + [1 if z > 0 else 0])
    return f"{n} {f} {lr} {e}\n" + "\n".join(" ".join(str(v) for v in r) for r in rows) + "\n"


emit("ml02_logreg_train", "ml", """
# Logistic regression training

Train a logistic regression model with full-batch gradient descent, using exactly this algorithm
(64-bit floating point is fine):

```
w = [0] * F, b = 0
repeat E times:
    z_i = w . x_i + b,  p_i = 1 / (1 + exp(-z_i))
    gw = (1/N) * sum_i (p_i - y_i) * x_i        (a vector of F values)
    gb = (1/N) * sum_i (p_i - y_i)
    w = w - LR * gw,  b = b - LR * gb          (both use the values from before the step)
loss = (1/N) * sum_i ( log(1 + exp(z_i)) - y_i * z_i )   with the final w and b
```

## Input
- Line 1: N F LR E (N >= 1, F >= 1, E >= 0).
- Next N lines: F feature values, then the label y (0 or 1).

## Output
Three lines: `w` followed by the F weights, `b <value>`, `loss <value>`; every value with 4 digits
after the decimal point (values within 1e-3 are accepted).

## Example
Input:
```
2 1 0.5 1
1 1
-1 0
```
Output:
```
w 0.2500
b 0.0000
loss 0.5759
```
""", r"""
import sys, math
d = sys.stdin.read().split()
n, f, lr, e = int(d[0]), int(d[1]), float(d[2]), int(d[3])
rows = [[float(t) for t in d[4 + r * (f + 1):4 + (r + 1) * (f + 1)]] for r in range(n)]
xs = [r[:f] for r in rows]; ys = [r[f] for r in rows]
def sig(z):
    return 1 / (1 + math.exp(-z)) if z >= 0 else math.exp(z) / (1 + math.exp(z))
def softplus(z):
    return max(z, 0.0) + math.log1p(math.exp(-abs(z)))
w = [0.0] * f; b = 0.0
for _ in range(e):
    gw = [0.0] * f; gb = 0.0
    for x, y in zip(xs, ys):
        r = sig(sum(a * c for a, c in zip(w, x)) + b) - y
        for j in range(f):
            gw[j] += r * x[j]
        gb += r
    w = [w[j] - lr * gw[j] / n for j in range(f)]
    b -= lr * gb / n
loss = sum(softplus(z) - y * z for z, y in ((sum(a * c for a, c in zip(w, x)) + b, y) for x, y in zip(xs, ys))) / n
print("w " + " ".join(f"{v:.4f}" for v in w))
print(f"b {b:.4f}")
print(f"loss {loss:.4f}")
""", [
    ("2 1 0.5 1\n1 1\n-1 0\n", "w 0.2500\nb 0.0000\nloss 0.5759\n"),
    ("1 2 0.1 0\n1 2 1\n", "w 0.0000 0.0000\nb 0.0000\nloss 0.6931\n"),
    (logreg_case(20, 3, 0.5, 100), None),
    (logreg_case(50, 5, 0.1, 300), None),
    (logreg_case(8, 2, 2.0, 50), None),
], compare="float", tol=1e-3)

# ---------------------------------------------------------------- ml03
def bp_case(n, i, h):
    x, y = mat(n, i), [round(R.uniform(-1, 1), 3) for _ in range(n)]
    w1, b1 = mat(i, h), [round(R.uniform(-0.5, 0.5), 3) for _ in range(h)]
    w2, b2 = [round(R.uniform(-1, 1), 3) for _ in range(h)], round(R.uniform(-0.5, 0.5), 3)
    return f"{n} {i} {h}\n{fmt(x)}\n{vec(y)}\n{fmt(w1)}\n{vec(b1)}\n{vec(w2)}\n{b2}\n"


emit("ml03_mlp_gradients", "ml", """
# Gradients of a small network

A network maps an input row x (In values) to one number:

```
h = tanh(x @ W1 + b1)      (H values; W1 is In x H, b1 has H values)
pred = h . w2 + b2         (w2 has H values, b2 is a number)
loss = (1/N) * sum over the N rows of (pred - y)^2
```

Print the loss and its gradients with respect to W1, b1, w2 and b2.

## Input
- Line 1: N In H.
- Next N lines: the inputs (In numbers each). Next line: the N targets y.
- Next In lines: the rows of W1 (H numbers each). Next line: b1. Next line: w2. Next line: b2.

## Output
- `loss <value>`
- `dW1`, then In lines with H numbers each.
- `db1` followed by H numbers, `dw2` followed by H numbers, `db2 <value>`.

Every number with 4 digits after the decimal point (values within 1e-3 are accepted).

## Example
Input:
```
1 1 1
1
1
1
0
1
0
```
Output:
```
loss 0.0568
dW1
-0.2003
db1 -0.2003
dw2 -0.3631
db2 -0.4768
```
""", r"""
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
""", [
    ("1 1 1\n1\n1\n1\n0\n1\n0\n", "loss 0.0568\ndW1\n-0.2003\ndb1 -0.2003\ndw2 -0.3631\ndb2 -0.4768\n"),
    (bp_case(4, 2, 3), None),
    (bp_case(10, 5, 4), None),
    (bp_case(1, 3, 1), None),
    (bp_case(16, 3, 8), None),
], compare="float", tol=1e-3)

# ---------------------------------------------------------------- ml04
emit("ml04_layer_norm", "ml", """
# Layer normalization

Normalize every row of a B x D matrix over its D values, then scale and shift:

```
mean = (1/D) * sum_j x_j,   var = (1/D) * sum_j (x_j - mean)^2
y_j = (x_j - mean) / sqrt(var + eps) * gamma_j + beta_j
```

## Input
- Line 1: B D eps.
- Line 2: gamma (D numbers). Line 3: beta (D numbers).
- Next B lines: the rows (D numbers each).

## Output
B lines with D numbers each, 4 digits after the decimal point (values within 1e-3 are accepted).

## Example
Input:
```
2 2 0
1 1
0 0
1 3
5 5
```
Output:
```
-1.0000 1.0000
0.0000 0.0000
```
""", r"""
import sys, math
d = sys.stdin.read().split()
b, dd, eps = int(d[0]), int(d[1]), float(d[2])
v = [float(t) for t in d[3:]]
gamma, beta = v[:dd], v[dd:2 * dd]
for r in range(b):
    x = v[2 * dd + r * dd:2 * dd + (r + 1) * dd]
    m = sum(x) / dd
    var = sum((t - m) ** 2 for t in x) / dd
    s = math.sqrt(var + eps)
    print(" ".join(f"{(t - m) / s * g + be:.4f}" if s > 0 else f"{be:.4f}" for t, g, be in zip(x, gamma, beta)))
""", [
    ("2 2 0\n1 1\n0 0\n1 3\n5 5\n", "-1.0000 1.0000\n0.0000 0.0000\n"),
    ("1 1 0.00001\n2\n0.5\n7\n", "0.5000\n"),
    ("3 4 0.00001\n" + vec([round(R.uniform(0.5, 2), 3) for _ in range(4)]) + "\n"
     + vec([round(R.uniform(-1, 1), 3) for _ in range(4)]) + "\n" + fmt(mat(3, 4, -10, 10)) + "\n", None),
    ("5 16 0.001\n" + vec([round(R.uniform(0.5, 2), 3) for _ in range(16)]) + "\n"
     + vec([round(R.uniform(-1, 1), 3) for _ in range(16)]) + "\n" + fmt(mat(5, 16, -3, 3)) + "\n", None),
    ("2 3 0.00001\n1 2 3\n0 0 1\n4 4 4\n-1 0 1\n", None),
], compare="float", tol=1e-3)

# ---------------------------------------------------------------- ml05
def conv_case(h, w, k, s):
    img = [[R.randint(-5, 9) for _ in range(w)] for _ in range(h)]
    ker = [[R.randint(-2, 2) for _ in range(k)] for _ in range(k)]
    return f"{h} {w}\n{fmt(img)}\n{k} {s}\n{fmt(ker)}\n"


emit("ml05_conv2d_relu", "ml", """
# Convolution and ReLU

Slide a K x K kernel over an H x W image with stride S, without padding ("valid"), and apply ReLU:

```
out[r][c] = max(0, sum over a, b in 0..K-1 of img[r*S + a][c*S + b] * ker[a][b])
```

for r in 0 .. (H-K)//S and c in 0 .. (W-K)//S. (No kernel flip: this is the cross-correlation that
deep-learning libraries call convolution.)

## Input
- Line 1: H W. Next H lines: the image (W integers each).
- Next line: K S (1 <= K <= min(H, W), S >= 1). Next K lines: the kernel (K integers each).

## Output
The output rows (integers separated by spaces), then a last line `sum <total of all outputs>`.

## Example
Input:
```
3 3
1 2 3
4 5 6
7 8 9
2 1
1 0
0 -1
```
Output:
```
0 0
0 0
sum 0
```
""", r"""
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
""", [
    ("3 3\n1 2 3\n4 5 6\n7 8 9\n2 1\n1 0\n0 -1\n", "0 0\n0 0\nsum 0\n"),
    ("3 3\n1 2 3\n4 5 6\n7 8 9\n2 1\n-1 0\n0 1\n", "4 4\n4 4\nsum 16\n"),
    ("2 2\n1 2\n3 4\n2 5\n1 1\n1 1\n", "10\nsum 10\n"),
    (conv_case(6, 7, 3, 2), None),
    (conv_case(10, 10, 3, 1), None),
    (conv_case(5, 9, 1, 3), None),
])

# ---------------------------------------------------------------- ml06
def attn_case(t, dk):
    return f"{t} {dk}\n{fmt(mat(t, dk, -2, 2))}\n{fmt(mat(t, dk, -2, 2))}\n{fmt(mat(t, dk, -2, 2))}\n"


emit("ml06_causal_attention", "ml", """
# Causal self-attention

Compute single-head causal scaled dot-product attention. Q, K and V are T x D matrices (one row per
position):

```
score[i][j] = (Q[i] . K[j]) / sqrt(D)        for j <= i;  positions j > i are masked out
P[i] = softmax over j <= i of score[i][j]
out[i] = sum over j <= i of P[i][j] * V[j]
```

## Input
- Line 1: T D.
- Next T lines: Q. Next T lines: K. Next T lines: V (D numbers each).

## Output
T lines with D numbers each (the rows of out), 4 digits after the decimal point (values within
1e-3 are accepted).

## Example
Input:
```
2 1
1
1
0
2
1
3
```
Output:
```
1.0000
2.7616
```
""", r"""
import sys, math
d = sys.stdin.read().split()
t, dk = int(d[0]), int(d[1])
v = [float(x) for x in d[2:]]
rows = [v[r * dk:(r + 1) * dk] for r in range(3 * t)]
q, k, vv = rows[:t], rows[t:2 * t], rows[2 * t:]
for i in range(t):
    s = [sum(a * b for a, b in zip(q[i], k[j])) / math.sqrt(dk) for j in range(i + 1)]
    m = max(s)
    e = [math.exp(x - m) for x in s]
    z = sum(e)
    print(" ".join(f"{sum(e[j] / z * vv[j][c] for j in range(i + 1)):.4f}" for c in range(dk)))
""", [
    ("2 1\n1\n1\n0\n2\n1\n3\n", "1.0000\n2.7616\n"),
    ("1 3\n1 2 3\n4 5 6\n7 8 9\n", "7.0000 8.0000 9.0000\n"),
    (attn_case(4, 2), None),
    (attn_case(8, 4), None),
    (attn_case(6, 8), None),
], compare="float", tol=1e-3)

# ---------------------------------------------------------------- ml07
def adam_case(n, f, lr, e):
    w = [R.uniform(-2, 2) for _ in range(f)]
    rows = []
    for _ in range(n):
        x = [round(R.uniform(-1, 1), 2) for _ in range(f)]
        rows.append(x + [round(sum(a * b for a, b in zip(x, w)) + R.gauss(0, 0.1), 3)])
    return f"{n} {f} {lr} {e}\n" + fmt(rows) + "\n"


emit("ml07_adam_least_squares", "ml", """
# Adam on least squares

Fit y = X w (no bias) by minimizing L(w) = (1/N) * sum_i (x_i . w - y_i)^2 with the Adam optimizer,
using exactly these steps (beta1 = 0.9, beta2 = 0.999, eps = 1e-8):

```
w = [0] * F, m = [0] * F, v = [0] * F
for t = 1 .. E:
    g = gradient of L at w = (2/N) * sum_i (x_i . w - y_i) * x_i
    m = beta1 * m + (1 - beta1) * g
    v = beta2 * v + (1 - beta2) * g * g          (per element)
    mhat = m / (1 - beta1^t),  vhat = v / (1 - beta2^t)
    w = w - LR * mhat / (sqrt(vhat) + eps)
```

## Input
- Line 1: N F LR E.
- Next N lines: F feature values, then y.

## Output
Two lines: `w` followed by the F weights, then `loss <L at the final w>`; 4 digits after the decimal
point (values within 1e-3 are accepted).

## Example
Input:
```
1 1 0.1 1
1 2
```
Output:
```
w 0.1000
loss 3.6100
```
""", r"""
import sys, math
d = sys.stdin.read().split()
n, f, lr, e = int(d[0]), int(d[1]), float(d[2]), int(d[3])
rows = [[float(t) for t in d[4 + r * (f + 1):4 + (r + 1) * (f + 1)]] for r in range(n)]
xs = [r[:f] for r in rows]; ys = [r[f] for r in rows]
w = [0.0] * f; m = [0.0] * f; v = [0.0] * f
b1, b2, eps = 0.9, 0.999, 1e-8
for t in range(1, e + 1):
    g = [0.0] * f
    for x, y in zip(xs, ys):
        r = sum(a * b for a, b in zip(x, w)) - y
        for j in range(f):
            g[j] += 2 * r * x[j] / n
    for j in range(f):
        m[j] = b1 * m[j] + (1 - b1) * g[j]
        v[j] = b2 * v[j] + (1 - b2) * g[j] * g[j]
        mh = m[j] / (1 - b1 ** t); vh = v[j] / (1 - b2 ** t)
        w[j] -= lr * mh / (math.sqrt(vh) + eps)
loss = sum((sum(a * b for a, b in zip(x, w)) - y) ** 2 for x, y in zip(xs, ys)) / n
print("w " + " ".join(f"{x:.4f}" for x in w))
print(f"loss {loss:.4f}")
""", [
    ("1 1 0.1 1\n1 2\n", "w 0.1000\nloss 3.6100\n"),
    ("2 2 0.05 0\n1 0 1\n0 1 1\n", "w 0.0000 0.0000\nloss 1.0000\n"),
    (adam_case(20, 3, 0.05, 200), None),
    (adam_case(40, 6, 0.01, 500), None),
    (adam_case(5, 2, 0.5, 30), None),
], compare="float", tol=1e-3)

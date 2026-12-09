"""ML planted-bug mutation tasks (category "ml", tag "mutation", DESIGN-YUKON E3, ML §6, F9 accept list).

Each task is an ordinary stdin/stdout task (ref.py, hidden tests) plus four programs:
  mutant.ptl / fixed.ptl     Yukon draft with the planted bug / the correct version (shape-annotated,
                             so the checker can see the bug). Not runnable until M3/F9 land.
  mutant_np.py / fixed_np.py NumPy version of the same bug / fix. check_mutants.py runs them
                             (needs a Python with NumPy) and checks: fixed passes every test, the
                             mutant fails at least one, and the outcome matches task.json.
task.json "mutation":
  kind, bug          what was planted
  yukon, codes       expected Yukon outcome: "static" (check reports codes) or "runtime" (fault)
  numpy              observed NumPy outcome per test: "pass" | "silent" (exit 0, wrong output) |
                     "crash" (non-zero exit)
"""
import random
from fw import emit

R = random.Random(808)


def mat(r, c, lo=-1.0, hi=1.0, nd=3):
    return [[round(R.uniform(lo, hi), nd) for _ in range(c)] for _ in range(r)]


def fmt(m):
    return "\n".join(" ".join(str(v) for v in row) for row in m)


def vec(v):
    return " ".join(str(x) for x in v)


def mutation(kind, bug, yukon, codes, numpy, note=""):
    d = {"kind": kind, "bug": bug, "yukon": yukon, "codes": codes, "numpy": numpy,
         "files": {"mutant": "mutant.ptl", "fixed": "fixed.ptl", "mutant_py": "mutant_np.py",
                   "fixed_py": "fixed_np.py"}}
    if note:
        d["note"] = note
    return {"mutation": d}


FLOAT_NOTE = "4 digits after the decimal point (values within 1e-3 are accepted)"

# ---------------------------------------------------------------- mut01


def lin_case(b, i, o):
    return f"{b} {i} {o}\n{fmt(mat(o, i))}\n{vec([round(R.uniform(-1, 1), 3) for _ in range(o)])}\n{fmt(mat(b, i, -2, 2))}\n"


NP_READ01 = r"""
import sys
import numpy as np
lines = sys.stdin.read().split("\n")
nb, n_in, n_out = map(int, lines[0].split())
w = np.array([[float(t) for t in lines[1 + r].split()] for r in range(n_out)])
b = np.array([float(t) for t in lines[1 + n_out].split()])
x = np.array([[float(t) for t in lines[2 + n_out + r].split()] for r in range(nb)])
"""
PTL01 = """
# Linear layer; the weights come in PyTorch layout (Out, In).
fn linear(x: tensor[f64, (B, In)], w: tensor[f64, (Out, In)], b: tensor[f64, (Out)]) -> tensor[f64, (B, Out)]
    return {expr}
end

fn floats(line: str) -> list[float]
    return [float(t) for t in line.split()]
end

let lines = read_lines()
let head = [int(t) for t in lines[0].split()]
let nb = head[0]
let n_out = head[2]
let w = tensor([floats(lines[1 + r]) for r in range(n_out)], dtype=f64)
let b = tensor(floats(lines[1 + n_out]), dtype=f64)
let x = tensor([floats(lines[2 + n_out + r]) for r in range(nb)], dtype=f64)
let y = linear(x, w, b)
for i in range(nb)
    print(" ".join(f"{{float(y[i, j]):.4f}}" for j in range(n_out)))
end
"""

emit("mut01_linear_layout", "ml", f"""
# Linear layer (PyTorch weight layout)

Apply a linear layer y = x W^T + b to a batch. The weight matrix W is stored the PyTorch way:
one row per output (Out rows), each row with In values. So

```
y[r][o] = sum over k of x[r][k] * W[o][k]  +  b[o]
```

## Input
- Line 1: B In Out.
- Next Out lines: the rows of W (In numbers each). Next line: b (Out numbers).
- Next B lines: the inputs (In numbers each).

## Output
B lines with Out numbers each, {FLOAT_NOTE}.

## Example
Input:
```
1 2 3
1 0
0 1
1 1
0 0 1
2 3
```
Output:
```
2.0000 3.0000 6.0000
```
""", r"""
import sys
d = sys.stdin.read().split()
nb, ni, no = int(d[0]), int(d[1]), int(d[2])
v = [float(t) for t in d[3:]]
w = [v[o * ni:(o + 1) * ni] for o in range(no)]
b = v[no * ni:no * ni + no]
p = no * ni + no
for r in range(nb):
    x = v[p + r * ni:p + (r + 1) * ni]
    print(" ".join(f"{sum(a * c for a, c in zip(x, w[o])) + b[o]:.4f}" for o in range(no)))
""", [
    ("1 2 3\n1 0\n0 1\n1 1\n0 0 1\n2 3\n", "2.0000 3.0000 6.0000\n"),
    (lin_case(4, 3, 3), None),
    (lin_case(5, 4, 2), None),
    (lin_case(1, 1, 1), None),
    (lin_case(8, 6, 6), None),
], compare="float", tol=1e-3, tags=["mutation"], extra=mutation(
    "transposed weight", "`x @ w` with w stored as (Out, In); the fix is `x @ w.T`",
    "static", ["X401"], ["crash", "silent", "crash", "pass", "silent"],
    "NumPy crashes only when In != Out; with In == Out (> 1) the result is silently wrong. Yukon must "
    "report X401 from the annotations (In and Out are different dim names) at any size"),
    files={
        "mutant.ptl": PTL01.format(expr="x @ w + b"),
        "fixed.ptl": PTL01.format(expr="x @ w.T + b"),
        "mutant_np.py": NP_READ01 + 'y = x @ w + b\nfor row in y:\n    print(" ".join(f"{v:.4f}" for v in row))\n',
        "fixed_np.py": NP_READ01 + 'y = x @ w.T + b\nfor row in y:\n    print(" ".join(f"{v:.4f}" for v in row))\n',
    })

# ---------------------------------------------------------------- mut02


def reg_case(n, f):
    w = [round(R.uniform(-2, 2), 3) for _ in range(f)]
    rows = [[round(R.uniform(-2, 2), 2) for _ in range(f)] + [round(R.uniform(-3, 3), 2)] for _ in range(n)]
    return f"{n} {f}\n" + "\n".join(map(str, w)) + f"\n{round(R.uniform(-1, 1), 3)}\n{fmt(rows)}\n"


NP_READ02 = r"""
import sys
import numpy as np
lines = sys.stdin.read().split("\n")
n, f = map(int, lines[0].split())
w = np.array([[float(lines[1 + k])] for k in range(f)])     # one weight per line: (F, 1)
bias = float(lines[1 + f])
data = np.array([[float(t) for t in lines[2 + f + r].split()] for r in range(n)])
x, y = data[:, :f], data[:, f]
"""
PTL02 = """
fn errors(x: tensor[f64, (N, F)], w: tensor[f64, (F, 1)], bias: float, y: tensor[f64, (N)]) -> tensor[f64, (N)]
    let pred = x @ w + bias
    return {expr}
end

let lines = read_lines()
let head = [int(t) for t in lines[0].split()]
let n = head[0]
let f = head[1]
let w = tensor([[float(lines[1 + k])] for k in range(f)], dtype=f64)
let bias = float(lines[1 + f])
let data = tensor([[float(t) for t in lines[2 + f + r].split()] for r in range(n)], dtype=f64)
let err = errors(data[:, 0:f], w, bias, data[:, f])
print(f"mse {{float(mean(err ** 2)):.4f}}")
print(f"mae {{float(mean(abs(err))):.4f}}")
"""
NP_OUT02 = 'print(f"mse {np.mean(err ** 2):.4f}")\nprint(f"mae {np.mean(np.abs(err)):.4f}")\n'

emit("mut02_regression_loss", "ml", f"""
# Regression errors

A linear model predicts pred_i = x_i . w + bias. Print the mean squared error and the mean absolute
error of the predictions against the targets.

## Input
- Line 1: N F.
- Next F lines: one weight each.
- Next line: the bias.
- Next N lines: F feature values, then the target y.

## Output
`mse <value>` and `mae <value>`, {FLOAT_NOTE}.

## Example
Input:
```
2 1
2
0.5
1 3
0 0
```
Output:
```
mse 0.2500
mae 0.5000
```
""", r"""
import sys
d = sys.stdin.read().split()
n, f = int(d[0]), int(d[1])
w = [float(t) for t in d[2:2 + f]]
bias = float(d[2 + f])
v = [float(t) for t in d[3 + f:]]
errs = []
for r in range(n):
    row = v[r * (f + 1):(r + 1) * (f + 1)]
    errs.append(sum(a * c for a, c in zip(row[:f], w)) + bias - row[f])
print(f"mse {sum(e * e for e in errs) / n:.4f}")
print(f"mae {sum(abs(e) for e in errs) / n:.4f}")
""", [
    ("2 1\n2\n0.5\n1 3\n0 0\n", "mse 0.2500\nmae 0.5000\n"),
    (reg_case(5, 2), None),
    (reg_case(20, 4), None),
    (reg_case(3, 3), None),
    ("1 1\n1\n0\n2 5\n", "mse 9.0000\nmae 3.0000\n"),
], compare="float", tol=1e-3, tags=["mutation"], extra=mutation(
    "(B, 1) vs (B) loss", "`pred - y` with pred (N, 1) from a column weight and y (N); the fix is "
    "`pred[:, 0] - y`", "static", ["X402"], ["silent", "silent", "silent", "silent", "pass"],
    "NumPy broadcasts to (N, N) and prints a wrong loss (N = 1 is the only case that passes); "
    "without annotations Yukon must still refuse at runtime with X402"),
    files={
        "mutant.ptl": PTL02.format(expr="pred - y"),
        "fixed.ptl": PTL02.format(expr="pred[:, 0] - y"),
        "mutant_np.py": NP_READ02 + "err = x @ w + bias - y\n" + NP_OUT02,
        "fixed_np.py": NP_READ02 + "err = (x @ w)[:, 0] + bias - y\n" + NP_OUT02,
    })

# ---------------------------------------------------------------- mut03


def score_case(n, f, gap=1e-2):
    while True:
        x, w = mat(n, f, -2, 2), [round(R.uniform(-1, 1), 3) for _ in range(f)]
        o = [round(R.uniform(-1, 1), 3) for _ in range(n)]
        s = sorted((sum(a * b for a, b in zip(x[i], w)) + o[i] for i in range(n)), reverse=True)
        if n == 1 or s[0] - s[1] >= gap:
            return f"{n} {f}\n{fmt(x)}\n{vec(w)}\n" + "\n".join(map(str, o)) + "\n"


NP_READ03 = r"""
import sys
import numpy as np
lines = sys.stdin.read().split("\n")
n, f = map(int, lines[0].split())

def matrix(start, count):
    return np.array([[float(t) for t in lines[start + r].split()] for r in range(count)])

x = matrix(1, n)
w = np.array([float(t) for t in lines[1 + n].split()])
o = matrix(2 + n, n)                     # one offset per line: (N, 1)
"""
NP_OUT03 = ('k = int(np.argmax(s))\nprint("best", k)\nprint(f"top {s.flat[k]:.4f}")\n'
            'print(f"total {np.sum(s):.4f}")\n')
PTL03 = """
fn scores(x: tensor[f64, (N, F)], w: tensor[f64, (F)], o: tensor[f64, (N, 1)]) -> tensor[f64, (N)]
    return {expr}
end

fn matrix(lines: list[str], start: int, count: int) -> tensor
    return tensor([[float(t) for t in lines[start + r].split()] for r in range(count)], dtype=f64)
end

let lines = read_lines()
let head = [int(t) for t in lines[0].split()]
let n = head[0]
let x = matrix(lines, 1, n)
let w = tensor([float(t) for t in lines[1 + n].split()], dtype=f64)
let s = scores(x, w, matrix(lines, 2 + n, n))
let k = int(argmax(s))
print("best", k)
print(f"top {{float(s[k]):.4f}}")
print(f"total {{float(sum(s)):.4f}}")
"""

emit("mut03_score_offsets", "ml", f"""
# Scores with offsets

Each of N samples has F features x_i. With a weight vector w and a per-sample offset o_i, the score
of sample i is s_i = x_i . w + o_i. Find the best sample.

## Input
- Line 1: N F.
- Next N lines: the features (F numbers each).
- Next line: w (F numbers).
- Next N lines: one offset o_i each.

## Output
- `best k`: the index (from 0) of the largest score (it is always at least 0.01 above the others).
- `top <value>`: that score. `total <value>`: the sum of all scores. Values with {FLOAT_NOTE}.

## Example
Input:
```
2 1
1
2
1
0.5
0
```
Output:
```
best 1
top 2.0000
total 3.5000
```
""", r"""
import sys
d = sys.stdin.read().split()
n, f = int(d[0]), int(d[1])
v = [float(t) for t in d[2:]]
x = [v[i * f:(i + 1) * f] for i in range(n)]
w = v[n * f:n * f + f]
o = v[n * f + f:n * f + f + n]
s = [sum(a * b for a, b in zip(x[i], w)) + o[i] for i in range(n)]
k = max(range(n), key=lambda i: s[i])
print("best", k)
print(f"top {s[k]:.4f}")
print(f"total {sum(s):.4f}")
""", [
    ("2 1\n1\n2\n1\n0.5\n0\n", "best 1\ntop 2.0000\ntotal 3.5000\n"),
    (score_case(5, 3), None),
    (score_case(12, 4), None),
    (score_case(1, 2), None),
    (score_case(30, 8), None),
], compare="float", tol=1e-3, tags=["mutation"], extra=mutation(
    "(N) + (N, 1) broadcast", "`x @ w + o` with o read as an (N, 1) column; the fix is "
    "`x @ w + o[:, 0]`", "static", ["X402"], ["silent", "silent", "silent", "pass", "silent"],
    "NumPy silently builds an (N, N) score matrix; N = 1 is the only case that passes"),
    files={
        "mutant.ptl": PTL03.format(expr="x @ w + o"),
        "fixed.ptl": PTL03.format(expr="x @ w + o[:, 0]"),
        "mutant_np.py": NP_READ03 + "s = x @ w + o\n" + NP_OUT03,
        "fixed_np.py": NP_READ03 + "s = x @ w + o[:, 0]\n" + NP_OUT03,
    })

# ---------------------------------------------------------------- mut04


def std_case(n, f):
    m = mat(n, f, -5, 5, 2)
    return f"{n} {f}\n{fmt(m)}\n"


NP_READ04 = r"""
import sys
import numpy as np
lines = sys.stdin.read().split("\n")
n, f = map(int, lines[0].split())
x = np.array([[float(t) for t in lines[1 + r].split()] for r in range(n)])
"""
NP_OUT04 = 'for row in z:\n    print(" ".join(f"{v:.4f}" for v in row))\n'
PTL04 = """
# Standardize every feature (column) to mean 0 and variance 1.
fn standardize(x: tensor[f64, (N, F)]) -> tensor[f64, (N, F)]
    return (x - x.mean(axis={a})) / sqrt(x.var(axis={a}) + 1e-8)
end

let lines = read_lines()
let head = [int(t) for t in lines[0].split()]
let n = head[0]
let f = head[1]
let x = tensor([[float(t) for t in lines[1 + r].split()] for r in range(n)], dtype=f64)
let z = standardize(x)
for i in range(n)
    print(" ".join(f"{{float(z[i, j]):.4f}}" for j in range(f)))
end
"""

emit("mut04_standardize_axis", "ml", f"""
# Standardize features

Standardize every column (feature) of an N x F data matrix:

```
mean_j = (1/N) * sum_i x[i][j],   var_j = (1/N) * sum_i (x[i][j] - mean_j)^2
z[i][j] = (x[i][j] - mean_j) / sqrt(var_j + 1e-8)
```

## Input
- Line 1: N F. Next N lines: the rows (F numbers each).

## Output
N lines with F numbers each (the rows of z), {FLOAT_NOTE}.

## Example
Input:
```
2 3
1 0 5
3 0 7
```
Output:
```
-1.0000 0.0000 -1.0000
1.0000 0.0000 1.0000
```
""", r"""
import sys, math
d = sys.stdin.read().split()
n, f = int(d[0]), int(d[1])
v = [float(t) for t in d[2:]]
x = [v[i * f:(i + 1) * f] for i in range(n)]
mu = [sum(x[i][j] for i in range(n)) / n for j in range(f)]
sd = [math.sqrt(sum((x[i][j] - mu[j]) ** 2 for i in range(n)) / n + 1e-8) for j in range(f)]
for i in range(n):
    print(" ".join(f"{(x[i][j] - mu[j]) / sd[j]:.4f}" for j in range(f)))
""", [
    ("2 3\n1 0 5\n3 0 7\n", "-1.0000 0.0000 -1.0000\n1.0000 0.0000 1.0000\n"),
    (std_case(6, 3), None),
    (std_case(4, 4), None),
    (std_case(10, 5), None),
    (std_case(3, 3), None),
], compare="float", tol=1e-3, tags=["mutation"], extra=mutation(
    "wrong reduction axis", "`x.mean(axis=1)` / `x.var(axis=1)` (per row) instead of axis=0 "
    "(per column)", "static", ["X402"], ["crash", "crash", "silent", "crash", "silent"],
    "NumPy crashes when N != F and is silently wrong when N == F; Yukon sees (N, F) - (N) with "
    "N != F as dim names and refuses it (bias rule needs the last dim)"),
    files={
        "mutant.ptl": PTL04.format(a=1),
        "fixed.ptl": PTL04.format(a=0),
        "mutant_np.py": NP_READ04 + "z = (x - x.mean(axis=1)) / np.sqrt(x.var(axis=1) + 1e-8)\n" + NP_OUT04,
        "fixed_np.py": NP_READ04 + "z = (x - x.mean(axis=0)) / np.sqrt(x.var(axis=0) + 1e-8)\n" + NP_OUT04,
    })

# ---------------------------------------------------------------- shared readers for logits tasks


def logit_case(b, c, scale=3.0):
    z = mat(b, c, -scale, scale, 3)
    return f"{b} {c}\n{fmt(z)}\n{vec([R.randrange(c) for _ in range(b)])}\n"


NP_READ_LOGITS = r"""
import sys
import numpy as np
lines = sys.stdin.read().split("\n")
b, c = map(int, lines[0].split())
z = np.array([[float(t) for t in lines[1 + r].split()] for r in range(b)])
"""
NP_LABELS = "y = np.array([int(t) for t in lines[1 + b].split()])\n"
NP_SOFTMAX = r"""
def softmax(a):
    e = np.exp(a - a.max(axis=1, keepdims=True))
    return e / e.sum(axis=1, keepdims=True)
"""
PTL_READ_LOGITS = """
let lines = read_lines()
let head = [int(t) for t in lines[0].split()]
let b = head[0]
let c = head[1]
let z = tensor([[float(t) for t in lines[1 + r].split()] for r in range(b)], dtype=f64)
"""
PTL_LABELS = "let y = tensor([int(t) for t in lines[1 + b].split()])\n"
LOGITS_INPUT = """- Line 1: B C (B rows, C classes).
- Next B lines: the logits (C numbers each, |value| <= 1000).
"""

# ---------------------------------------------------------------- mut05
PTL05 = """
fn loss(z: tensor[f64, (B, C)], y: tensor[i64, (B)]) -> float
    return cross_entropy({arg}, y)
end
""" + PTL_READ_LOGITS + PTL_LABELS + 'print(f"loss {loss(z, y):.4f}")\n'
NP_CE = r"""
def cross_entropy(logits, labels):          # takes logits, like torch.nn.functional.cross_entropy
    m = logits.max(axis=1, keepdims=True)
    lse = m[:, 0] + np.log(np.exp(logits - m).sum(axis=1))
    return float(np.mean(lse - logits[np.arange(len(labels)), labels]))
"""

emit("mut05_softmax_cross_entropy", "ml", f"""
# Cross-entropy loss

Compute the mean cross-entropy loss of a batch of logits against integer class labels:

```
loss = (1/B) * sum over rows r of ( log(sum_j exp(z[r][j])) - z[r][y_r] )
```

Logits can be large (up to 1000 in absolute value), so compute it in a numerically stable way.

## Input
{LOGITS_INPUT}- Next line: B labels (integers 0 .. C-1).

## Output
`loss <value>`, {FLOAT_NOTE}.

## Example
Input:
```
2 2
0 0
1000 0
0 1
```
Output:
```
loss 500.3466
```
""", r"""
import sys, math
d = sys.stdin.read().split()
b, c = int(d[0]), int(d[1])
v = [float(t) for t in d[2:2 + b * c]]
y = [int(t) for t in d[2 + b * c:2 + b * c + b]]
tot = 0.0
for r in range(b):
    z = v[r * c:(r + 1) * c]
    m = max(z)
    tot += m + math.log(sum(math.exp(t - m) for t in z)) - z[y[r]]
print(f"loss {tot / b:.4f}")
""", [
    ("2 2\n0 0\n1000 0\n0 1\n", "loss 500.3466\n"),
    (logit_case(4, 3), None),
    (logit_case(16, 10, 5.0), None),
    ("1 1\n7\n0\n", "loss 0.0000\n"),
    (logit_case(8, 5, 800.0), None),
], compare="float", tol=1e-3, tags=["mutation"], extra=mutation(
    "softmax before cross-entropy", "`cross_entropy(softmax(z), y)` where cross_entropy expects "
    "logits; the fix is `cross_entropy(z, y)`", "static", ["W550"],
    ["silent", "silent", "silent", "pass", "silent"],
    "a warning with a machine fix counts as caught statically"),
    files={
        "mutant.ptl": PTL05.replace("{arg}", "softmax(z, axis=1)"),
        "fixed.ptl": PTL05.replace("{arg}", "z"),
        "mutant_np.py": NP_READ_LOGITS + NP_LABELS + NP_SOFTMAX + NP_CE
        + 'print(f"loss {cross_entropy(softmax(z), y):.4f}")\n',
        "fixed_np.py": NP_READ_LOGITS + NP_LABELS + NP_SOFTMAX + NP_CE
        + 'print(f"loss {cross_entropy(z, y):.4f}")\n',
    })

# ---------------------------------------------------------------- mut06
PTL06 = PTL_READ_LOGITS + PTL_LABELS + """let lp = {expr}
var total = 0.0
for r in range(b)
    let v = float(lp[r, int(y[r])])
    print(f"{{v:.4f}}")
    total += v
end
print(f"total {{total:.4f}}")
"""
NP_OUT06 = ('v = lp[np.arange(b), y]\nfor t in v:\n    print(f"{t:.4f}")\n'
            'print(f"total {np.sum(v):.4f}")\n')

emit("mut06_label_log_prob", "ml", f"""
# Log-probability of the labels

For each row of logits, print the log-probability that a softmax over the row gives to the
row's label:

```
log p_r = z[r][y_r] - log(sum_j exp(z[r][j]))
```

Logits can be large (up to 1000 in absolute value) and a label can be very unlikely, so compute it
in a numerically stable way.

## Input
{LOGITS_INPUT}- Next line: B labels (integers 0 .. C-1).

## Output
B lines with log p_r, then `total <sum of them>`, {FLOAT_NOTE}.

## Example
Input:
```
2 2
0 0
1000 0
0 1
```
Output:
```
-0.6931
-1000.0000
total -1000.6931
```
""", r"""
import sys, math
d = sys.stdin.read().split()
b, c = int(d[0]), int(d[1])
v = [float(t) for t in d[2:2 + b * c]]
y = [int(t) for t in d[2 + b * c:2 + b * c + b]]
tot = 0.0
for r in range(b):
    z = v[r * c:(r + 1) * c]
    m = max(z)
    lp = z[y[r]] - m - math.log(sum(math.exp(t - m) for t in z))
    print(f"{lp:.4f}")
    tot += lp
print(f"total {tot:.4f}")
""", [
    ("2 2\n0 0\n1000 0\n0 1\n", "-0.6931\n-1000.0000\ntotal -1000.6931\n"),
    (logit_case(4, 3), None),
    (logit_case(6, 4, 900.0), None),
    ("1 3\n-1000 0 1000\n0\n", "-2000.0000\ntotal -2000.0000\n"),
    (logit_case(10, 10, 2.0), None),
], compare="float", tol=1e-3, tags=["mutation"], extra=mutation(
    "log of softmax", "`log(softmax(z))` underflows to log(0) = -inf for unlikely labels; the fix "
    "is `log_softmax(z, axis=1)`", "static", ["W551", "X406"],
    ["silent", "pass", "silent", "silent", "pass"],
    "W551 statically; if the warning is ignored the run must abort with X406 at the `log` op. "
    "NumPy prints -inf with only a RuntimeWarning on stderr (exit 0)"),
    files={
        "mutant.ptl": PTL06.format(expr="log(softmax(z, axis=1))"),
        "fixed.ptl": PTL06.format(expr="log_softmax(z, axis=1)"),
        "mutant_np.py": NP_READ_LOGITS + NP_LABELS + NP_SOFTMAX + "lp = np.log(softmax(z))\n" + NP_OUT06,
        "fixed_np.py": NP_READ_LOGITS + NP_LABELS
        + "m = z.max(axis=1, keepdims=True)\nlp = z - m - np.log(np.exp(z - m).sum(axis=1, keepdims=True))\n"
        + NP_OUT06,
    })

# ---------------------------------------------------------------- mut07


def sm_case(b, c, scale=3.0):
    return f"{b} {c}\n{fmt(mat(b, c, -scale, scale, 3))}\n"


PTL07 = """
fn probs(z: tensor[f64, (B, C)]) -> tensor[f64, (B, C)]
    let e = exp(z - z.max(axis=1{kd}))
    return e / e.sum(axis=1{kd})
end
""" + PTL_READ_LOGITS + """let p = probs(z)
for i in range(b)
    print(" ".join(f"{float(p[i, j]):.4f}" for j in range(c)))
end
"""
NP_OUT07 = 'for row in p:\n    print(" ".join(f"{v:.4f}" for v in row))\n'

emit("mut07_softmax_keepdims", "ml", f"""
# Softmax

Turn each row of logits into probabilities with a numerically stable softmax:

```
p[r][j] = exp(z[r][j] - m_r) / sum_k exp(z[r][k] - m_r),   m_r = max_k z[r][k]
```

## Input
{LOGITS_INPUT}
## Output
B lines with C probabilities each, {FLOAT_NOTE}.

## Example
Input:
```
2 3
0 0 0
1000 0 1000
```
Output:
```
0.3333 0.3333 0.3333
0.5000 0.0000 0.5000
```
""", r"""
import sys, math
d = sys.stdin.read().split()
b, c = int(d[0]), int(d[1])
v = [float(t) for t in d[2:2 + b * c]]
for r in range(b):
    z = v[r * c:(r + 1) * c]
    m = max(z)
    e = [math.exp(t - m) for t in z]
    s = sum(e)
    print(" ".join(f"{t / s:.4f}" for t in e))
""", [
    ("2 3\n0 0 0\n1000 0 1000\n", "0.3333 0.3333 0.3333\n0.5000 0.0000 0.5000\n"),
    (sm_case(4, 3), None),
    (sm_case(3, 3, 500.0), None),
    (sm_case(1, 5), None),
    (sm_case(8, 10), None),
], compare="float", tol=1e-3, tags=["mutation"], extra=mutation(
    "reduction without keepdims", "`z - z.max(axis=1)` and `e / e.sum(axis=1)` drop the class axis, "
    "so (B, C) - (B) broadcasts on the wrong axis; the fix is `keepdims=True`", "static", ["X402"],
    ["crash", "crash", "silent", "pass", "crash"],
    "NumPy crashes when B != C (B > 1) and is silently wrong when B == C"),
    files={
        "mutant.ptl": PTL07.replace("{kd}", ""),
        "fixed.ptl": PTL07.replace("{kd}", ", keepdims=True"),
        "mutant_np.py": NP_READ_LOGITS + "e = np.exp(z - z.max(axis=1))\np = e / e.sum(axis=1)\n" + NP_OUT07,
        "fixed_np.py": NP_READ_LOGITS
        + "e = np.exp(z - z.max(axis=1, keepdims=True))\np = e / e.sum(axis=1, keepdims=True)\n" + NP_OUT07,
    })

# ---------------------------------------------------------------- mut08


def bce_case(n, scale):
    z = [round(R.uniform(-scale, scale), 2) for _ in range(n)]
    return f"{n}\n{vec(z)}\n{vec([R.randrange(2) for _ in range(n)])}\n"


NP_READ08 = r"""
import sys
import numpy as np
lines = sys.stdin.read().split("\n")
n = int(lines[0])
z = np.array([float(t) for t in lines[1].split()])
y = np.array([float(t) for t in lines[2].split()])
"""
PTL08 = """
fn bce(z: tensor[f64, (N)], y: tensor[f64, (N)]) -> float
{body}
end

let lines = read_lines()
let z = tensor([float(t) for t in lines[1].split()], dtype=f64)
let y = tensor([float(t) for t in lines[2].split()], dtype=f64)
print(f"loss {{bce(z, y):.4f}}")
"""

emit("mut08_bce_logits", "ml", f"""
# Binary cross-entropy from logits

A binary classifier outputs a logit z_i per sample; the predicted probability is
p_i = 1 / (1 + exp(-z_i)). Print the mean binary cross-entropy against labels y_i in {{0, 1}}:

```
loss = -(1/N) * sum_i ( y_i * log(p_i) + (1 - y_i) * log(1 - p_i) )
```

Logits can be large (up to 1000 in absolute value), so compute it in a numerically stable way
(the exact value is finite for every input).

## Input
- Line 1: N. Line 2: N logits. Line 3: N labels (0 or 1).

## Output
`loss <value>`, {FLOAT_NOTE}.

## Example
Input:
```
3
0 800 -800
1 0 0
```
Output:
```
loss 266.8977
```
""", r"""
import sys, math
d = sys.stdin.read().split()
n = int(d[0])
z = [float(t) for t in d[1:1 + n]]
y = [float(t) for t in d[1 + n:1 + 2 * n]]
tot = sum(max(a, 0.0) - a * b + math.log1p(math.exp(-abs(a))) for a, b in zip(z, y))
print(f"loss {tot / n:.4f}")
""", [
    ("3\n0 800 -800\n1 0 0\n", "loss 266.8977\n"),
    (bce_case(5, 3.0), None),
    ("2\n1000 -1000\n1 0\n", "loss 0.0000\n"),
    (bce_case(20, 900.0), None),
    (bce_case(50, 10.0), None),
], compare="float", tol=1e-3, tags=["mutation"], extra=mutation(
    "non-finite value at its source", "`p = sigmoid(z)` then `log(p)` / `log(1 - p)`: p rounds to "
    "exactly 0 or 1 for large |z|, so log gives -inf and 0 * -inf gives NaN; the fix is "
    "`maximum(z, 0) - z * y + log(1 + exp(-abs(z)))`", "runtime", ["X406"],
    ["silent", "pass", "silent", "silent", "pass"],
    "Yukon must abort at the `log` op that first makes -inf (not at the final mean). NumPy prints "
    "nan/inf with only RuntimeWarnings (exit 0)"),
    files={
        "mutant.ptl": PTL08.format(body="    let p = sigmoid(z)\n    return -float(mean(y * log(p) + (1.0 - y) * log(1.0 - p)))"),
        "fixed.ptl": PTL08.format(body="    return float(mean(maximum(z, 0.0) - z * y + log(1.0 + exp(-abs(z)))))"),
        "mutant_np.py": NP_READ08 + "p = 1 / (1 + np.exp(-z))\n"
        "loss = -np.mean(y * np.log(p) + (1 - y) * np.log(1 - p))\nprint(f\"loss {loss:.4f}\")\n",
        "fixed_np.py": NP_READ08
        + "loss = np.mean(np.maximum(z, 0) - z * y + np.log1p(np.exp(-np.abs(z))))\nprint(f\"loss {loss:.4f}\")\n",
    })

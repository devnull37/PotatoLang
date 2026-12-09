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

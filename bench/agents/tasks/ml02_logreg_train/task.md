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

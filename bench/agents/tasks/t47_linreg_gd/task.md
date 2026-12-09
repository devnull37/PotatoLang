# Linear regression by gradient descent

Fit y = w*x + b to N points with full-batch gradient descent on the mean squared error, using
exactly this algorithm (all arithmetic in 64-bit floating point):

```
w = 0, b = 0
repeat E times:
    dw = (2/N) * sum over i of (w*x_i + b - y_i) * x_i
    db = (2/N) * sum over i of (w*x_i + b - y_i)
    w = w - LR * dw
    b = b - LR * db        (both gradients use the w and b from before this step)
mse = (1/N) * sum over i of (w*x_i + b - y_i)^2
```

## Input
- Line 1: N, LR, E (N >= 1 integer, LR a decimal number, E >= 0 integer).
- Next N lines: `x y` (decimal numbers).

## Output
Three lines: `w <value>`, `b <value>`, `mse <value>`, each value with exactly 4 digits after the
decimal point. (The checker accepts an absolute or relative error up to 1e-3.)

## Example
Input:
```
3 0.1 1000
0 1
1 3
2 5
```
Output:
```
w 2.0000
b 1.0000
mse 0.0000
```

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

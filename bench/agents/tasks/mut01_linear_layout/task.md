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
B lines with Out numbers each, 4 digits after the decimal point (values within 1e-3 are accepted).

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

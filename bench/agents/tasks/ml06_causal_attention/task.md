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

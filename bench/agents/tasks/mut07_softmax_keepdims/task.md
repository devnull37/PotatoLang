# Softmax

Turn each row of logits into probabilities with a numerically stable softmax:

```
p[r][j] = exp(z[r][j] - m_r) / sum_k exp(z[r][k] - m_r),   m_r = max_k z[r][k]
```

## Input
- Line 1: B C (B rows, C classes).
- Next B lines: the logits (C numbers each, |value| <= 1000).

## Output
B lines with C probabilities each, 4 digits after the decimal point (values within 1e-3 are accepted).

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

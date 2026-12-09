# Cross-entropy loss

Compute the mean cross-entropy loss of a batch of logits against integer class labels:

```
loss = (1/B) * sum over rows r of ( log(sum_j exp(z[r][j])) - z[r][y_r] )
```

Logits can be large (up to 1000 in absolute value), so compute it in a numerically stable way.

## Input
- Line 1: B C (B rows, C classes).
- Next B lines: the logits (C numbers each, |value| <= 1000).
- Next line: B labels (integers 0 .. C-1).

## Output
`loss <value>`, 4 digits after the decimal point (values within 1e-3 are accepted).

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

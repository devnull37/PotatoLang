# Log-probability of the labels

For each row of logits, print the log-probability that a softmax over the row gives to the
row's label:

```
log p_r = z[r][y_r] - log(sum_j exp(z[r][j]))
```

Logits can be large (up to 1000 in absolute value) and a label can be very unlikely, so compute it
in a numerically stable way.

## Input
- Line 1: B C (B rows, C classes).
- Next B lines: the logits (C numbers each, |value| <= 1000).
- Next line: B labels (integers 0 .. C-1).

## Output
B lines with log p_r, then `total <sum of them>`, 4 digits after the decimal point (values within 1e-3 are accepted).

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

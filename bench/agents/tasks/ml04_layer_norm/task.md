# Layer normalization

Normalize every row of a B x D matrix over its D values, then scale and shift:

```
mean = (1/D) * sum_j x_j,   var = (1/D) * sum_j (x_j - mean)^2
y_j = (x_j - mean) / sqrt(var + eps) * gamma_j + beta_j
```

## Input
- Line 1: B D eps.
- Line 2: gamma (D numbers). Line 3: beta (D numbers).
- Next B lines: the rows (D numbers each).

## Output
B lines with D numbers each, 4 digits after the decimal point (values within 1e-3 are accepted).

## Example
Input:
```
2 2 0
1 1
0 0
1 3
5 5
```
Output:
```
-1.0000 1.0000
0.0000 0.0000
```

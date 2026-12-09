# Standardize features

Standardize every column (feature) of an N x F data matrix:

```
mean_j = (1/N) * sum_i x[i][j],   var_j = (1/N) * sum_i (x[i][j] - mean_j)^2
z[i][j] = (x[i][j] - mean_j) / sqrt(var_j + 1e-8)
```

## Input
- Line 1: N F. Next N lines: the rows (F numbers each).

## Output
N lines with F numbers each (the rows of z), 4 digits after the decimal point (values within 1e-3 are accepted).

## Example
Input:
```
2 3
1 0 5
3 0 7
```
Output:
```
-1.0000 0.0000 -1.0000
1.0000 0.0000 1.0000
```

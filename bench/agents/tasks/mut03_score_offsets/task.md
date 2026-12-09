# Scores with offsets

Each of N samples has F features x_i. With a weight vector w and a per-sample offset o_i, the score
of sample i is s_i = x_i . w + o_i. Find the best sample.

## Input
- Line 1: N F.
- Next N lines: the features (F numbers each).
- Next line: w (F numbers).
- Next N lines: one offset o_i each.

## Output
- `best k`: the index (from 0) of the largest score (it is always at least 0.01 above the others).
- `top <value>`: that score. `total <value>`: the sum of all scores. Values with 4 digits after the decimal point (values within 1e-3 are accepted).

## Example
Input:
```
2 1
1
2
1
0.5
0
```
Output:
```
best 1
top 2.0000
total 3.5000
```

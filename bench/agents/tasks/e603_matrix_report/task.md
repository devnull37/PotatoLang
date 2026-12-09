# Matrix transpose and sums

Read an R x C matrix of integers. Print its transpose (C rows of R numbers), then a line
`rows: ...` with the sum of each row and a line `cols: ...` with the sum of each column. Numbers on
a line are separated by single spaces.

## Input
- Line 1: R and C (1 <= R, C). Next R lines: C integers each.

## Output
C lines (the transpose), then `rows: ...`, then `cols: ...`.

## Example
Input:
```
2 3
1 2 3
4 5 6
```
Output:
```
1 4
2 5
3 6
rows: 6 15
cols: 5 7 9
```

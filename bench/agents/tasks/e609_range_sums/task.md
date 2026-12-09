# Range sums

Given an array of N integers, answer Q queries `l r` (1-based, inclusive, l <= r) with the sum of
elements l..r. N and Q can be 200000, so each query must be fast.

## Input
- Line 1: N and Q. Line 2: N integers. Next Q lines: `l r`.

## Output
One integer per query.

## Example
Input:
```
5 3
1 -2 3 4 5
1 5
2 3
5 5
```
Output:
```
11
1
5
```

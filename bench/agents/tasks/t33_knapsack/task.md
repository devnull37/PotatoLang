# 0/1 knapsack

Choose a subset of N items (each used at most once) with total weight at most W, maximizing the
total value. Also report which items to take: among all optimal subsets, print the one whose
sorted list of item indices is lexicographically smallest.

## Input
- Line 1: integers N and W (0 <= W <= 10000, N <= 100).
- Next N lines: `weight value` (positive integers) for items 1..N.

## Output
Line 1: the maximum total value.
Line 2: the chosen item indices (1-based) in increasing order, separated by spaces
(an empty line if no item is taken).

## Example
Input:
```
4 5
2 3
3 4
4 5
5 6
```
Output:
```
7
1 2
```

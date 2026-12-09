# N queens

For each N, print the number of ways to place N queens on an N x N chessboard so that no two
attack each other (same row, column or diagonal), and the first solution in lexicographic
order, written as the column (1-based) of the queen in each row from top to bottom.

## Input
- Line 1: an integer T, then T lines with N (1 <= N <= 10).

## Output
One line per N: `count` followed by the first solution's columns, all separated by single
spaces; if there is no solution, print just `0`.

## Example
Input:
```
2
4
3
```
Output:
```
2 2 4 1 3
0
```

# Island sizes

A map is a grid of `#` (land) and `.` (water). An island is a maximal group of land cells joined
through their up, down, left and right neighbours (not diagonals).

## Input
- Line 1: two integers R and C (1 <= R, C <= 20).
- Next R lines: C characters each, `#` or `.`.

## Output
- Line 1: the number of islands.
- Line 2 (only if there is at least one island): the island sizes (cell counts) in descending
  order, separated by single spaces.

## Example
Input:
```
3 4
##..
#..#
..##
```
Output:
```
2
3 3
```

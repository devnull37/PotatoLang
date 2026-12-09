# Merge intervals

Merge overlapping closed integer intervals `[a, b]` (a <= b). Two intervals overlap if they
share at least one point; touching intervals like `[1, 3]` and `[3, 5]` merge, but `[1, 2]`
and `[3, 4]` do not.

## Input
- Line 1: an integer N.
- Next N lines: `a b`.

## Output
First line: the number of merged intervals M. Then M lines `a b` in ascending order.

## Example
Input:
```
4
1 3
8 10
2 6
15 18
```
Output:
```
3
1 6
8 10
15 18
```

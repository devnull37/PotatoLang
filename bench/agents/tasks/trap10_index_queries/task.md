# Index queries

Answer queries about a list of integers. Positions start at 0. A negative position counts from
the end: -1 is the last element, -2 the one before it, and so on.

- `GET i`: print the element at position i, or `out of range` if there is none.
- `LAST k`: print the last k elements (k >= 0) separated by spaces (all elements if the list is
  shorter); print `-` if that is no elements.
- `DIFF`: print the differences x[1]-x[0], x[2]-x[1], ... separated by spaces; `-` if there are
  none.

## Input
- Line 1: an integer N, then a line with N integers (an empty line if N = 0).
- Next line: an integer Q, then Q query lines.

## Output
One line per query.

## Example
Input:
```
3
4 9 2
4
GET -1
GET 3
LAST 2
DIFF
```
Output:
```
2
out of range
9 2
5 -7
```

# Sorted lookups

Given a sorted (non-decreasing) list of N integers and Q queries, answer each query `x` with
three numbers:
- the index of the first element >= x (N if none),
- the index of the first element > x (N if none),
- how many elements equal x.

N and Q can each be up to 100000.

## Input
- Line 1: integer N; line 2: the N sorted integers (empty when N = 0).
- Line 3: integer Q; line 4: Q query integers.

## Output
One line per query: `lo hi count` (0-based indices).

## Example
Input:
```
6
1 2 2 2 5 9
4
2
0
6
9
```
Output:
```
1 4 3
0 0 0
5 5 0
5 6 1
```

(The queries may be given on one line or on separate lines; treat all whitespace alike.)

# Friend circles

N people (1..N) and M friendship pairs. Friendship is symmetric and transitive within a
circle. Answer:
1. the number of circles (connected components; a person with no friends is a circle of 1),
2. the size of the largest circle,
3. for each query `x y`, whether x and y are in the same circle.

## Input
- Line 1: integers N and M.
- Next M lines: `a b`.
- Then a line with an integer Q, then Q lines `x y`.

## Output
Line 1: `circles C`. Line 2: `largest L`. Then one line per query: `yes` or `no`.

## Example
Input:
```
5 3
1 2
2 3
4 5
2
1 3
1 4
```
Output:
```
circles 2
largest 3
yes
no
```

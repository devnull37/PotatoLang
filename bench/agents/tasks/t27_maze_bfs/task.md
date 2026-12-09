# Shortest path in a maze

A grid has cells `.` (open), `#` (wall), `S` (start, exactly one) and `E` (end, exactly one).
Moves go up, down, left or right to a non-wall cell. Print the minimum number of moves from S
to E, or `-1` if E cannot be reached.

## Input
- Line 1: integers R and C.
- Next R lines: C characters each.

## Output
One integer.

## Example
Input:
```
3 4
S.#.
.##E
....
```
Output:
```
6
```

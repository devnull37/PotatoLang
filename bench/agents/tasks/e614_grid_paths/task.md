# Grid paths with blocks

A grid has open cells `.` and blocked cells `#`. Starting at the top-left cell, you may move only
right or down through open cells. Print the number of different paths to the bottom-right cell, modulo
1000000007 (0 if the start or the goal is blocked or no path exists).

## Input
- Line 1: R and C. Next R lines: C characters each.

## Output
One integer.

## Example
Input:
```
3 3
...
.#.
...
```
Output:
```
2
```

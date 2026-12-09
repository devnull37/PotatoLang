# Task order

There are N tasks named 1..N and M rules `a b` meaning task a must come before task b.
Print an order of all tasks that obeys every rule. If several orders are possible, print the
lexicographically smallest one (at each step choose the smallest-numbered task whose
prerequisites are all done). If no valid order exists (there is a cycle), print `CYCLE`.

## Input
- Line 1: integers N and M.
- Next M lines: `a b` (duplicates may appear; a != b).

## Output
One line: the order separated by single spaces, or `CYCLE`.

## Example
Input:
```
4 3
3 1
2 4
3 2
```
Output:
```
3 1 2 4
```

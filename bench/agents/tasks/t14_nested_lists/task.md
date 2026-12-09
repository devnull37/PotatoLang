# Nested integer lists

Each line is a nested list literal like `[1, [2, -3], [], [[4]]]`: square brackets, integers
(possibly negative), commas, and optional spaces. For each line compute:
- `sum`: the sum of all integers at any depth (0 if there are none),
- `count`: how many integers there are,
- `depth`: the maximum bracket nesting depth (`[]` has depth 1, `[[ ]]` depth 2),
- `flat`: all integers in order, joined by commas with no spaces (empty if none).

## Input
- Line 1: an integer N.
- Next N lines: one valid list literal each.

## Output
One line per list: `sum=S count=C depth=D flat=F`.

## Example
Input:
```
2
[1, [2, -3], [], [[4]]]
[]
```
Output:
```
sum=4 count=4 depth=3 flat=1,2,-3,4
sum=0 count=0 depth=1 flat=
```

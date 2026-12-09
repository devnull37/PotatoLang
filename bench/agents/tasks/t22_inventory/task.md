# Inventory commands

Maintain an inventory mapping item names to non-negative integer quantities. Process commands:

- `add NAME Q` - increase NAME by Q (Q >= 1). Creates the item if needed.
- `remove NAME Q` - decrease NAME by Q. If the item does not exist or has less than Q, print
  `ERROR not enough NAME` and change nothing. If it reaches exactly 0, delete the item.
- `query NAME` - print `NAME Q` (Q is 0 for a missing item).
- `count` - print the number of distinct items currently stored.

## Input
- Line 1: an integer N, then N command lines.

## Output
The lines printed by commands, then a final line `---` followed by all remaining items as
`NAME Q`, sorted by NAME (code-point order).

## Example
Input:
```
5
add apple 3
remove apple 5
add pear 1
remove apple 3
count
```
Output:
```
ERROR not enough apple
1
---
pear 1
```

# Inventory difference

Two inventories list `item quantity` pairs (an item may repeat inside one inventory: quantities
add up). Compare inventory A to inventory B. Print, for every item that appears in either (sorted by
name), a line `item: A -> B` showing the totals (0 when missing) but only when the totals differ.
Print `same` if there are no differences.

## Input
- Line 1: integers N and M. Next N lines: inventory A. Next M lines: inventory B.

## Output
The differing items, or `same`.

## Example
Input:
```
3 3
apple 5
pear 2
apple 1
pear 2
fig 4
apple 6
```
Output:
```
fig: 0 -> 4
```

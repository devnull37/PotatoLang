# Shop inventory

A shop has items with a quantity and a unit price (integer cents). Apply a list of events.

- `SELL name k`: sell min(k, current quantity) units; revenue grows by units sold * price.
- `RESTOCK name k`: quantity grows by k.
- `PRICE name p`: the unit price becomes p.

Events for unknown item names are ignored.

## Input
- Line 1: an integer N, then N lines `name quantity price`.
- Next line: an integer E, then E event lines.

## Output
The N items in input order as `name quantity price`, then a last line `revenue R`.

## Example
Input:
```
2
apple 5 30
pear 2 45
3
SELL apple 3
PRICE pear 50
SELL pear 9
```
Output:
```
apple 2 30
pear 0 50
revenue 190
```

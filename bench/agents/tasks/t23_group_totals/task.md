# Group totals

Each record is `name amount`, where amount is a decimal number with exactly two digits after
the point, possibly negative (e.g. `12.50`, `-3.05`). Sum the amounts per name. Do the sums
exactly (amounts are money: work in cents to avoid floating-point error).

## Input
- Line 1: an integer N, then N lines `name amount`.

## Output
One line per name, sorted by total descending, ties by name ascending (code-point order):
`name total`, where total has exactly two decimals (e.g. `0.30`, `-1.05`, `0.00`).

## Example
Input:
```
4
ann 0.10
bob 1.00
ann 0.20
bob -0.75
```
Output:
```
ann 0.30
bob 0.25
```

# Big integer add and subtract

Each line is `A OP B`, where A and B are non-negative integers with up to 120 digits (no leading
zeros, except the number `0` itself) and OP is `+` or `-`. Print the exact result (it may be
negative). The numbers are far larger than 64-bit integers.

## Input
- Line 1: an integer N, then N lines.

## Output
One result per line, without leading zeros (and `0` for zero, never `-0`).

## Example
Input:
```
2
99999999999999999999 + 1
5 - 12
```
Output:
```
100000000000000000000
-7
```

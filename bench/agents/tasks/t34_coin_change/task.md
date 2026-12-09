# Coin change

Given coin denominations (unlimited supply of each), answer two questions for an amount A:
1. `ways`: the number of different multisets of coins that sum to A (order does not matter),
   modulo 1000000007;
2. `min`: the minimum number of coins that sum to A, or `-1` if impossible.

For A = 0 there is exactly 1 way and the minimum is 0.

## Input
- Line 1: integers K and A (A <= 100000).
- Line 2: K distinct positive denominations.

## Output
Two lines: `ways X` and `min Y`.

## Example
Input:
```
3 5
1 2 5
```
Output:
```
ways 4
min 1
```

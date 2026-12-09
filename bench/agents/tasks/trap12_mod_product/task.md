# Product modulo M

Given N integers and a modulus M, print two numbers:

- P = (a1 * a2 * ... * aN) mod M (the product of no numbers is 1);
- S = (a1^2 + a2^2 + ... + aN^2) mod M.

`x mod M` is the remainder in the range 0 .. M-1, also for negative x (e.g. -7 mod 5 = 3).

## Input
- Line 1: N and M (N >= 0, 2 <= M <= 1000000007).
- Line 2: N integers (|a_i| <= 10^18; an empty line if N = 0).

## Output
One line `P S`.

## Example
Input:
```
3 1000
12 -5 100
```
Output:
```
0 169
```

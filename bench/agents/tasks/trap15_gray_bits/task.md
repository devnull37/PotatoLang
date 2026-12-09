# Gray codes and bits

For each non-negative integer x print four numbers:

- g: the Gray code of x, which is x XOR (x shifted right by one bit);
- p: the number of 1 bits of x;
- l: the value of the lowest 1 bit of x (0 if x = 0), e.g. 12 -> 4;
- v: the number whose Gray code is x (XOR of x, x >> 1, x >> 2, ... until the shift gives 0).

## Input
- Line 1: an integer N, then N lines with one integer x each (0 <= x < 2^63).

## Output
One line `g p l v` per number.

## Example
Input:
```
3
0
5
12
```
Output:
```
0 0 0 0
7 2 1 6
10 2 4 8
```

# Fraction calculator

Each line is `a/b OP c/d` where a, b, c, d are integers (possibly negative, b and d non-zero,
absolute values <= 1000000) and OP is one of `+ - * /`. Compute the exact result and print it in
lowest terms:
- as `p/q` with q > 1 (the sign goes on p),
- or as just `p` if the denominator is 1.

If the operation divides by zero (`/` with c = 0), print `ERROR`.

## Input
- Line 1: an integer N, then N lines.

## Output
One result per line.

## Example
Input:
```
3
1/2 + 1/3
3/-4 * 2/3
1/2 / 0/5
```
Output:
```
5/6
-1/2
ERROR
```

# Float calculator

Evaluate `a op b` for 64-bit floating-point numbers a and b and op one of `+ - * /`, and print the
result in shortest round-trip form:

- Use the fewest significant digits that read back to exactly the same 64-bit value
  (`0.1 + 0.2` prints `0.30000000000000004`).
- If 1e-4 <= |x| < 1e16, or x is zero, write it as a plain decimal with at least one digit after
  the point: `3.0`, `-0.5`, `0.0`, `-0.0`, `1234567.0`.
- Otherwise use scientific notation `<mantissa>e<sign><exponent>`, the exponent with at least two
  digits and the mantissa without a trailing `.0`: `1e-05`, `2.5e+20`, `1.2345e+16`.
- Division by zero prints `error`. A result that is too large to represent (overflow) prints
  `overflow`.

## Input
- Line 1: an integer N, then N lines `a op b` (decimal numbers, optional exponent).

## Output
One line per expression.

## Example
Input:
```
4
0.1 + 0.2
1 / 4
0.00001 * 1
5 / 0
```
Output:
```
0.30000000000000004
0.25
1e-05
error
```

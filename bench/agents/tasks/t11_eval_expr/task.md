# Integer expression evaluator

Evaluate integer arithmetic expressions.

Grammar: non-negative integer literals, binary `+ - * /`, unary minus, and parentheses.
`*` and `/` bind tighter than `+` and `-`; operators of equal precedence are left-associative
(`8 - 3 - 2` is 3). Unary minus binds tighter than any binary operator (`-2 * 3` is -6,
`2 - -3` is 5). Spaces may appear anywhere between tokens. `/` is integer division that
truncates toward zero (`-7 / 2` is -3, `7 / -2` is -3). All intermediate values fit in a signed
64-bit integer.

If an expression divides by zero, print `DIV0` for it instead of a number.

## Input
- Line 1: an integer N.
- Next N lines: one valid expression each.

## Output
One line per expression: its value, or `DIV0`.

## Example
Input:
```
3
1 + 2 * 3
(1 + 2) * 3
-7 / 2
```
Output:
```
7
9
-3
```

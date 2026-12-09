# Money formatting

Each input line is a decimal number written as an optional `-`, one or more digits, and
optionally a `.` followed by one or more digits (e.g. `1234.5`, `-0.004`, `7`, `0012.345`).
Format it with exactly two decimals and thousands separators:

- Round to 2 decimal places, half away from zero, using the exact decimal digits (do NOT go
  through binary floating point: `2.675` must become `2.68`, `-1.005` must become `-1.01`).
- Strip leading zeros of the integer part (keep a single `0` if it is zero).
- Group the integer part in threes with `,` (`1,234,567`).
- If the rounded value is zero, print it without a minus sign (`0.00`).
- The integer part can have up to 30 digits (larger than 64-bit integers).

## Input
- Line 1: an integer N, then N lines with one number each.

## Output
One formatted number per line.

## Example
Input:
```
3
1234567.891
-0.004
2.675
```
Output:
```
1,234,567.89
0.00
2.68
```

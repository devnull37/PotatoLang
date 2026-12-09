# Roman numerals both ways

Each line is either a positive integer (1 to 3999) or a Roman numeral. Convert integers to
Roman numerals and Roman numerals to integers.

Roman numerals use `I V X L C D M` with standard subtractive forms only (`IV IX XL XC CD CM`),
written in canonical form (the form produced by the usual greedy conversion). Input numerals
are always canonical and uppercase.

## Input
- Line 1: an integer N.
- Next N lines: an integer or a Roman numeral.

## Output
One line per input with the converted value.

## Example
Input:
```
3
1994
MCMXCIV
4
```
Output:
```
MCMXCIV
1994
IV
```

# Bracket checker

Check each line for balanced brackets `()`, `[]`, `{}`. All other characters are ignored.

For each line print:
- `OK` if all brackets are balanced and correctly nested;
- `MISMATCH i` if the closing bracket at position i (0-based character index) does not match
  the most recent unclosed opening bracket;
- `UNEXPECTED i` if the closing bracket at position i has no unclosed opening bracket;
- `UNCLOSED i` if the line ends with unclosed brackets, where i is the position of the
  earliest opening bracket that is still unclosed.

Report only the first problem found when scanning left to right (an end-of-line problem comes
after all characters were scanned). Positions count characters (code points).

## Input
- Line 1: an integer N.
- Next N lines: text.

## Output
One result line per input line.

## Example
Input:
```
4
f(a[1]) { }
(]
x)
((a)
```
Output:
```
OK
MISMATCH 1
UNEXPECTED 1
UNCLOSED 0
```

# Caesar shift

Shift every ASCII letter of each line by S positions in the alphabet, wrapping around.
Uppercase letters stay uppercase and lowercase stay lowercase. Every other character
(digits, spaces, punctuation, non-ASCII characters) is copied unchanged.

## Input
- Line 1: an integer S (may be negative, may have any size, e.g. -1000 or 53).
- Line 2: an integer N.
- Next N lines: the text lines (may be empty).

## Output
The N shifted lines, one per line.

## Example
Input:
```
3
2
Hello, World!
xyz
```
Output:
```
Khoor, Zruog!
abc
```

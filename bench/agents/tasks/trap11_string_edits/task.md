# String edits

Apply edits to a string. Positions count characters (Unicode code points) from 0 and are always
valid.

- `SET i c`: the character at position i becomes c (one character, not a space).
- `SWAP i j`: swap the characters at positions i and j.
- `REV a b`: reverse the part from position a to position b, both included (a <= b).
- `UPPER i`: the character at position i becomes uppercase (it is a lowercase letter whose
  uppercase form is one character).

## Input
- Line 1: the string (no leading or trailing spaces, may contain inner spaces and non-ASCII
  letters).
- Line 2: an integer N, then N edit lines.

## Output
The final string.

## Example
Input:
```
potato
3
SET 0 P
SWAP 1 5
REV 2 4
```
Output:
```
Potato
```

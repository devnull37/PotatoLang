# Run-length decoding

Decode run-length encoded lines. An encoded line is a sequence of groups; each group is a
positive decimal count (one or more digits, no leading zeros) followed by exactly one
character that is not a digit. Decoding repeats the character `count` times.

If a line is not valid (it ends after a count, starts with a non-digit, has a count of 0, or a
count with a leading zero), print `ERROR` for that line instead.
An empty line is valid and decodes to an empty line.

## Input
- Line 1: an integer N.
- Next N lines: encoded strings (characters may be non-ASCII).

## Output
One line per input string: the decoded text or `ERROR`.

## Example
Input:
```
3
3a1b
12x
a3
```
Output:
```
aaab
xxxxxxxxxxxx
ERROR
```

# Character classes

Count the characters (Unicode code points) of all text lines by class:
- `upper`: ASCII uppercase letters A-Z
- `lower`: ASCII lowercase letters a-z
- `digit`: ASCII digits 0-9
- `space`: the space character only
- `other_ascii`: any other character with code point < 128
- `non_ascii`: any character with code point >= 128

Line breaks are not counted.

## Input
- Line 1: an integer N.
- Next N lines: text.

## Output
Six lines, in this order: `upper X`, `lower X`, `digit X`, `space X`, `other_ascii X`,
`non_ascii X`.

## Example
Input:
```
1
Hi 5!é
```
Output:
```
upper 1
lower 1
digit 1
space 1
other_ascii 1
non_ascii 1
```

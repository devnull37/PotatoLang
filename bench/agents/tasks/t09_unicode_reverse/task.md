# Reverse by characters

For each line print its length in Unicode code points, a space, then the line reversed by code
point (the last character first). Input is UTF-8 and contains no combining marks, so reversing
code points is correct here. Bytes are NOT characters: `é` is one character, `🥔` is one
character.

## Input
- Line 1: an integer N.
- Next N lines: the text lines (may be empty).

## Output
For each line: `<length> <reversed line>`. For an empty line print `0 ` (zero then a space;
trailing spaces are ignored by the checker).

## Example
Input:
```
2
héllo
🥔 spud
```
Output:
```
5 olléh
6 dups 🥔
```

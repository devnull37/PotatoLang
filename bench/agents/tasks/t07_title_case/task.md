# Title case

Convert each line to title case:
- Words are separated by single spaces (no leading/trailing spaces).
- Every word is lowercased, then its first character is uppercased.
- Exception: the small words `a an and as at but by for in of on or the to` stay fully
  lowercase, unless they are the first or the last word of the line.
- A word may contain hyphens; each hyphen-separated part is capitalized by the same rule
  for the first character only (`well-known` -> `Well-Known`). Small-word exceptions apply only
  to whole words, never to hyphen parts.
- Characters that are not ASCII letters are left as they are (a word starting with a digit
  stays unchanged in its first character).

## Input
- Line 1: an integer N.
- Next N lines: the titles (ASCII only).

## Output
The N converted titles.

## Example
Input:
```
2
the lord OF the rings
a well-known tale of two cities
```
Output:
```
The Lord of the Rings
A Well-Known Tale of Two Cities
```

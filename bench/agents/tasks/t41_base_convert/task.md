# Base conversion

Convert integers between bases 2 to 36. Digits are `0-9` then letters `A-Z` for 10..35; input
digits may be upper- or lowercase, output digits are uppercase. Numbers may be negative
(a leading `-`). Values fit in a signed 64-bit integer (but note that -9223372036854775808 is
possible).

## Input
- Line 1: an integer N, then N lines `FROM TO VALUE`.

## Output
One line per conversion: VALUE written in base TO, with no leading zeros (`0` for zero) and a
leading `-` for negative values.

## Example
Input:
```
3
10 2 10
16 10 ff
10 36 -35
```
Output:
```
1010
255
-Z
```

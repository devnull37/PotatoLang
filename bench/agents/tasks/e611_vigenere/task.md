# Vigenere cipher

Encode or decode a text with a Vigenere key (letters only, case-insensitive; the key letter `a` is
a shift of 0, `b` is 1, and so on). Only letters of the text are shifted; the key advances only on
letters. Letter case is kept. Other characters are copied unchanged.

## Input
- Line 1: `enc` or `dec`. Line 2: the key. Line 3 onward: the text (may have several lines; the key
  position continues across lines).

## Output
The transformed text, same line structure.

## Example
Input:
```
enc
key
Hello, World!
```
Output:
```
Rijvs, Uyvjn!
```

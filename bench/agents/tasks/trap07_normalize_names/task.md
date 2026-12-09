# Normalize names

Clean a list of names:

1. Remove spaces at both ends and replace every run of inner spaces with one space.
2. Write every word with its first letter in uppercase and the rest in lowercase.
3. Drop names that are empty after step 1.

Print the distinct clean names in ascending order (plain character order), then the count.

## Input
- Line 1: an integer N.
- Next N lines: one name each (letters and spaces only; a line may be empty or all spaces).

## Output
The distinct names, one per line, sorted ascending; then a last line `count K`.

## Example
Input:
```
4
  alice
ALICE
bob   SMITH
 zed
```
Output:
```
Alice
Bob Smith
Zed
count 3
```

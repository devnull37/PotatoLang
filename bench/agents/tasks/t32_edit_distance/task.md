# Edit distance

For each pair of strings print the Levenshtein distance: the minimum number of single-character
insertions, deletions and substitutions that turn the first string into the second.
Characters are Unicode code points. Strings may be empty.

## Input
- Line 1: an integer N.
- Then 2N lines: the first and second string of each pair, on separate lines.

## Output
One integer per pair.

## Example
Input:
```
2
kitten
sitting
flaw
lawn
```
Output:
```
3
2
```

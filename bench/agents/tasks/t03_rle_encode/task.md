# Run-length encoding

Encode each line with run-length encoding: every maximal run of the same character becomes
the run length followed by the character. Runs are counted in Unicode code points
(characters), not bytes. Characters may be anything except a newline, including digits and
non-ASCII characters.

## Input
- Line 1: an integer N.
- Next N lines: the strings (a line may be empty).

## Output
For each string, one line with its encoding (an empty string encodes to an empty line).

## Example
Input:
```
2
aaabccdddd
ab
```
Output:
```
3a1b2c4d
1a1b
```

# Greedy word wrap

Wrap a paragraph to a maximum line width W using the greedy rule: put as many words on the
current line as fit (words joined by single spaces, total length <= W), then start a new line.
A word longer than W goes on its own line, unbroken. Words are maximal runs of non-space
characters in the input; all whitespace between them (including line breaks) is just a
separator. Lengths are counted in characters (Unicode code points).

## Input
- Line 1: an integer W (W >= 1).
- Line 2: an integer N, then N lines of text.

## Output
The wrapped lines, with no trailing spaces. If there are no words, print nothing.

## Example
Input:
```
10
1
the quick brown fox jumps
```
Output:
```
the quick
brown fox
jumps
```

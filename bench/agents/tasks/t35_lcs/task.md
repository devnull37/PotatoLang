# Longest common subsequence

For two strings print the length of their longest common subsequence and one such subsequence:
the one obtained by this exact backtracking rule on the standard DP table
`L[i][j]` (LCS length of the first i characters of A and the first j characters of B):
start at i = len(A), j = len(B); while i > 0 and j > 0: if A[i-1] == B[j-1], take that
character and move to (i-1, j-1); otherwise if L[i-1][j] >= L[i][j-1] move to (i-1, j), else
move to (i, j-1). The taken characters, reversed, form the subsequence.

## Input
- Line 1: string A. Line 2: string B. (ASCII, may be empty, length <= 2000.)

## Output
Line 1: the length. Line 2: the subsequence (an empty line if the length is 0).

## Example
Input:
```
ABCBDAB
BDCABA
```
Output:
```
4
BCBA
```

# Leaderboard sort

Sort records `name age score` by:
1. score, highest first;
2. then age, youngest (smallest) first;
3. then keep the original input order (stable).

Then print the records with their rank. Records with the same score AND the same age share a
rank; the next different record gets rank = 1 + its 0-based position in the sorted list
("1224" ranking).

## Input
- Line 1: an integer N, then N lines `name age score` (name has no spaces; age and score are
  integers; names may repeat).

## Output
N lines: `rank name age score`.

## Example
Input:
```
4
ann 30 90
bob 25 90
cy 25 90
dee 40 95
```
Output:
```
1 dee 40 95
2 bob 25 90
2 cy 25 90
4 ann 30 90
```

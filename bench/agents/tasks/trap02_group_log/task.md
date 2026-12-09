# Group a log by user

Each log line is `user action`. Group the actions by user.

## Input
- Line 1: an integer N (N >= 0).
- Next N lines: `user action` (two words; user names are case-sensitive).

## Output
One line per user, in the order of each user's first appearance:
`user (K): a1, a2, ..., aK` where K is the number of lines of that user and the actions are in
input order (repeats kept).

## Example
Input:
```
4
ann login
bob view
ann edit
ann login
```
Output:
```
ann (3): login, edit, login
bob (1): view
```

# Log level counts

Each log line is `LEVEL message...` where LEVEL is one word (any case in the input, for example
`warn`, `WARN`, `Warn` are the same level). Count the lines per level (compare in upper case). Print
one line `LEVEL count` per level, most frequent first, ties by level name. Blank lines are skipped.

## Input
- Line 1: integer N, then N lines (some may be blank).

## Output
One line per level: `LEVEL count`. If there are no levels, print nothing.

## Example
Input:
```
5
INFO started
warn disk low

ERROR failed
Info done
```
Output:
```
INFO 2
ERROR 1
WARN 1
```

# Clock arithmetic

Each line has a 24-hour time `HH:MM` and a number of minutes M (possibly negative) to add. Print
the resulting time in 12-hour form `H:MM AM` or `H:MM PM` (hour without a leading zero; 12:00 AM is
midnight, 12:00 PM is noon). The day wraps around in both directions.

## Input
- Line 1: integer N. Next N lines: `HH:MM M`.

## Output
One time per line.

## Example
Input:
```
4
09:05 0
23:59 2
00:00 -1
12:00 60
```
Output:
```
9:05 AM
12:01 AM
11:59 PM
1:00 PM
```

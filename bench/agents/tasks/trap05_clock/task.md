# Clock arithmetic

A clock starts at time HH:MM on day 0. Apply N offsets one after the other; an offset is a
number of minutes and can be negative. After each offset print the time and the day.

## Input
- Line 1: the start time `HH:MM` (24-hour clock).
- Line 2: an integer N.
- Line 3: N integers (|offset| <= 10^9).

## Output
N lines `HH:MM day D`, where D is the day number relative to the start (negative before day 0).

## Example
Input:
```
00:30
3
-31 1441 -2880
```
Output:
```
23:59 day -1
00:00 day 1
00:00 day -1
```

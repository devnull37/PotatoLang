# Durations

Each line is a duration written as one or more parts `<number><unit>` with no spaces, where the
unit is `d` (days), `h` (hours), `m` (minutes) or `s` (seconds). Units appear at most once each
and in the order d, h, m, s, but any of them may be missing. Numbers are non-negative integers
and may exceed the normal range (e.g. `90m`).

Convert each duration to a total number of seconds T and print it as `HH:MM:SS`, where
HH = T div 3600 (at least two digits, can be more than 24 or have more digits), MM and SS are
two digits each.

## Input
- Line 1: an integer N.
- Next N lines: durations.

## Output
One `HH:MM:SS` line per duration.

## Example
Input:
```
3
1h30m15s
90m
2d
```
Output:
```
01:30:15
01:30:00
48:00:00
```

# Days between dates

For each pair of dates in the proleptic Gregorian calendar (format `YYYY-MM-DD`, years 1600 to
2400), print the number of days from the first date to the second (negative if the second is
earlier). Leap years: divisible by 4, except years divisible by 100 that are not divisible
by 400.

Also print the weekday of the second date (`Mon Tue Wed Thu Fri Sat Sun`). For reference,
2000-01-01 was a Saturday.

## Input
- Line 1: an integer N.
- Next N lines: two dates separated by one space.

## Output
One line per pair: `<days> <weekday of second date>`.

## Example
Input:
```
2
2024-02-28 2024-03-01
2000-01-01 1999-12-31
```
Output:
```
2 Fri
-1 Fri
```

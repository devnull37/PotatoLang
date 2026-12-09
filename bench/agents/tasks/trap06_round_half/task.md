# Rounded averages

For each line of four integers, print the average rounded two ways:

- to the nearest integer;
- to one digit after the decimal point.

In both cases a value exactly halfway between two candidates goes to the one whose last digit is
even ("banker's rounding"): 2.5 -> 2, 3.5 -> 4, -2.5 -> -2, 0.25 -> 0.2, 0.75 -> 0.8. A result of
zero is printed without a minus sign.

## Input
- Line 1: an integer N.
- Next N lines: four integers (|value| <= 10^6).

## Output
N lines `I F`: I is the integer result, F has exactly one digit after the decimal point.

## Example
Input:
```
3
1 2 3 4
0 0 1 0
-1 -2 -3 -4
```
Output:
```
2 2.5
0 0.2
-2 -2.5
```

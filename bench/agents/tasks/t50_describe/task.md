# Describe a sample

Compute summary statistics of N integers (N >= 1):
- `mean`: arithmetic mean;
- `median`: the middle value after sorting, or the mean of the two middle values if N is even;
- `std`: population standard deviation, sqrt((1/N) * sum (x - mean)^2);
- `mode`: the most frequent value; if several values tie, the smallest of them;
- `range`: max - min.

## Input
- Line 1: N; line 2: N integers.

## Output
Five lines: `mean M`, `median D`, `std S` with exactly 4 decimals each, then `mode X` and
`range Y` as integers. (Numbers are checked with an absolute or relative error up to 1e-4.)

## Example
Input:
```
5
2 4 4 5 10
```
Output:
```
mean 5.0000
median 4.0000
std 2.6833
mode 4
range 8
```

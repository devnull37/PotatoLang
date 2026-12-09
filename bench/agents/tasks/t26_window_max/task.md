# Sliding window maximum

For a list of N integers and a window size K (1 <= K <= N), print the maximum of every window
of K consecutive elements, from left to right (N - K + 1 values). N can be up to 50000, so an
O(N*K) solution may be too slow (each test has a time limit).

## Input
- Line 1: integers N and K.
- Line 2: N integers.

## Output
The N - K + 1 maxima on one line, separated by single spaces.

## Example
Input:
```
8 3
1 3 -1 -3 5 3 6 7
```
Output:
```
3 3 5 5 6 7
```

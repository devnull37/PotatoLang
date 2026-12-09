# Longest Collatz chain

The Collatz chain of n repeats: if n is even halve it, otherwise replace it by 3n + 1, until it
reaches 1. Its length is the number of numbers in the chain, including n and 1. For each query N
(1 <= N <= 100000) print the starting number in 1..N with the longest chain and that length (the
smallest start wins a tie).

## Input
- Line 1: Q. Next Q lines: N.

## Output
`start length` per query.

## Example
Input:
```
3
1
10
30
```
Output:
```
1 1
9 20
27 112
```

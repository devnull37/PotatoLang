# Primes in ranges

For each query `a b` (1 <= a <= b <= 2000000) print how many primes p satisfy a <= p <= b, and
the largest such prime (or `-` if there is none). There can be up to 1000 queries, so
precompute.

## Input
- Line 1: an integer Q, then Q lines `a b`.

## Output
One line per query: `count largest`.

## Example
Input:
```
3
1 10
14 16
1 2
```
Output:
```
4 7
0 -
1 2
```

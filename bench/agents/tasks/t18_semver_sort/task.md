# Version sort

Sort version strings. A version is `MAJOR.MINOR.PATCH` (non-negative integers without leading
zeros) optionally followed by `-` and a pre-release tag made of dot-separated identifiers
(each identifier is either all digits, or letters/digits/hyphens).

Ordering (a simplified Semantic Versioning 2.0 rule):
1. Compare MAJOR, MINOR, PATCH numerically.
2. A version WITH a pre-release tag is lower than the same version without one.
3. Two pre-release tags are compared identifier by identifier from left to right:
   numeric identifiers compare numerically; alphanumeric ones compare by ASCII order;
   a numeric identifier is lower than an alphanumeric one; if all compared identifiers are
   equal, the tag with fewer identifiers is lower.

Exact duplicate strings keep both copies.

## Input
- Line 1: an integer N, then N lines with one version each.

## Output
The versions in ascending order, one per line.

## Example
Input:
```
4
1.10.0
1.2.0
1.2.0-beta
1.2.0-alpha.1
```
Output:
```
1.2.0-alpha.1
1.2.0-beta
1.2.0
1.10.0
```

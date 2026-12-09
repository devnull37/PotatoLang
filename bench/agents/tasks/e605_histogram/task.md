# Text histogram

Given non-negative integers and a bucket width W, print a histogram. Bucket k covers
`[k*W, k*W+W-1]`. Print every bucket from 0 up to the bucket of the largest value (including empty
ones). Each line is the range written `lo-hi`, right-aligned to the width of the widest range label,
then ` | ` and one `#` per value in the bucket.

## Input
- Line 1: W and N. Line 2: N integers (empty line if N is 0).

## Output
One line per bucket; nothing if N is 0.

## Example
Input:
```
10 6
3 14 15 9 26 5
```
Output:
```
  0-9 | ###
10-19 | ##
20-29 | #
```

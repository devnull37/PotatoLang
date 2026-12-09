# Matrix product

Multiply an integer matrix A (R1 x C1) by B (R2 x C2).

## Input
- Line 1: R1 C1, then R1 lines of C1 integers (matrix A).
- Next line: R2 C2, then R2 lines of C2 integers (matrix B).
All dimensions are >= 1.

## Output
If C1 != R2, print one line: `ERROR shape (R1,C1) @ (R2,C2)` with the actual numbers.
Otherwise print R1 lines with the C2 entries of A @ B separated by single spaces, followed by
a line `sum S` where S is the sum of all entries of the product.

## Example
Input:
```
2 3
1 2 3
4 5 6
3 1
1
0
-1
```
Output:
```
-2
-2
sum -4
```

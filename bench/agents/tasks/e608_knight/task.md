# Knight moves

On an N x N chessboard with coordinates 0..N-1, a knight moves in the usual L-shape (two squares in
one direction and one in the other). For each query print the minimum number of moves from
(r1, c1) to (r2, c2), or -1 if it cannot get there.

## Input
- Line 1: N and Q. Next Q lines: `r1 c1 r2 c2`.

## Output
One integer per query.

## Example
Input:
```
8 3
0 0 7 7
0 0 0 0
0 0 1 1
```
Output:
```
6
0
4
```

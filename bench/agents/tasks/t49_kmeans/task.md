# K-means clustering

Cluster N 2-D points into K clusters with Lloyd's algorithm, exactly as follows:

1. The initial centroids are the first K points of the input, in order (centroid 0 is point 0).
2. Assignment step: assign each point to the centroid with the smallest squared Euclidean
   distance; on a tie choose the lower centroid index.
3. Update step: each centroid becomes the mean of the points assigned to it; a centroid with no
   points keeps its position.
4. Repeat steps 2-3. Stop after an assignment step that changes no point's cluster compared to
   the previous assignment step (the update after it changes nothing, so it can be skipped), or
   after 100 assignment steps in total. The first assignment step always counts as a change.

## Input
- Line 1: integers N and K (1 <= K <= N).
- Next N lines: `x y` (decimal numbers).

## Output
Line 1: `steps S`, the number of assignment steps performed.
Then K lines, one per centroid in index order: `x y size`, with x and y printed with 3 decimals
and size the number of points in the final assignment. (The checker accepts an absolute or
relative error up to 1e-3 on numbers.)

## Example
Input:
```
6 2
0 0
10 10
1 0
0 1
11 10
10 11
```
Output:
```
steps 2
0.333 0.333 3
10.333 10.333 3
```

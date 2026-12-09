# Shortest distances

A directed graph has nodes 1..N and M weighted edges (weights are non-negative integers;
parallel edges and self-loops may appear). Print the shortest distance from node 1 to every
node.

## Input
- Line 1: integers N and M.
- Next M lines: `u v w`, an edge from u to v with weight w.

## Output
N lines: line k is the shortest distance from node 1 to node k, or `INF` if node k is not
reachable. The distance to node 1 is 0.

## Example
Input:
```
4 4
1 2 5
1 3 1
3 2 2
2 1 1
```
Output:
```
0
3
1
INF
```

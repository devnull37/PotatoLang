# Outline totals

An outline has one node per line. The number of leading spaces of a line (always even) gives its
depth: 0 spaces is depth 0, 2 spaces is depth 1, and so on. A node's parent is the nearest earlier
node of depth one less. The first non-blank line has depth 0, and a line's depth is at most one
more than the depth of the previous node.

After the indentation a line holds `label: value`: a label (no spaces, no `:`), a colon and an
integer, with any number of spaces around the colon and the integer, and possibly trailing spaces.
Lines that hold only spaces are not nodes.

## Input
- Line 1: an integer N, the number of following lines.
- Next N lines: the outline.

## Output
One line per node, in input order: the path of labels from the depth-0 node down to the node,
joined by `/`, a space, and the sum of the values of the node and all nodes under it.

## Example
Input:
```
4
food: 1
  fruit :2
    apple:  3
  bread: -1
```
Output:
```
food 5
food/fruit 5
food/fruit/apple 3
food/bread -1
```

# Manager chain

Each employee has at most one manager. Answer queries `name k`: who is the k-th manager above
`name` (k = 1 is the direct manager)?

## Input
- Line 1: an integer N, then N lines `employee manager`, where manager is `-` if the employee
  has none. Every employee appears at most once on the left. A name that appears only as a
  manager has no manager. There are no cycles.
- Next line: an integer Q, then Q lines `name k` (k >= 1).

## Output
One line per query: the k-th manager's name, or `none` if the chain is shorter or the name is
unknown.

## Example
Input:
```
3
amy bea
bea cal
cal -
3
amy 2
amy 3
zed 1
```
Output:
```
cal
none
none
```

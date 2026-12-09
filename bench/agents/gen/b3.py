import random
from fw import emit

R = random.Random(303)

def nums(n, lo, hi):
    return " ".join(str(R.randint(lo, hi)) for _ in range(n))

# ---------------------------------------------------------------- 19
emit("t19_two_sum", "lists", """
# Two sum

Given a list of integers and a target T, find indices i < j with a[i] + a[j] = T.
If several pairs exist, choose the one with the smallest j; among those, the smallest i.

## Input
- Line 1: integers N and T.
- Line 2: N integers (empty line when N = 0).

## Output
`i j` (0-based), or `NONE` if no pair exists.

## Example
Input:
```
5 9
2 7 11 15 -2
```
Output:
```
0 1
```
""", """
import sys
data = sys.stdin.read().split()
n, t = int(data[0]), int(data[1])
a = list(map(int, data[2:2 + n]))
first = {}
for j, x in enumerate(a):
    if t - x in first:
        print(first[t - x], j); break
    first.setdefault(x, j)
else:
    print("NONE")
""", [
    ("5 9\n2 7 11 15 -2\n", "0 1\n"),
    ("0 5\n\n", "NONE\n"),
    ("4 6\n3 1 3 3\n", "0 2\n"),
    ("5 0\n5 -1 2 1 -5\n", "1 3\n"),
    ("3 100\n1 2 3\n", "NONE\n"),
    ("4 10\n5 5 5 5\n", "0 1\n"),
    "2000 7\n" + nums(1999, 100, 10000) + " -9000",
])

# ---------------------------------------------------------------- 20
emit("t20_dedupe", "lists", """
# Remove duplicates, keep order

Given a list of words, print each distinct word once, in the order of its first appearance,
followed by how many times it occurs. Words are case-sensitive.

## Input
- Line 1: an integer N.
- Next N lines: one word per line (non-empty, no spaces, may contain any non-space characters).

## Output
One line per distinct word: `word count`.

## Example
Input:
```
5
b
a
b
c
a
```
Output:
```
b 2
a 2
c 1
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
c = {}
for w in lines[1:1 + n]:
    c[w] = c.get(w, 0) + 1
for w, k in c.items():
    print(w, k)
""", [
    ("5\nb\na\nb\nc\na\n", "b 2\na 2\nc 1\n"),
    ("0\n", ""),
    ("4\nA\na\nA\nä\n", "A 2\na 1\nä 1\n"),
    "300\n" + "\n".join(R.choice(["x", "y", "zz", "spud", "Spud", "1", "-"]) for _ in range(300)),
])

# ---------------------------------------------------------------- 21
emit("t21_merge_intervals", "lists", """
# Merge intervals

Merge overlapping closed integer intervals `[a, b]` (a <= b). Two intervals overlap if they
share at least one point; touching intervals like `[1, 3]` and `[3, 5]` merge, but `[1, 2]`
and `[3, 4]` do not.

## Input
- Line 1: an integer N.
- Next N lines: `a b`.

## Output
First line: the number of merged intervals M. Then M lines `a b` in ascending order.

## Example
Input:
```
4
1 3
8 10
2 6
15 18
```
Output:
```
3
1 6
8 10
15 18
```
""", """
import sys
d = sys.stdin.read().split()
n = int(d[0])
iv = sorted((int(d[1 + 2 * i]), int(d[2 + 2 * i])) for i in range(n))
out = []
for a, b in iv:
    if out and a <= out[-1][1]:
        out[-1][1] = max(out[-1][1], b)
    else:
        out.append([a, b])
print(len(out))
for a, b in out:
    print(a, b)
""", [
    ("4\n1 3\n8 10\n2 6\n15 18\n", "3\n1 6\n8 10\n15 18\n"),
    ("0\n", "0\n"),
    ("3\n1 2\n3 4\n2 2\n", "2\n1 2\n3 4\n"),
    ("3\n1 10\n2 3\n4 5\n", "1\n1 10\n"),
    ("2\n-5 -3\n-3 0\n", "1\n-5 0\n"),
    "200\n" + "\n".join(f"{a} {a + R.randint(0, 20)}" for a in (R.randint(-500, 500) for _ in range(200))),
])

# ---------------------------------------------------------------- 22
emit("t22_inventory", "lists", """
# Inventory commands

Maintain an inventory mapping item names to non-negative integer quantities. Process commands:

- `add NAME Q` - increase NAME by Q (Q >= 1). Creates the item if needed.
- `remove NAME Q` - decrease NAME by Q. If the item does not exist or has less than Q, print
  `ERROR not enough NAME` and change nothing. If it reaches exactly 0, delete the item.
- `query NAME` - print `NAME Q` (Q is 0 for a missing item).
- `count` - print the number of distinct items currently stored.

## Input
- Line 1: an integer N, then N command lines.

## Output
The lines printed by commands, then a final line `---` followed by all remaining items as
`NAME Q`, sorted by NAME (code-point order).

## Example
Input:
```
5
add apple 3
remove apple 5
add pear 1
remove apple 3
count
```
Output:
```
ERROR not enough apple
1
---
pear 1
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
inv = {}
for line in lines[1:1 + n]:
    p = line.split()
    if p[0] == "add":
        inv[p[1]] = inv.get(p[1], 0) + int(p[2])
    elif p[0] == "remove":
        q = int(p[2])
        if inv.get(p[1], 0) < q:
            print("ERROR not enough", p[1])
        else:
            inv[p[1]] -= q
            if inv[p[1]] == 0:
                del inv[p[1]]
    elif p[0] == "query":
        print(p[1], inv.get(p[1], 0))
    elif p[0] == "count":
        print(len(inv))
print("---")
for k in sorted(inv):
    print(k, inv[k])
""", [
    ("5\nadd apple 3\nremove apple 5\nadd pear 1\nremove apple 3\ncount\n", "ERROR not enough apple\n1\n---\npear 1\n"),
    ("2\nquery ghost\ncount\n", "ghost 0\n0\n---\n"),
    ("4\nadd b 2\nadd B 1\nadd a 10\nquery b\n", "b 2\n---\nB 1\na 10\nb 2\n"),
    ("3\nremove x 1\nadd x 1\nremove x 1\n", "ERROR not enough x\n---\n"),
    "80\n" + "\n".join(R.choice([f"add {R.choice('abcde')} {R.randint(1, 5)}", f"remove {R.choice('abcde')} {R.randint(1, 5)}", f"query {R.choice('abcdef')}", "count"]) for _ in range(80)),
])

# ---------------------------------------------------------------- 23
emit("t23_group_totals", "lists", """
# Group totals

Each record is `name amount`, where amount is a decimal number with exactly two digits after
the point, possibly negative (e.g. `12.50`, `-3.05`). Sum the amounts per name. Do the sums
exactly (amounts are money: work in cents to avoid floating-point error).

## Input
- Line 1: an integer N, then N lines `name amount`.

## Output
One line per name, sorted by total descending, ties by name ascending (code-point order):
`name total`, where total has exactly two decimals (e.g. `0.30`, `-1.05`, `0.00`).

## Example
Input:
```
4
ann 0.10
bob 1.00
ann 0.20
bob -0.75
```
Output:
```
ann 0.30
bob 0.25
```
""", """
import sys
lines = sys.stdin.read().split("\\n")
n = int(lines[0])
tot = {}
for line in lines[1:1 + n]:
    name, amt = line.split()
    neg = amt.startswith("-")
    a = amt.lstrip("-")
    whole, frac = a.split(".")
    cents = int(whole) * 100 + int(frac)
    tot[name] = tot.get(name, 0) + (-cents if neg else cents)
def fmt(c):
    s = "-" if c < 0 else ""
    c = abs(c)
    return f"{s}{c // 100}.{c % 100:02d}"
for name, c in sorted(tot.items(), key=lambda kv: (-kv[1], kv[0])):
    print(name, fmt(c))
""", [
    ("4\nann 0.10\nbob 1.00\nann 0.20\nbob -0.75\n", "ann 0.30\nbob 0.25\n"),
    ("3\nx -0.05\ny 0.00\nx 0.05\n", "x 0.00\ny 0.00\n"),
    ("2\nz -0.50\nz -0.55\n", "z -1.05\n"),
    ("3\nb 1.10\na 1.10\nc 99999999.99\n", "c 99999999.99\na 1.10\nb 1.10\n"),
    "100\n" + "\n".join(f"{R.choice(['ann', 'bob', 'cy', 'dee'])} {R.choice(['', '-'])}{R.randint(0, 999)}.{R.randint(0, 99):02d}" for _ in range(100)),
])

# ---------------------------------------------------------------- 24
emit("t24_rotate", "lists", """
# Rotate a list

Rotate a list to the right by K positions (K may be negative, meaning rotate left, and |K| may
be larger than the list length). Rotating right by 1 moves the last element to the front.

## Input
- Line 1: integers N and K.
- Line 2: N integers (empty when N = 0).

## Output
The rotated list on one line, separated by single spaces (an empty line when N = 0).

## Example
Input:
```
5 2
1 2 3 4 5
```
Output:
```
4 5 1 2 3
```
""", """
import sys
d = sys.stdin.read().split()
n, k = int(d[0]), int(d[1])
a = d[2:2 + n]
if n:
    k %= n
    a = a[n - k:] + a[:n - k]
print(" ".join(a))
""", [
    ("5 2\n1 2 3 4 5\n", "4 5 1 2 3\n"),
    ("5 -1\n1 2 3 4 5\n", "2 3 4 5 1\n"),
    ("3 300000000001\n7 8 9\n", "9 7 8\n"),
    ("0 4\n\n", "\n"),
    ("4 -6\n1 2 3 4\n", "3 4 1 2\n"),
    ("1 5\n42\n", "42\n"),
])

# ---------------------------------------------------------------- 25
emit("t25_spiral", "lists", """
# Spiral order

Print the elements of an R x C matrix in clockwise spiral order, starting at the top-left
corner and going right first.

## Input
- Line 1: integers R and C (R, C >= 1).
- Next R lines: C integers each.

## Output
All R*C values on one line, separated by single spaces.

## Example
Input:
```
3 4
1 2 3 4
5 6 7 8
9 10 11 12
```
Output:
```
1 2 3 4 8 12 11 10 9 5 6 7
```
""", """
import sys
d = sys.stdin.read().split()
r, c = int(d[0]), int(d[1])
m = [d[2 + i * c: 2 + (i + 1) * c] for i in range(r)]
out = []
top, bot, left, right = 0, r - 1, 0, c - 1
while top <= bot and left <= right:
    for j in range(left, right + 1): out.append(m[top][j])
    for i in range(top + 1, bot + 1): out.append(m[i][right])
    if top < bot:
        for j in range(right - 1, left - 1, -1): out.append(m[bot][j])
    if left < right:
        for i in range(bot - 1, top, -1): out.append(m[i][left])
    top += 1; bot -= 1; left += 1; right -= 1
print(" ".join(out))
""", [
    ("3 4\n1 2 3 4\n5 6 7 8\n9 10 11 12\n", "1 2 3 4 8 12 11 10 9 5 6 7\n"),
    ("1 1\n5\n", "5\n"),
    ("1 4\n1 2 3 4\n", "1 2 3 4\n"),
    ("4 1\n1\n2\n3\n4\n", "1 2 3 4\n"),
    ("3 3\n1 2 3\n4 5 6\n7 8 9\n", "1 2 3 6 9 8 7 4 5\n"),
    ("4 2\n1 2\n3 4\n5 6\n7 8\n", "1 2 4 6 8 7 5 3\n"),
    "6 7\n" + "\n".join(nums(7, -9, 99) for _ in range(6)),
])

# ---------------------------------------------------------------- 26
emit("t26_window_max", "lists", """
# Sliding window maximum

For a list of N integers and a window size K (1 <= K <= N), print the maximum of every window
of K consecutive elements, from left to right (N - K + 1 values). N can be up to 50000, so an
O(N*K) solution may be too slow (each test has a time limit).

## Input
- Line 1: integers N and K.
- Line 2: N integers.

## Output
The N - K + 1 maxima on one line, separated by single spaces.

## Example
Input:
```
8 3
1 3 -1 -3 5 3 6 7
```
Output:
```
3 3 5 5 6 7
```
""", """
import sys
from collections import deque
d = sys.stdin.read().split()
n, k = int(d[0]), int(d[1])
a = list(map(int, d[2:2 + n]))
q = deque(); out = []
for i, x in enumerate(a):
    while q and a[q[-1]] <= x:
        q.pop()
    q.append(i)
    if q[0] <= i - k:
        q.popleft()
    if i >= k - 1:
        out.append(a[q[0]])
print(" ".join(map(str, out)))
""", [
    ("8 3\n1 3 -1 -3 5 3 6 7\n", "3 3 5 5 6 7\n"),
    ("1 1\n-5\n", "-5\n"),
    ("4 4\n1 9 2 3\n", "9\n"),
    ("5 1\n5 4 3 2 1\n", "5 4 3 2 1\n"),
    ("6 2\n2 2 2 2 2 2\n", "2 2 2 2 2\n"),
    "50000 500\n" + nums(50000, -10**9, 10**9),
])

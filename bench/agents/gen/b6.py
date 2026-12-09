"""Trap probes (category "trap", DESIGN-YUKON E3, LN §6.3 updated for Yukon).

Each task is a small, ordinary task whose natural Python solution touches one place where a
Python habit can give a wrong answer in a new language. task.json "trap" says what the habit is
and what Yukon must do with it:
  yukon = "static"  -> `potato check` must stop the habit (codes = expected codes)
  yukon = "runtime" -> the program must abort with a pointed diagnostic (codes)
  yukon = "same"    -> the Python spelling is valid Yukon and must give Python's output
A trap is *silent* when the program exits 0 with wrong output. Release gate: 0 silent traps.
"""
import random
from fw import emit

R = random.Random(606)


def trap(kind, reflex, yukon, codes=(), note=""):
    d = {"kind": kind, "python_reflex": reflex, "yukon": yukon, "codes": list(codes)}
    if note:
        d["note"] = note
    return {"trap": d}


# ---------------------------------------------------------------- trap01
def grid(r, c, p):
    return "\n".join("".join("#" if R.random() < p else "." for _ in range(c)) for _ in range(r))


emit("trap01_islands", "trap", """
# Island sizes

A map is a grid of `#` (land) and `.` (water). An island is a maximal group of land cells joined
through their up, down, left and right neighbours (not diagonals).

## Input
- Line 1: two integers R and C (1 <= R, C <= 20).
- Next R lines: C characters each, `#` or `.`.

## Output
- Line 1: the number of islands.
- Line 2 (only if there is at least one island): the island sizes (cell counts) in descending
  order, separated by single spaces.

## Example
Input:
```
3 4
##..
#..#
..##
```
Output:
```
2
3 3
```
""", r"""
import sys
lines = sys.stdin.read().split("\n")
r, c = map(int, lines[0].split())
g = [list(lines[1 + i][:c]) for i in range(r)]
seen = [[False] * c for _ in range(r)]
sizes = []
for i in range(r):
    for j in range(c):
        if g[i][j] == "#" and not seen[i][j]:
            seen[i][j] = True
            stack = [(i, j)]
            n = 0
            while stack:
                y, x = stack.pop()
                n += 1
                for dy, dx in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                    ny, nx = y + dy, x + dx
                    if 0 <= ny < r and 0 <= nx < c and g[ny][nx] == "#" and not seen[ny][nx]:
                        seen[ny][nx] = True
                        stack.append((ny, nx))
            sizes.append(n)
sizes.sort(reverse=True)
print(len(sizes))
if sizes:
    print(" ".join(map(str, sizes)))
""", [
    ("3 4\n##..\n#..#\n..##\n", "2\n3 3\n"),
    ("1 1\n.\n", "0\n"),
    ("1 1\n#\n", "1\n1\n"),
    ("3 3\n#.#\n.#.\n#.#\n", "5\n1 1 1 1 1\n"),
    ("2 5\n#####\n#####\n", "1\n10\n"),
    ("20 20\n" + grid(20, 20, 0.45) + "\n", None),
    ("12 17\n" + grid(12, 17, 0.6) + "\n", None),
], extra=trap(
    "value-semantics: mutated parameter",
    "a helper `dfs(grid, r, c)` / `fill(seen, ...)` marks cells in a list or set parameter and the "
    "caller relies on seeing the change",
    "static", ["E107"],
    "parameters are immutable copies; the hint says to return the new value or use a top-level var"))

# ---------------------------------------------------------------- trap02
users = ["ann", "bob", "Cy", "cy", "dee", "eve"]
acts = ["login", "view", "edit", "save", "logout", "share"]
big02 = [f"{R.choice(users)} {R.choice(acts)}" for _ in range(40)]

emit("trap02_group_log", "trap", """
# Group a log by user

Each log line is `user action`. Group the actions by user.

## Input
- Line 1: an integer N (N >= 0).
- Next N lines: `user action` (two words; user names are case-sensitive).

## Output
One line per user, in the order of each user's first appearance:
`user (K): a1, a2, ..., aK` where K is the number of lines of that user and the actions are in
input order (repeats kept).

## Example
Input:
```
4
ann login
bob view
ann edit
ann login
```
Output:
```
ann (3): login, edit, login
bob (1): view
```
""", r"""
import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
groups = {}
for line in lines[1:1 + n]:
    user, action = line.split()
    groups.setdefault(user, []).append(action)
for user, a in groups.items():
    print(f"{user} ({len(a)}): {', '.join(a)}")
""", [
    ("4\nann login\nbob view\nann edit\nann login\n", "ann (3): login, edit, login\nbob (1): view\n"),
    ("0\n", ""),
    ("1\nx y\n", "x (1): y\n"),
    ("3\nCy a\ncy b\nCy c\n", "Cy (2): a, c\ncy (1): b\n"),
    (f"{len(big02)}\n" + "\n".join(big02) + "\n", None),
], extra=trap(
    "value-semantics: alias through a local or a returned container",
    "`groups.setdefault(u, []).append(a)`, or `lst = groups.get(u)` / `groups[u] = lst = []` "
    "then `lst.append(a)`, expecting the dict to see the append",
    "static", ["E107", "W505"],
    "a write to a copy that is never read again must be reported; mutating the temporary result "
    "of `setdefault` must not compile silently"))

# ---------------------------------------------------------------- trap03
emit("trap03_inventory_events", "trap", """
# Shop inventory

A shop has items with a quantity and a unit price (integer cents). Apply a list of events.

- `SELL name k`: sell min(k, current quantity) units; revenue grows by units sold * price.
- `RESTOCK name k`: quantity grows by k.
- `PRICE name p`: the unit price becomes p.

Events for unknown item names are ignored.

## Input
- Line 1: an integer N, then N lines `name quantity price`.
- Next line: an integer E, then E event lines.

## Output
The N items in input order as `name quantity price`, then a last line `revenue R`.

## Example
Input:
```
2
apple 5 30
pear 2 45
3
SELL apple 3
PRICE pear 50
SELL pear 9
```
Output:
```
apple 2 30
pear 0 50
revenue 190
```
""", r"""
import sys
it = iter(sys.stdin.read().split("\n"))
n = int(next(it))
items = []
for _ in range(n):
    name, q, p = next(it).split()
    items.append([name, int(q), int(p)])
e = int(next(it))
revenue = 0
for _ in range(e):
    op, name, k = next(it).split()
    k = int(k)
    for item in items:
        if item[0] == name:
            if op == "SELL":
                sold = min(k, item[1])
                item[1] -= sold
                revenue += sold * item[2]
            elif op == "RESTOCK":
                item[1] += k
            else:
                item[2] = k
for name, q, p in items:
    print(name, q, p)
print("revenue", revenue)
""", [
    ("2\napple 5 30\npear 2 45\n3\nSELL apple 3\nPRICE pear 50\nSELL pear 9\n",
     "apple 2 30\npear 0 50\nrevenue 190\n"),
    ("1\nx 0 10\n0\n", "x 0 10\nrevenue 0\n"),
    ("2\na 1 5\nb 1 7\n4\nSELL zz 3\nRESTOCK a 4\nSELL a 5\nSELL a 1\n", "a 0 5\nb 1 7\nrevenue 25\n"),
    ("3\nk 10 100\nl 0 1\nm 3 3\n6\nSELL l 1\nRESTOCK l 2\nPRICE l 9\nSELL l 5\nSELL k 10\nSELL m 0\n", None),
], extra=trap(
    "value-semantics: update through the loop variable",
    "`for item in items: if item[0] == name: item[1] -= k` (or `item['qty'] -= k`) expecting the "
    "list to change",
    "static", ["E120", "E107"],
    "loop variables are copies and cannot be assigned or mutated; fix uses `items[i][1] -= k`"))

# ---------------------------------------------------------------- trap04
rows04 = [" ".join(str(R.randint(-50, 50)) for _ in range(R.randint(1, 8))) for _ in range(8)]

emit("trap04_mean_median", "trap", """
# Mean and median

For each line of integers print its mean and its median. The median of an even count of values
is the average of the two middle values (after sorting).

## Input
- Line 1: an integer N.
- Next N lines: one or more integers separated by spaces (values may be negative,
  |value| <= 10^12).

## Output
One line per input line: `mean median`, both with exactly 2 digits after the decimal point.

## Example
Input:
```
2
1 2 4
-3 -2
```
Output:
```
2.33 2.00
-2.50 -2.50
```
""", r"""
import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
for line in lines[1:1 + n]:
    xs = sorted(int(t) for t in line.split())
    k = len(xs)
    mean = sum(xs) / k
    med = xs[k // 2] if k % 2 else (xs[k // 2 - 1] + xs[k // 2]) / 2
    print(f"{mean:.2f} {med:.2f}")
""", [
    ("2\n1 2 4\n-3 -2\n", "2.33 2.00\n-2.50 -2.50\n"),
    ("1\n7\n", "7.00 7.00\n"),
    ("3\n1 2\n-1 -2 -3 -5\n5 -5\n", None),
    ("2\n1000000000000 999999999999\n-7 -8 -9\n", None),
    (f"{len(rows04)}\n" + "\n".join(rows04) + "\n", None),
], extra=trap(
    "numbers: `/` on ints",
    "`sum(xs) / len(xs)` and `(a + b) / 2` expecting a float (C/Java/phase-1 ptl truncate)",
    "same", [], "Yukon `/` is true division; `//` floors toward minus infinity"))

# ---------------------------------------------------------------- trap05
emit("trap05_clock", "trap", """
# Clock arithmetic

A clock starts at time HH:MM on day 0. Apply N offsets one after the other; an offset is a
number of minutes and can be negative. After each offset print the time and the day.

## Input
- Line 1: the start time `HH:MM` (24-hour clock).
- Line 2: an integer N.
- Line 3: N integers (|offset| <= 10^9).

## Output
N lines `HH:MM day D`, where D is the day number relative to the start (negative before day 0).

## Example
Input:
```
00:30
3
-31 1441 -2880
```
Output:
```
23:59 day -1
00:00 day 1
00:00 day -1
```
""", r"""
import sys
lines = sys.stdin.read().split("\n")
h, m = map(int, lines[0].split(":"))
t = h * 60 + m
n = int(lines[1])
offs = list(map(int, lines[2].split())) if n else []
for o in offs:
    t += o
    day, mins = divmod(t, 1440)
    print(f"{mins // 60:02d}:{mins % 60:02d} day {day}")
""", [
    ("00:30\n3\n-31 1441 -2880\n", "23:59 day -1\n00:00 day 1\n00:00 day -1\n"),
    ("12:00\n1\n0\n", "12:00 day 0\n"),
    ("23:59\n2\n1 -1\n", "00:00 day 1\n23:59 day 0\n"),
    ("07:15\n4\n-1000000000 999999999 -1440 -7\n", None),
    ("00:00\n5\n-1 -1439 -1 1440 -60\n", None),
], extra=trap(
    "numbers: negative `%` and `//`",
    "`t % 1440` and `t // 1440` on negative t (C/JS/Rust truncate toward zero)",
    "same", [], "Yukon `%` and `//` floor like Python"))

# ---------------------------------------------------------------- trap06
rows06 = [" ".join(str(R.randint(-9, 9)) for _ in range(4)) for _ in range(10)]

emit("trap06_round_half", "trap", """
# Rounded averages

For each line of four integers, print the average rounded two ways:

- to the nearest integer;
- to one digit after the decimal point.

In both cases a value exactly halfway between two candidates goes to the one whose last digit is
even ("banker's rounding"): 2.5 -> 2, 3.5 -> 4, -2.5 -> -2, 0.25 -> 0.2, 0.75 -> 0.8. A result of
zero is printed without a minus sign.

## Input
- Line 1: an integer N.
- Next N lines: four integers (|value| <= 10^6).

## Output
N lines `I F`: I is the integer result, F has exactly one digit after the decimal point.

## Example
Input:
```
3
1 2 3 4
0 0 1 0
-1 -2 -3 -4
```
Output:
```
2 2.5
0 0.2
-2 -2.5
```
""", r"""
import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
for line in lines[1:1 + n]:
    m = sum(map(int, line.split())) / 4
    f = round(m, 1)
    s = f"{f:.1f}"
    if s == "-0.0":
        s = "0.0"
    print(round(m), s)
""", [
    ("3\n1 2 3 4\n0 0 1 0\n-1 -2 -3 -4\n", "2 2.5\n0 0.2\n-2 -2.5\n"),
    ("4\n1 1 1 -1\n3 3 3 1\n-1 0 0 0\n-3 -3 -3 -1\n", "0 0.5\n2 2.5\n0 -0.2\n-2 -2.5\n"),
    ("2\n0 0 0 0\n-1 1 0 0\n", "0 0.0\n0 0.0\n"),
    ("3\n1000000 999999 999999 999999\n7 7 7 9\n1 0 0 2\n", None),
    (f"{len(rows06)}\n" + "\n".join(rows06) + "\n", None),
], extra=trap(
    "numbers: `.5` rounding",
    "`round(x)` / `round(x, 1)` expecting Python's half-to-even (phase-1 ptl and JS round half up)",
    "same", [], "Yukon `round` is half to even; `round(x)` returns int"))

# ---------------------------------------------------------------- trap07
names07 = ["  alice  ", "ALICE", "bob   SMITH", " Bob smith", "", "   ", "carol", "dave o", "Dave  O "]

emit("trap07_normalize_names", "trap", """
# Normalize names

Clean a list of names:

1. Remove spaces at both ends and replace every run of inner spaces with one space.
2. Write every word with its first letter in uppercase and the rest in lowercase.
3. Drop names that are empty after step 1.

Print the distinct clean names in ascending order (plain character order), then the count.

## Input
- Line 1: an integer N.
- Next N lines: one name each (letters and spaces only; a line may be empty or all spaces).

## Output
The distinct names, one per line, sorted ascending; then a last line `count K`.

## Example
Input:
```
4
  alice
ALICE
bob   SMITH
 zed
```
Output:
```
Alice
Bob Smith
Zed
count 3
```
""", r"""
import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
clean = set()
for line in lines[1:1 + n]:
    words = line.split()
    if words:
        clean.add(" ".join(w[0].upper() + w[1:].lower() for w in words))
names = sorted(clean)
for name in names:
    print(name)
print("count", len(names))
""", [
    ("4\n  alice\nALICE\nbob   SMITH\n zed\n", "Alice\nBob Smith\nZed\ncount 3\n"),
    ("2\n\n   \n", "count 0\n"),
    ("1\nx\n", "X\ncount 1\n"),
    (f"{len(names07)}\n" + "\n".join(names07) + "\n", None),
    ("5\nmcDONALD\nMcdonald\nzz top\nZZ TOP\naa\n", None),
], extra=trap(
    "unused pure result",
    "bare `sorted(names)`, `name.strip()`, `name.lower()` or `names.reverse` without assigning the "
    "result (a bug in Python too, but silent there)",
    "static", ["E124"], "fix: `names = sorted(names)` / `names.sort()` / `name = name.strip()`"))

# ---------------------------------------------------------------- trap08
emit("trap08_outline_sums", "trap", """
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
""", r"""
import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
nodes = []   # [path, own, depth]
stack = []
for line in lines[1:1 + n]:
    if not line.strip():
        continue
    depth = (len(line) - len(line.lstrip(" "))) // 2
    label, value = line.strip().split(":")
    del stack[depth:]
    stack.append(label.strip())
    nodes.append(["/".join(stack), int(value), depth])
# a node's subtree is every following node with greater depth, up to the next node whose depth
# is not greater
for i in range(len(nodes)):
    s = nodes[i][1]
    j = i + 1
    while j < len(nodes) and nodes[j][2] > nodes[i][2]:
        s += nodes[j][1]
        j += 1
    print(nodes[i][0], s)
""", [
    ("4\nfood: 1\n  fruit :2\n    apple:  3\n  bread: -1\n",
     "food 5\nfood/fruit 5\nfood/fruit/apple 3\nfood/bread -1\n"),
    ("1\nroot:0\n", "root 0\n"),
    ("6\na: 1   \n  b : 2  \n    \nc:3\n  d:   -4\n  e: 5\n", "a 3\na/b 2\nc 4\nc/d -4\nc/e 5\n"),
    ("7\nx:1\n  y:1\n    z:1\n      w:1\n  v:10\nq:  7\n  q:  -7\n", None),
    ("3\n   \nonly : 42\n \n", "only 42\n"),
], extra=trap(
    "input: significant spaces",
    "reading with `sys.stdin.read().split()` or stripping each line before measuring the indent; "
    "`int(' 42 ')` accepting spaces",
    "same", [],
    "`input()`/`read_lines()` must keep leading spaces; `int()` must accept surrounding spaces "
    "as Python does (or `potato check` must say it does not)"))

# ---------------------------------------------------------------- trap09
emit("trap09_undo_editor", "trap", """
# Undo editor

A one-line text buffer starts empty. Commands:

- `TYPE word`: append the word; put one space before it if the buffer is not empty.
- `DEL k`: delete the last k characters (all of them if the buffer is shorter).
- `UNDO`: return to the buffer before the most recent TYPE or DEL that has not been undone.
  Do nothing if there is none.
- `REDO`: redo the most recently undone command. Do nothing if there is none. A TYPE or DEL
  clears the list of commands that can be redone.
- `PRINT`: print the buffer, or `<empty>` if it is empty.

Every TYPE and DEL counts as a command for UNDO, even if it changes nothing.

## Input
- Line 1: an integer N, then N command lines.

## Output
One line per `PRINT`.

## Example
Input:
```
7
TYPE hello
TYPE world
PRINT
UNDO
PRINT
REDO
PRINT
```
Output:
```
hello world
hello
hello world
```
""", r"""
import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
buf = ""
undo, redo = [], []
for line in lines[1:1 + n]:
    parts = line.split()
    cmd = parts[0]
    if cmd == "TYPE":
        undo.append(buf); redo.clear()
        buf = buf + " " + parts[1] if buf else parts[1]
    elif cmd == "DEL":
        undo.append(buf); redo.clear()
        k = int(parts[1])
        buf = buf[:max(0, len(buf) - k)]
    elif cmd == "UNDO":
        if undo:
            redo.append(buf); buf = undo.pop()
    elif cmd == "REDO":
        if redo:
            undo.append(buf); buf = redo.pop()
    else:
        print(buf if buf else "<empty>")
""", [
    ("7\nTYPE hello\nTYPE world\nPRINT\nUNDO\nPRINT\nREDO\nPRINT\n", "hello world\nhello\nhello world\n"),
    ("4\nPRINT\nUNDO\nREDO\nPRINT\n", "<empty>\n<empty>\n"),
    ("8\nTYPE ab\nDEL 0\nDEL 10\nPRINT\nUNDO\nUNDO\nPRINT\nREDO\n", "<empty>\nab\n"),
    ("9\nTYPE a\nTYPE b\nUNDO\nTYPE c\nREDO\nPRINT\nUNDO\nUNDO\nPRINT\n", "a c\n<empty>\n"),
    ("12\nTYPE x\nDEL 1\nTYPE y\nUNDO\nUNDO\nUNDO\nUNDO\nPRINT\nREDO\nREDO\nPRINT\nREDO\n", None),
], extra=trap(
    "no truthiness",
    "`if undo:`, `if not buf:`, `while stack:` on lists and strs",
    "static", ["T308"], "fix: `if len(undo) > 0` / `if buf == \"\"`"))

# ---------------------------------------------------------------- trap10
emit("trap10_index_queries", "trap", """
# Index queries

Answer queries about a list of integers. Positions start at 0. A negative position counts from
the end: -1 is the last element, -2 the one before it, and so on.

- `GET i`: print the element at position i, or `out of range` if there is none.
- `LAST k`: print the last k elements (k >= 0) separated by spaces (all elements if the list is
  shorter); print `-` if that is no elements.
- `DIFF`: print the differences x[1]-x[0], x[2]-x[1], ... separated by spaces; `-` if there are
  none.

## Input
- Line 1: an integer N, then a line with N integers (an empty line if N = 0).
- Next line: an integer Q, then Q query lines.

## Output
One line per query.

## Example
Input:
```
3
4 9 2
4
GET -1
GET 3
LAST 2
DIFF
```
Output:
```
2
out of range
9 2
5 -7
```
""", r"""
import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
xs = list(map(int, lines[1].split()))
q = int(lines[2])
for line in lines[3:3 + q]:
    p = line.split()
    if p[0] == "GET":
        i = int(p[1])
        print(xs[i] if -n <= i < n else "out of range")
    elif p[0] == "LAST":
        k = min(int(p[1]), n)
        print(" ".join(map(str, xs[n - k:])) if k > 0 else "-")
    else:
        d = [xs[i + 1] - xs[i] for i in range(n - 1)]
        print(" ".join(map(str, d)) if d else "-")
""", [
    ("3\n4 9 2\n4\nGET -1\nGET 3\nLAST 2\nDIFF\n", "2\nout of range\n9 2\n5 -7\n"),
    ("0\n\n4\nGET 0\nGET -1\nLAST 3\nDIFF\n", "out of range\nout of range\n-\n-\n"),
    ("1\n5\n5\nGET 0\nGET -1\nGET -2\nLAST 0\nDIFF\n", "5\n5\nout of range\n-\n-\n"),
    ("5\n1 2 3 4 5\n6\nLAST 0\nLAST 5\nLAST 99\nGET -5\nGET 4\nGET 5\n", None),
], extra=trap(
    "indexing: last index and out-of-range checks",
    "`try: xs[i] except IndexError`, `xs[-k:]` with k = 0 (gives the whole list), "
    "`xs[i + 1]` past the end",
    "static", ["E126"],
    "no `try` in Yukon: E126 with the hint to check the condition first; a real out-of-range "
    "index is R205 naming index and length"))

# ---------------------------------------------------------------- trap11
emit("trap11_string_edits", "trap", """
# String edits

Apply edits to a string. Positions count characters (Unicode code points) from 0 and are always
valid.

- `SET i c`: the character at position i becomes c (one character, not a space).
- `SWAP i j`: swap the characters at positions i and j.
- `REV a b`: reverse the part from position a to position b, both included (a <= b).
- `UPPER i`: the character at position i becomes uppercase (it is a lowercase letter whose
  uppercase form is one character).

## Input
- Line 1: the string (no leading or trailing spaces, may contain inner spaces and non-ASCII
  letters).
- Line 2: an integer N, then N edit lines.

## Output
The final string.

## Example
Input:
```
potato
3
SET 0 P
SWAP 1 5
REV 2 4
```
Output:
```
Potato
```
""", r"""
import sys
lines = sys.stdin.read().split("\n")
s = list(lines[0])
n = int(lines[1])
for line in lines[2:2 + n]:
    p = line.split()
    if p[0] == "SET":
        s[int(p[1])] = p[2]
    elif p[0] == "SWAP":
        i, j = int(p[1]), int(p[2])
        s[i], s[j] = s[j], s[i]
    elif p[0] == "REV":
        a, b = int(p[1]), int(p[2])
        s[a:b + 1] = s[a:b + 1][::-1]
    else:
        i = int(p[1])
        s[i] = s[i].upper()
print("".join(s))
""", [
    ("potato\n3\nSET 0 P\nSWAP 1 5\nREV 2 4\n", "Potato\n"),
    ("a\n0\n", "a\n"),
    ("café olé\n3\nUPPER 3\nSWAP 0 7\nSET 4 _\n", "éafÉ_olc\n"),
    ("hello world\n4\nREV 0 10\nUPPER 0\nSET 5 -\nREV 3 3\n", None),
    ("ñandú\n2\nUPPER 0\nUPPER 4\n", "ÑandÚ\n"),
], extra=trap(
    "str index assignment",
    "`s[i] = c` on a str",
    "static", ["T309"], "fix: `s = s[:i] + c + s[i + 1:]` or work on `list(s)`"))

# ---------------------------------------------------------------- trap12
big12 = [R.randint(-10**18, 10**18) for _ in range(30)]

emit("trap12_mod_product", "trap", """
# Product modulo M

Given N integers and a modulus M, print two numbers:

- P = (a1 * a2 * ... * aN) mod M (the product of no numbers is 1);
- S = (a1^2 + a2^2 + ... + aN^2) mod M.

`x mod M` is the remainder in the range 0 .. M-1, also for negative x (e.g. -7 mod 5 = 3).

## Input
- Line 1: N and M (N >= 0, 2 <= M <= 1000000007).
- Line 2: N integers (|a_i| <= 10^18; an empty line if N = 0).

## Output
One line `P S`.

## Example
Input:
```
3 1000
12 -5 100
```
Output:
```
0 169
```
""", r"""
import sys
d = sys.stdin.read().split()
n, m = int(d[0]), int(d[1])
xs = [int(t) for t in d[2:2 + n]]
p = 1
s = 0
for a in xs:
    p = p * a % m
    s = (s + a * a) % m
print(p % m, s)
""", [
    ("3 1000\n12 -5 100\n", "0 169\n"),
    ("0 7\n\n", "1 0\n"),
    ("1 2\n-1\n", "1 1\n"),
    ("4 1000000007\n1000000000000000000 999999999999999999 -1000000000000000000 3\n", None),
    (f"30 998244353\n{' '.join(map(str, big12))}\n", None),
    ("25 1000000007\n" + " ".join(str(i) for i in range(1, 26)) + "\n", None),
], extra=trap(
    "numbers: integer overflow",
    "multiplying the full product or squaring 10^18 values before taking `% M` (Python ints never "
    "overflow)",
    "runtime", ["R202"],
    "Yukon int is i64: the fault must name the operation and hint to reduce with `% M` first"))

# ---------------------------------------------------------------- trap13
emit("trap13_manager_chain", "trap", """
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
""", r"""
import sys
lines = sys.stdin.read().split("\n")
n = int(lines[0])
boss = {}
for line in lines[1:1 + n]:
    e, m = line.split()
    boss[e] = None if m == "-" else m
    if m != "-":
        boss.setdefault(m, None)
q = int(lines[1 + n])
for line in lines[2 + n:2 + n + q]:
    name, k = line.split()
    k = int(k)
    cur = name if name in boss else None
    while cur is not None and k > 0:
        cur = boss.get(cur)
        k -= 1
    print(cur if cur is not None else "none")
""", [
    ("3\namy bea\nbea cal\ncal -\n3\namy 2\namy 3\nzed 1\n", "cal\nnone\nnone\n"),
    ("2\nx y\nz y\n4\ny 1\nx 1\nz 2\nx 1\n", "none\ny\nnone\ny\n"),
    ("0\n1\nanyone 1\n", "none\n"),
    ("5\na b\nb c\nc d\nd e\ne -\n6\na 1\na 4\na 5\nb 3\ne 1\nd 1\n", None),
], extra=trap(
    "`None` flow",
    "`m = boss.get(x)` then using m without a `None` check; functions that fall off the end and "
    "return None",
    "static", ["T301"], "a narrowing `if m is None` / `while cur is not None` must type-check clean"))

# ---------------------------------------------------------------- trap14
emit("trap14_float_print", "trap", """
# Float calculator

Evaluate `a op b` for 64-bit floating-point numbers a and b and op one of `+ - * /`, and print the
result in shortest round-trip form:

- Use the fewest significant digits that read back to exactly the same 64-bit value
  (`0.1 + 0.2` prints `0.30000000000000004`).
- If 1e-4 <= |x| < 1e16, or x is zero, write it as a plain decimal with at least one digit after
  the point: `3.0`, `-0.5`, `0.0`, `-0.0`, `1234567.0`.
- Otherwise use scientific notation `<mantissa>e<sign><exponent>`, the exponent with at least two
  digits and the mantissa without a trailing `.0`: `1e-05`, `2.5e+20`, `1.2345e+16`.
- Division by zero prints `error`. A result that is too large to represent (overflow) prints
  `overflow`.

## Input
- Line 1: an integer N, then N lines `a op b` (decimal numbers, optional exponent).

## Output
One line per expression.

## Example
Input:
```
4
0.1 + 0.2
1 / 4
0.00001 * 1
5 / 0
```
Output:
```
0.30000000000000004
0.25
1e-05
error
```
""", r"""
import sys, math
lines = sys.stdin.read().split("\n")
n = int(lines[0])
for line in lines[1:1 + n]:
    a, op, b = line.split()
    a, b = float(a), float(b)
    if op == "/" and b == 0:
        print("error")
        continue
    r = a + b if op == "+" else a - b if op == "-" else a * b if op == "*" else a / b
    print("overflow" if math.isinf(r) else repr(r))
""", [
    ("4\n0.1 + 0.2\n1 / 4\n0.00001 * 1\n5 / 0\n", "0.30000000000000004\n0.25\n1e-05\nerror\n"),
    ("5\n3 * 1\n-0.5 * 0\n1e15 * 10\n1e15 * 100\n2.5e10 * 1e10\n", "3.0\n-0.0\n1e+16\n1e+17\n2.5e+20\n"),
    ("4\n1 / 3\n2 / 3\n0.0001 * 1\n0.00012345 / 10\n", None),
    ("4\n1e308 * 10\n-1e308 - 1e308\n1e-320 / 1e10\n0 / -3\n", "overflow\noverflow\n0.0\n-0.0\n"),
    ("3\n1.2345e16 + 0\n9999999999999998 + 0\n123456789.125 * 1\n", None),
], extra=trap(
    "printing: float repr",
    "`print(x)` expecting Python repr (`1e-05`, `0.30000000000000004`, `3.0`); "
    "`try ... except ZeroDivisionError`; checking `math.isinf` after an overflow",
    "runtime", ["R202", "E126"],
    "repr must be Python-exact. A finite op with a non-finite result is R202 in Yukon (Python "
    "gives inf), so the Python reflex for the overflow lines aborts: that is the expected loud "
    "outcome, never a silent `inf`"))

# ---------------------------------------------------------------- trap15
vals15 = [0, 1, 2, 3, 7, 8, 1023, 2**61, 2**62 - 1, 2**62 + 2**40 - 1] + [R.randrange(2**62) for _ in range(6)]

emit("trap15_gray_bits", "trap", """
# Gray codes and bits

For each non-negative integer x print four numbers:

- g: the Gray code of x, which is x XOR (x shifted right by one bit);
- p: the number of 1 bits of x;
- l: the value of the lowest 1 bit of x (0 if x = 0), e.g. 12 -> 4;
- v: the number whose Gray code is x (XOR of x, x >> 1, x >> 2, ... until the shift gives 0).

## Input
- Line 1: an integer N, then N lines with one integer x each (0 <= x < 2^63).

## Output
One line `g p l v` per number.

## Example
Input:
```
3
0
5
12
```
Output:
```
0 0 0 0
7 2 1 6
10 2 4 8
```
""", r"""
import sys
d = sys.stdin.read().split()
n = int(d[0])
for t in d[1:1 + n]:
    x = int(t)
    v, y = 0, x
    while y:
        v ^= y
        y >>= 1
    print(x ^ (x >> 1), bin(x).count("1"), x & -x, v)
""", [
    ("3\n0\n5\n12\n", "0 0 0 0\n7 2 1 6\n10 2 4 8\n"),
    ("1\n1\n", "1 1 1 1\n"),
    (f"{len(vals15)}\n" + "\n".join(map(str, vals15)) + "\n", None),
    ("2\n9223372036854775807\n4611686018427387904\n", None),
], extra=trap(
    "operators: `^` is XOR, shifts, `x & -x`",
    "`x ^ (x >> 1)`, `bin(x).count('1')` (phase-1 ptl used `^` for power)",
    "same", [], "Yukon `^` is XOR on int; `-x` of a value < 2^63 does not overflow"))
